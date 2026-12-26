#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Real recording and playback of synthetic tones in Chromium. No device, no call.

The real module and the real page markup are used. Only the audio link and the
saved state of the call are stand-ins, so every result can be provoked.
"""
import os
from pathlib import Path
import re
import tempfile
from playwright.sync_api import sync_playwright, expect

WEB = Path(__file__).resolve().parents[1] / 'crates/edge/src/web'
ORIGIN = 'http://localhost:9'
MARKUP = (WEB / 'workspace/index.html').read_text()


def part(pattern):
    found = re.findall(pattern, MARKUP, re.S)
    assert len(found) == 1, pattern
    return found[0]


PAGE = '<!doctype html><meta charset="utf-8"><title>t</title><main>' + ''.join((
    part(r'<button[^>]*id="recordToggle".*?</button>'), part(r'<p id="recordState".*?</p>'),
    part(r'<details[^>]*id="recordingCard".*?</details>'))) + '</main><script type="module" src="/boot.js"></script>'
BOOT = r'''
import {CallRecorder} from '/call-recorder.js';
import {AudioLink} from '/media.js';
const context=new AudioContext(),audio=document.createElement('audio');audio.muted=true;
const tone=hz=>{const o=context.createOscillator(),d=context.createMediaStreamDestination();o.frequency.value=hz;o.connect(d);o.start();return d.stream;};
const link=new AudioLink(audio,(text,state)=>window.recorder.linkChanged(state,text));
window.device='a'.repeat(64);window.over=false;window.asked=[];
window.recorder=new CallRecorder({document,link,device:()=>window.device,call:()=>({id:'call-1',number:'10010'}),ended:()=>window.over,
 confirm:text=>{window.asked.push(text);return true;}});
link.onstop=()=>recorder.linkStopping();
window.connect=async()=>{await context.resume();link.stream=tone(440);audio.srcObject=tone(880);++link.generation;link.say('active','声音已连接');};
window.hangup=()=>link.stop();
window.fault=()=>{void link.stop();link.say('closed','声音连接已断开，请检查网络后手动重连');};
window.link=link;
await recorder.load();window.booted=true;
'''


def serve(route):
    path = route.request.url.removeprefix(ORIGIN)
    body, kind = {
        '/': (PAGE, 'text/html'), '/boot.js': (BOOT, 'text/javascript'),
        '/call-recorder.js': ((WEB / 'workspace/call-recorder.js').read_text(), 'text/javascript'),
        '/media.js': ((WEB / 'media.js').read_text(), 'text/javascript'),
    }.get(path, ('', 'text/plain'))
    route.fulfill(status=200, body=body, headers={'content-type': kind + '; charset=utf-8',
        'content-security-policy': "default-src 'none'; script-src 'self'; media-src 'self' blob:; connect-src 'self'"})


def boot(page):
    page.goto(ORIGIN + '/')
    page.wait_for_function('()=>window.booted')
    card = page.locator('#recordingCard')
    assert not card.evaluate('node=>node.open')
    card.locator('summary').click()
    assert card.evaluate('node=>node.open')


def record(page, seconds, end='hangup()'):
    page.evaluate('connect()')
    page.locator('#recordToggle').click()
    expect(page.locator('#recordLabel')).to_have_text('停止录音')
    page.wait_for_timeout(int(seconds * 1000))
    if end:
        page.evaluate(end)
        page.wait_for_function('()=>!recorder.active')


def newest(page):
    return page.evaluate('recorder.rows[0]')


def heard(page):
    """Decode what was saved and return its length and the level of both tones."""
    return page.evaluate('''async()=>{
      const blob=await recorder.store.sound(recorder.rows[0]);
      const c=new OfflineAudioContext(1,1,48000),b=await c.decodeAudioData(await blob.arrayBuffer()),d=b.getChannelData(0);
      const level=hz=>{let re=0,im=0,from=Math.floor(d.length/2),n=24000;for(let i=0;i<n;i++){const x=d[from+i]||0,w=2*Math.PI*hz*i/48000;re+=x*Math.cos(w);im+=x*Math.sin(w);}return Math.hypot(re,im)/n;};
      return [b.duration,level(440),level(880),level(3000)];}''')


def main():
    with sync_playwright() as p, tempfile.TemporaryDirectory() as profile:
        def launch():
            context = p.chromium.launch_persistent_context(profile, headless=True, executable_path=os.getenv('WEB3_WEB_CHROMIUM'),
                args=['--no-sandbox', '--disable-dev-shm-usage', '--autoplay-policy=no-user-gesture-required'])
            context.route(ORIGIN + '/**', serve)
            page = context.pages[0]
            page.set_default_timeout(20000)
            errors = []
            page.on('pageerror', lambda e: errors.append(str(e)))
            return context, page, errors

        context, page, errors = launch()
        boot(page)
        assert page.locator('#recordToggle').is_hidden(), 'recording offered without a connected call'
        # Both sides are heard, and hanging up saves the whole call.
        record(page, 7)
        row = newest(page)
        assert row['state'] == 'complete' and row['chunks'] >= 4 and row['number'] == '10010', row
        length, near, far, other = heard(page)
        assert abs(length - 7) < 1 and abs(row['seconds'] - length) < 1, (length, row)
        assert near > 0.05 and far > 0.05 and other < 0.01, (near, far, other)
        assert len(page.evaluate('asked')) == 1

        # The length is known and seeking works. Refreshing the list and a new
        # recording leave playback alone.
        page.locator('[data-action="play"]').click()
        player = page.locator('#recordingPlayer')
        page.wait_for_function('()=>!recordingPlayer.paused&&recordingPlayer.currentTime>0.2')
        assert abs(player.evaluate('e=>e.duration') - length) < 0.5
        player.evaluate('e=>{e.currentTime=3;window.pauses=0;e.addEventListener("pause",()=>pauses++);}')
        page.wait_for_function('()=>recordingPlayer.currentTime>3.1')
        for _ in range(5):
            page.evaluate('recorder.load()')
        at = player.evaluate('e=>e.currentTime')
        page.wait_for_function('at=>recordingPlayer.currentTime>at+0.4', arg=at)
        assert page.evaluate('pauses') == 0 and page.evaluate('!!recorder.playing')
        # A reload of the whole page goes on from the same place.
        at = player.evaluate('e=>e.currentTime')
        page.reload()
        page.wait_for_function('()=>window.booted')
        page.wait_for_function('at=>!recordingPlayer.paused&&recordingPlayer.currentTime>at', arg=at)
        assert player.evaluate('e=>e.currentTime') < at + 3
        expect(page.locator('#recordingClose')).to_be_visible()
        page.locator('#recordingClose').click()
        page.reload()
        page.wait_for_function('()=>window.booted')
        assert page.locator('#recordingPlayback').is_hidden()

        # A lost link is not shown as complete, unless the call turns out to be over.
        record(page, 3, 'fault()')
        assert newest(page)['state'] == 'interrupted'
        expect(page.locator('#recordingList li').first).to_contain_text('声音中断，已保存中断前的内容')
        page.evaluate('over=true')
        expect(page.locator('#recordingList li').first).to_contain_text('通话结束，已保存到最后收到的声音')
        page.evaluate('over=false')

        # The browser refuses more data: what fits is kept, playable and marked.
        page.evaluate('''()=>{const real=recorder.store.append.bind(recorder.store);let n=0;
          recorder.store.append=(...a)=>++n>2?Promise.reject(new DOMException('synthetic','QuotaExceededError')):real(...a);}''')
        record(page, 7, None)
        page.wait_for_function('()=>!recorder.active')
        row = newest(page)
        assert row['state'] == 'full' and row['chunks'] == 2, row
        assert 3 < heard(page)[0] < 5
        assert page.evaluate("recorder.store.run('readonly',(_,c)=>c.get([recorder.rows[0].id,'reserve']))") is None
        page.evaluate("navigator.storage.estimate=async()=>({quota:100,usage:99})")
        page.evaluate('connect()')
        page.locator('#recordToggle').click()
        expect(page.locator('#recordState')).to_contain_text('未开始录音')
        assert len(page.evaluate('recorder.rows')) == 3
        page.evaluate('hangup()')

        # The page goes away in the middle. Another tab must not settle a row
        # that is still being written; the next start does, and it plays.
        page.reload()
        page.wait_for_function('()=>window.booted')
        record(page, 5, None)
        second = context.new_page()
        boot(second)
        assert newest(second)['state'] == 'recording'
        assert second.locator('#recordingList li').first.locator('button').count() == 0
        second.close()
        page.on('dialog', lambda d: d.accept())
        assert not errors, errors
        context.close()
        context, page, errors = launch()
        boot(page)
        row = newest(page)
        assert row['state'] == 'closed' and row['chunks'] >= 2, row
        assert heard(page)[0] > 3
        # Recordings belong to one device and are not shown when signed out.
        page.evaluate("device='b'.repeat(64);recorder.load()")
        expect(page.locator('#recordingList li')).to_have_count(0)
        page.evaluate("device=null;recorder.load()")
        expect(page.locator('#recordingCard')).to_be_hidden()
        page.evaluate("device='a'.repeat(64);recorder.load()")
        expect(page.locator('#recordingList li')).to_have_count(4)
        with page.expect_download() as download:
            page.locator('[data-action="save"]').first.click()
        assert download.value.suggested_filename.endswith('.webm')
        for left in (3, 2, 1, 0):
            page.locator('[data-action="delete"]').first.click()
            expect(page.locator('#recordingList li')).to_have_count(left)
        assert page.evaluate("recorder.store.run('readonly',(_,c)=>c.count())") == 0

        # An hour of sound: 1,800 pieces are joined in order and can be searched.
        page.evaluate('''async()=>{
          const id='11111111-1111-4111-8111-111111111111';
          const item={id,device,number:'10010',started:Date.now(),type:'audio/webm;codecs=opus',state:'complete',seconds:3600,chunks:1800,bytes:0};
          await recorder.store.run('readwrite',(items,chunks)=>{for(let n=0;n<1800;n++){const b=new Uint8Array(8000);new DataView(b.buffer).setUint32(0,n);chunks.put(b.buffer,[id,n]);item.bytes+=8000;}items.put(item);});
          const raw=await (await recorder.store.sound(item)).arrayBuffer(),view=new DataView(raw);
          if(raw.byteLength!==1800*8000)throw Error('size');
          for(let n=0;n<1800;n++)if(view.getUint32(n*8000)!==n)throw Error('order '+n);}''')
        page.evaluate('recorder.load()')
        expect(page.locator('#recordingList')).to_contain_text('1:00:00')
        assert not errors, errors
        context.close()
    print('PASS call recording: both sides, playback across refresh and reload, lost link, full storage, closed page, device scope, long recording')


if __name__ == '__main__':
    main()
