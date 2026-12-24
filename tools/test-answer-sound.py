#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Real encrypted sound between Chromium and the device's own transport code.

The production AudioLink talks to a synthetic peer built from native/audio-alsa,
through a local UDP relay that adds delay, jitter, loss and outages. Both sides
send known tones. No device, call, sound card or outside network is involved.

  cargo build --manifest-path native/audio-alsa/Cargo.toml --locked
  python3 tools/test-answer-sound.py
"""
import heapq
import json
import os
from pathlib import Path
import random
import re
import select
import socket
import subprocess
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / 'crates/edge/src/web'
PEER = Path(os.environ.get('RUSTSIMHUB_AUDIO_PEER', ROOT / 'native/audio-alsa/target/debug/rustsimhub-audio-alsa'))
ORIGIN = 'http://localhost:9'
HOST = '127.0.0.1'
PAGE = r'''<!doctype html><meta charset="utf-8"><audio id="a"></audio><script type="module">
import {AudioLink} from '/media.js';
const context=new AudioContext(),audio=document.getElementById('a');
window.boxes=[];window.rate=context.sampleRate;window.states=[];
const link=window.link=new AudioLink(audio,(text,state)=>states.push([Math.round(performance.now()),state,text]));
const level=(x,hz)=>{let re=0,im=0;for(let i=0;i<x.length;i++){const p=2*Math.PI*hz*i/context.sampleRate;re+=x[i]*Math.cos(p);im+=x[i]*Math.sin(p);}return 2*Math.hypot(re,im)/x.length;};
let source=null;
const tap=context.createScriptProcessor(1024,1,1);tap.connect(context.destination);
tap.onaudioprocess=e=>{const x=e.inputBuffer.getChannelData(0);boxes.push([performance.now(),level(x,1000),level(x,440)]);};
setInterval(()=>{if(audio.srcObject&&source?.mediaStream!==audio.srcObject){source?.disconnect();source=context.createMediaStreamSource(audio.srcObject);source.connect(tap);}},5);
window.run=async(first,token,lease)=>{
 await context.resume();
 const o=context.createOscillator(),d=context.createMediaStreamDestination();o.frequency.value=600;o.connect(d);o.start();window.stream=d.stream;
 if(first)await link.preanswer({token,lease:null},{stream:d.stream});else await link.prime(d.stream);
 const prepared=link.state;
 window.active=performance.now();                       // the call is answered here
 await link.start({token,lease},{stream:d.stream});
 return prepared;
};
window.quality=async()=>{const r={};(await link.pc.getStats()).forEach(s=>{if(s.type==='inbound-rtp')Object.assign(r,{received:s.packetsReceived,lost:s.packetsLost,samples:s.totalSamplesReceived,concealed:s.concealedSamples});});return r;};
window.booted=true;
</script>'''


class Relay:
    """Carries datagrams both ways between the browser and the peer."""

    def __init__(self, delay=0, jitter=0, loss=0, seed=1):
        self.front, self.back = [socket.socket(socket.AF_INET, socket.SOCK_DGRAM) for _ in range(2)]
        for s in (self.front, self.back):
            s.bind((HOST, 0))
        self.delay, self.jitter, self.loss = delay, jitter, loss
        self.random, self.outage, self.closed = random.Random(seed), False, False
        self.browser = self.device = None
        self.passed = self.dropped = 0
        self.thread = threading.Thread(target=self.work, daemon=True)
        self.thread.start()

    def work(self):
        queue, order = [], 0
        while not self.closed:
            now = time.monotonic()
            while queue and queue[0][0] <= now:
                _, _, out, data = heapq.heappop(queue)
                target = self.browser if out is self.front else self.device
                if target:
                    out.sendto(data, target)
            wait = min(.02, max(0, queue[0][0] - now)) if queue else .02
            for s in select.select([self.front, self.back], [], [], wait)[0]:
                data, sender = s.recvfrom(2048)
                if s is self.front:
                    self.browser = sender
                if self.outage or self.random.random() < self.loss:
                    self.dropped += 1
                    continue
                self.passed += 1
                order += 1
                late = self.delay + self.random.uniform(0, self.jitter)
                heapq.heappush(queue, (time.monotonic() + late, order, self.back if s is self.front else self.front, data))

    def close(self):
        self.closed = True
        self.thread.join()
        self.front.close()
        self.back.close()


def private(path, text):
    part = path.with_name(path.name + '.writing')
    part.write_text(text)
    part.chmod(0o600)
    part.rename(path)


def candidates(sdp, port):
    """Points the only usable host address of a description at the relay."""
    kept, result = 0, []
    for line in sdp.splitlines():
        if line.startswith('a=candidate:'):
            part = line.split()
            if part[2].lower() != 'udp' or part[4] != HOST or part[7] != 'host' or kept:
                continue
            kept, part[5] = int(part[5]), str(port)
            line = ' '.join(part)
        result.append(line)
    assert kept, 'no loopback address offered'
    return kept, '\r\n'.join(result) + '\r\n'


class Device:
    """What Edge and the worker answer, on top of the real transport."""

    def __init__(self, base, relay, seconds):
        self.base, self.relay, self.seconds = base, relay, seconds
        self.process, self.session, self.active, self.log, self.silent = None, None, False, [], False

    def answer(self, body):
        command = body['command']
        op, session = command['op'], command['session']
        self.log.append(op)
        if self.silent:
            return None
        if op in ('connect', 'prepare'):
            assert self.process is None and (body['lease'] is None) == (op == 'connect')
            self.session = session
            port, offer = candidates(command['offer'], self.relay.back.getsockname()[1])
            private(self.base / 'config.json', json.dumps({'mode': 'answer_synthetic_gated', 'bind': HOST + ':0', 'peer_ip': HOST,
                    'seconds': self.seconds, 'core_socket': None, 'core_uid': None, 'tone': True}))
            private(self.base / 'offer.sdp', offer)
            self.process = subprocess.Popen([PEER, '--rtc-lan-peer', self.base / 'config.json'],
                    stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
            return self.reply('handshaking', self.wait('answer.sdp'))
        assert session == self.session
        if op == 'activate':
            assert body['lease'] and not self.active and (self.base / 'verified.json').exists()
            private(self.base / 'synthetic-start', 'start\n')
            self.active = True
        if op == 'stop':
            return self.reply('closed')
        return self.reply('active' if self.active else 'verified' if (self.base / 'verified.json').exists() else 'handshaking')

    def wait(self, name):
        for _ in range(400):
            if (self.base / name).exists():
                port, text = candidates((self.base / name).read_text(), self.relay.front.getsockname()[1])
                self.relay.device = (HOST, port)
                return text
            time.sleep(.01)
        raise AssertionError('the peer gave no answer')

    def reply(self, phase, answer=None):
        return {'session': self.session, 'phase': phase, 'answer': answer, 'pcm_opened': phase == 'active', 'failure': None}

    def result(self):
        _, errors = self.process.communicate(timeout=40)
        assert self.process.returncode == 0, errors
        return json.loads((self.base / 'result.json').read_text())


def session(name, first, seconds, network, after=None):
    relay = Relay(**network)
    with tempfile.TemporaryDirectory() as directory, sync_playwright() as play:
        base = Path(directory)
        base.chmod(0o700)
        device = Device(base, relay, seconds)
        browser = play.chromium.launch(args=['--allow-loopback-in-peer-connection', '--autoplay-policy=no-user-gesture-required'])
        try:
            context = browser.new_context(permissions=['microphone'])  # otherwise addresses stay hidden
            page = context.new_page()

            def route(r):
                path = r.request.url.removeprefix(ORIGIN)
                if path == '/api/media/v1':
                    body = r.request.post_data_json
                    value = device.answer(body)
                    if value is None:
                        return r.abort()
                    return r.fulfill(json={'protocol': 1, 'id': body['id'], 'result': value})
                kind = 'text/javascript' if path.endswith('.js') else 'text/html'
                text = (WEB / 'media.js').read_text() if path.endswith('.js') else PAGE
                return r.fulfill(body=text, content_type=kind + '; charset=utf-8')
            page.route('**/*', route)
            page.goto(ORIGIN + '/')
            page.wait_for_function('()=>window.booted')
            lease = {'call_id': 'synthetic', 'boot': 'b' * 64, 'generation': 1, 'line': 1, 'expires_in_seconds': 30}
            prepared = page.evaluate('([f,t,l])=>run(f,t,l)', [first, 'a' * 64, lease])
            assert prepared == ('ready' if first else 'primed'), prepared
            started = time.monotonic()
            facts = after(page, relay, device) if after else {}
            page.wait_for_timeout(max(0, seconds - .7 - (time.monotonic() - started)) * 1000)
            quality = page.evaluate('link.pc?quality():null')
            boxes, active, heard, state, rate = page.evaluate('[boxes,active,link.heardAt,link.state,rate]')
            page.evaluate('link.stop()')
        finally:
            browser.close()
            if device.process and device.process.poll() is None and not device.active:
                device.process.kill()
        result = device.result()
    relay.close()
    if facts.pop('gone', False):
        return dict(facts, name=name, state=state, peer_closed=result['peer_closed'], relay_dropped=relay.dropped)
    step = 1024_000 / rate  # one analysed block, in milliseconds
    marker = [t for t, a, b in boxes if t > active and a > .05 and a > b]
    steady = [t for t, a, b in boxes if t > active and b > .05 and b > a]
    assert marker and steady, f'{name}: nothing heard'
    facts.update(name=name, state=state, first_sound_ms=round(min(marker) - active), counter_ms=round(heard - active),
        beginning_ms=round(len(marker) * step), steady_share=round(len(steady) * step / (max(steady) - min(steady)), 2),
        longest_gap_ms=round(max(b - a for a, b in zip(steady, steady[1:]))), lost=quality['lost'],
        concealed=round(quality['concealed'] / quality['samples'], 3), up_ms=result['first_loud_ms'], up_frames=result['loud_frames'],
        up_seconds=round((result['last_loud_ms'] - result['first_loud_ms']) / 1000, 1), relay_dropped=relay.dropped, seconds=seconds)
    assert device.log.count('activate') == 1 and device.log.count('connect') + device.log.count('prepare') == 1
    return facts


def outage(page, relay, device):
    page.wait_for_timeout(4000)
    relay.outage = True
    page.wait_for_timeout(2500)
    relay.outage = False
    return {}


def gone(page, relay, device):
    page.wait_for_timeout(1500)
    relay.outage, since = True, time.monotonic()
    page.wait_for_function("()=>link.state==='closed'", timeout=15000)
    return {'gone': True, 'closed_after_s': round(time.monotonic() - since, 1),
            'microphone_stopped': page.evaluate("stream.getTracks().every(t=>t.readyState==='ended')")}


def lost_replies(page, relay, device):
    page.wait_for_timeout(2500)
    device.silent = True
    page.wait_for_timeout(5000)
    device.silent = False
    return {}


WEAK = {'delay': .06, 'jitter': .04, 'loss': .05}
FAR = {'delay': .1}
CASES = [
    ('good network, connected first', True, 6, {}, None),
    ('distant, connected after answering', False, 6, FAR, None),
    ('distant, connected first', True, 6, FAR, None),
    ('weak network', True, 26, WEAK, None),
    ('outage of 2.5 s', True, 14, FAR, outage),
    ('status replies lost for 5 s', True, 14, {}, lost_replies),
    ('network gone for good', True, 14, {}, gone),
]


def main():
    assert PEER.exists(), 'build native/audio-alsa first'
    with ThreadPoolExecutor(3) as pool:
        rows = list(pool.map(lambda c: session(*c), CASES))
    for row in rows:
        print(json.dumps(row, ensure_ascii=False))
    *rows, dead = rows
    good, late, early, weak, broken, silent = rows
    assert dead['state'] == 'closed' and dead['peer_closed'] and dead['microphone_stopped'] and dead['closed_after_s'] < 12, dead
    for row in rows:
        assert row['state'] == 'active', row
        assert row['up_seconds'] > row['seconds'] - 2.5, row           # still heard at the end, both ways
        assert abs(row['counter_ms'] - row['first_sound_ms']) < 400, row
        assert row['beginning_ms'] >= (150 if row in (weak,) else 220), row
    assert good['first_sound_ms'] < 500 and good['steady_share'] > .95, good
    assert early['first_sound_ms'] + 300 < late['first_sound_ms'], (early, late)
    assert weak['steady_share'] > .8 and weak['lost'] > 0, weak
    assert broken['steady_share'] < good['steady_share'], broken       # the outage was real
    assert silent['longest_gap_ms'] < 200, silent
    print('PASS sound both ways, whole first words, weak network, outage and lost replies; synthetic only')


if __name__ == '__main__':
    main()
