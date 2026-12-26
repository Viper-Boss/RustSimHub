#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Calls from another network, for real, in networks that exist only here.

Chromium runs the production phone.js and media.js in one network, the device's
own transport code in a second, a real coturn (configured by tools/turn-relay)
in a third, with a router doing address translation between them. Both sides
send known tones. No device, call, sound card, account or outside network.

  cargo build --manifest-path native/audio-alsa/Cargo.toml --locked --features turn-relay
  python3 tools/test-remote-call.py            # needs root, coturn, certutil, iproute2

Not run in CI. It does not replace a call over a real mobile network.
"""
import base64
import contextlib
import hashlib
import hmac
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools/turn-relay'))
WEB = ROOT / 'crates/edge/src/web'
PEER = Path(os.environ.get('RUSTSIMHUB_AUDIO_PEER', ROOT / 'native/audio-alsa/target/debug/rustsimhub-audio-alsa'))
CHROMIUM = os.environ.get('RUSTSIMHUB_CHROMIUM', '/opt/pw-browsers/chromium')
ORIGIN = 'http://localhost:9'
DEVICE, SEEN = '192.168.50.2', '192.168.50.1'     # what the device calls every browser
RELAY, CLOUD, NAME = '9.9.9.9', '172.31.0.2', 'relay.example.org'
CORE, EDGE, MEDIA = 986, 985, 984
PAGE = r'''<!doctype html><meta charset="utf-8"><audio id="a"></audio><script type="module">
import {AudioLink} from '/media.js';import {DailyPhone} from '/phone.js';
const context=new AudioContext(),audio=document.getElementById('a'),CALL='00000000-0000-4000-8000-000000000001';
window.boxes=[];window.said=[];window.sent=[];window.tracks=[];
navigator.mediaDevices.getUserMedia=async()=>{
 const o=context.createOscillator(),d=context.createMediaStreamDestination();o.frequency.value=600;o.connect(d);o.start();
 tracks.push(...d.stream.getTracks());return d.stream;};
const Peer=RTCPeerConnection;
window.RTCPeerConnection=class extends Peer{constructor(c){super(c);this.addEventListener('icecandidateerror',e=>said.push(`ice ${e.errorCode} ${e.errorText}`));}};
const link=window.link=new AudioLink(audio,(text,state)=>said.push(state+' '+text));
const level=(x,hz)=>{let re=0,im=0;for(let i=0;i<x.length;i++){const p=2*Math.PI*hz*i/context.sampleRate;re+=x[i]*Math.cos(p);im+=x[i]*Math.sin(p);}return 2*Math.hypot(re,im)/x.length;};
let source=null;
const tap=context.createScriptProcessor(1024,1,1);tap.connect(context.destination);
tap.onaudioprocess=e=>{const x=e.inputBuffer.getChannelData(0);boxes.push([performance.now(),Math.max(level(x,1000),level(x,440))]);};
setInterval(()=>{if(audio.srcObject&&source?.mediaStream!==audio.srcObject){source?.disconnect();source=context.createMediaStreamSource(audio.srcObject);source.connect(tap);}},5);
const parts=new Map(),make=id=>({id,value:'',dataset:{},classList:{add(){},remove(){}},setAttribute(){},replaceChildren(){},append(){}});
const page={getElementById:id=>parts.get(id)||(parts.set(id,make(id)),parts.get(id)),createElement:make};
let pending=null,lease=null,calls=[],operation=null;
const phone=window.phone=new DailyPhone({document:page,audio,audioReady:()=>true,blocked:()=>false,token:()=>'a'.repeat(64),
 context:l=>({token:'a'.repeat(64),lease:l}),getPending:()=>pending,setPending:async v=>{pending=v;},setLease:l=>{lease=l;},
 getActiveCall:()=>null,setActiveCall:async()=>{},archiveKnown:async()=>{},archivePending:async()=>{},
 request:async c=>{
  sent.push(c.op);
  if(c.op==='line_status')return{status:'ready',line:2};
  if(c.op==='call_status')return{available:true,live_calls:calls,active_calls:calls.length};
  if(c.op==='call_detail')return{id:c.call_id,line:2,availability:'observed',number:'+12025550123'};
  if(c.op==='prepare_call')return{operation:operation={id:crypto.randomUUID(),state:'prepared',line:2,call_id:null}};
  if(c.op==='submit_call'){calls=[{id:CALL,line:2,direction:2,modem_state:4,state:'active',availability:'observed'}];
   return{operation:operation={...operation,state:'submitted',call_id:CALL},lease:{call_id:CALL,line:2,boot:'b'.repeat(64),generation:1,expires_in_seconds:30}};}
  if(c.op==='renew_call')return{lease:{...c.lease,expires_in_seconds:30}};
  if(c.op==='call_operation')return{operation};
  throw Error('unexpected '+c.op);
 },audio:link});
window.call=async(route,relay)=>{
 link.relayAvailable=relay;link.setRoute(route);await context.resume();
 page.getElementById('phone-number').value='+12025550123';
 phone.start();await phone.run(()=>phone.begin('dial'));await phone.refresh();
 return page.getElementById('phone-state').textContent;
};
window.heard=ms=>{const now=performance.now(),recent=boxes.filter(b=>b[0]>now-ms);return recent.filter(b=>b[1]>.05).length/Math.max(1,recent.length);};
window.booted=true;
</script>'''


def run(*command, **options):
    return subprocess.run([str(c) for c in command], check=True, capture_output=True, text=True, **options).stdout


def inside(space, *command, **options):
    return subprocess.Popen(['ip', 'netns', 'exec', space, *map(str, command)], **options)


def private(path, text):
    part = path.with_name(path.name + '.writing')
    part.write_text(text)
    part.chmod(0o600)
    part.rename(path)


def names(address):
    """The router's name service: knows the relay and nothing else."""
    service = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    service.bind((address, 53))
    known = b''.join(bytes([len(x)]) + x.encode() for x in NAME.split('.')) + b'\0'
    while True:
        query, sender = service.recvfrom(512)
        end = query.index(b'\0', 12) + 5
        found = query[12:end].lower() == known + b'\0\1\0\1'
        answer = b'\xc0\x0c\0\1\0\1\0\0\0\x3c\0\4' + socket.inet_aton(RELAY) if found else b''
        service.sendto(query[:2] + b'\x81\x80\0\1' + bytes([0, found]) + b'\0\0\0\0' + query[12:end] + answer, sender)


class Networks:
    """browser (two uplinks) - router with address translation - device, relay."""

    def __init__(self, base, cloud):
        self.base, self.cloud, self.coturn = base, cloud, None
        run('mount', '--make-rprivate', '/')
        run('mount', '-t', 'tmpfs', 'tmpfs', '/run')
        (base / 'resolv').write_text('nameserver 10.20.0.1\nnameserver 10.21.0.1\n')
        run('mount', '--bind', base / 'resolv', '/etc/resolv.conf')
        Path('/run/netns').mkdir()
        for space in ('dev', 'browser', 'relay'):
            run('ip', 'netns', 'add', space)
            run('ip', '-n', space, 'link', 'set', 'lo', 'up')
        run('ip', 'link', 'set', 'lo', 'up')
        self.link('todev', 'dev', 'wlan0', '192.168.50')
        self.link('tohome', 'browser', 'eth0', '10.20.0')
        self.link('tomobile', 'browser', 'eth1', '10.21.0', up=False)
        # Both interfaces now exist. Keep the test resolver off all other links.
        for address in ('10.20.0.1', '10.21.0.1'):
            threading.Thread(target=names, args=(address,), daemon=True).start()
        self.link('torelay', 'relay', 'eth0', '172.31.0' if cloud else '9.9.9', None if cloud else '9')
        Path('/proc/sys/net/ipv4/ip_forward').write_text('1')
        run('iptables', '-t', 'nat', '-A', 'POSTROUTING', '-o', 'todev', '-j', 'MASQUERADE')
        if cloud:
            run('iptables', '-t', 'nat', '-A', 'PREROUTING', '-d', RELAY, '-p', 'tcp', '--dport', '5349', '-j', 'DNAT', '--to-destination', CLOUD)

    def link(self, here, space, there, net, last=None, up=True):
        run('ip', 'link', 'add', here, 'type', 'veth', 'peer', 'name', there, 'netns', space)
        run('ip', 'addr', 'add', net + '.1/24', 'dev', here)
        run('ip', 'link', 'set', here, 'up')
        run('ip', '-n', space, 'addr', 'add', f'{net}.{last or 2}/24', 'dev', there)
        if up:
            self.use(space, there, net)

    def use(self, space, there, net):
        run('ip', '-n', space, 'link', 'set', there, 'up')
        run('ip', '-n', space, 'route', 'replace', 'default', 'via', net + '.1')

    def separate(self):
        """No path between browser and device, as behind two carrier routers."""
        run('iptables', '-A', 'FORWARD', '-o', 'todev', '!', '-i', 'torelay', '-j', 'DROP')
        run('iptables', '-A', 'FORWARD', '-i', 'todev', '!', '-o', 'torelay', '-j', 'DROP')

    def switch(self):
        """Wi-Fi goes away; a moment later the phone network is there."""
        run('ip', '-n', 'browser', 'link', 'set', 'eth0', 'down')
        time.sleep(1.5)
        self.use('browser', 'eth1', '10.21.0')

    def certificates(self):
        import setup
        import test_setup
        test_setup.authority(self.base)
        test_setup.issue(self.base, NAME)
        server = self.base / 'server'
        server.mkdir()
        shutil.copy(self.base / 'leaf.pem', server / 'fullchain.pem')
        shutil.copy(self.base / 'leaf.key', server / 'privkey.pem')
        with contextlib.redirect_stdout(sys.stderr):
            setup.main(['--hostname', NAME, '--address', RELAY, '--certificate', str(server / 'fullchain.pem'),
                        '--key', str(server / 'privkey.pem'), '--ca', str(self.base / 'ca.pem'), '--out', str(self.base / 'made'),
                        *(['--private-address', CLOUD] if self.cloud else [])])
        conf = self.base / 'made/turnserver.conf'
        conf.write_text(conf.read_text().replace(str(setup.SERVER_FILES), str(server)))
        self.registration = json.loads((self.base / 'made/remote.json').read_text())
        # The browser trusts the same authority the way a person would install it.
        store = self.base / 'home/.pki/nssdb'
        store.mkdir(parents=True)
        run('certutil', '-d', f'sql:{store}', '-N', '--empty-password')
        run('certutil', '-d', f'sql:{store}', '-A', '-t', 'C,,', '-n', 'synthetic', '-i', self.base / 'ca.pem')

    def relay(self):
        self.coturn = inside('relay', 'turnserver', '-c', self.base / 'made/turnserver.conf', '--log-file', 'stdout',
                             '--pidfile', self.base / 'coturn.pid', '-b', self.base / 'coturn.db',
                             stdout=(self.base / 'coturn.log').open('a'), stderr=subprocess.STDOUT)
        for _ in range(100):
            if '5349' in run('ip', 'netns', 'exec', 'relay', 'ss', '-Hltn'):
                return
            time.sleep(.05)
        raise AssertionError('coturn did not start:\n' + (self.base / 'coturn.log').read_text()[-2000:])

    def access(self):
        name = f'{int(time.time()) + 3600}:rsh'
        password = base64.b64encode(hmac.new(self.registration['secret'].encode(), name.encode(), hashlib.sha1).digest()).decode()
        return {'url': f'turns:{NAME}:5349?transport=tcp', 'username': name, 'credential': password, 'expires_in_seconds': 3600}

    def close(self):
        if self.coturn and self.coturn.poll() is None:
            self.coturn.terminate()
            self.coturn.wait(10)


def candidates(sdp, kept):
    lines = [x for x in sdp.splitlines() if not x.startswith('a=candidate:') or kept(x.split())]
    return '\r\n'.join(lines) + '\r\n'


class NoRelay(Exception):
    pass


def relayed(sdp):
    """The checks of Edge's offer_for_relay, whose own tests are in Rust."""
    chosen = candidates(sdp, lambda p: p[2].lower() == 'udp' and p[7] == 'relay' and re.fullmatch(r'[\d.]+', p[4]))
    if chosen.count('a=candidate:') != 1:
        raise NoRelay(sdp.count('a=candidate:'))
    key = re.search(r'a=fingerprint:sha-256 ([0-9A-Fa-f:]+)', chosen)[1]
    return chosen, list(bytes.fromhex(key.replace(':', '')))


class Synthetic:
    """Answers like Edge and the worker, with the device's own transport."""

    def __init__(self, networks, base):
        self.networks, self.base, self.log, self.sessions = networks, base, [], {}

    def answer(self, body):
        command = body['command']
        op, session = command['op'], command['session']
        self.log.append(op + ('+relay' if command.get('relay') else ''))
        if op == 'relay':
            return {'session': session, 'phase': 'closed', 'pcm_opened': False, 'relay': self.networks.access()}
        if op in ('connect', 'prepare'):
            base = self.base / session
            base.mkdir(mode=0o700)
            unnamed = not command.get('relay')
            if unnamed:
                offer = candidates(command['offer'], lambda p: p[4] == SEEN)
                assert 'a=candidate' not in offer, 'the browser cannot know the address the device sees'
                config = {'mode': 'answer_synthetic_gated', 'bind': DEVICE + ':0', 'peer_ip': SEEN, 'seconds': 30, 'tone': True}
            else:
                offer, key = relayed(command['offer'])
                config = {'seconds': 30, 'peer_key': key}
                private(base / 'remote.json', json.dumps(self.networks.registration))
            private(base / 'offer.sdp', offer)
            private(base / 'config.json', json.dumps(config))
            self.sessions[session] = inside('dev', PEER, '--rtc-lan-peer' if unnamed else '--rtc-relay-peer', base / 'config.json',
                                            stdout=subprocess.DEVNULL, stderr=(base / 'errors').open('w'))
            for _ in range(700):
                if (base / 'answer.sdp').exists():
                    return self.reply(session, 'handshaking', (base / 'answer.sdp').read_text(), unnamed)
                if self.sessions[session].poll() is not None:
                    return None
                time.sleep(.01)
            return None
        base = self.base / session
        if op == 'activate':
            private(base / 'synthetic-start', 'start\n')
        if op == 'stop' or self.sessions[session].poll() is not None:
            return self.reply(session, 'closed')
        active = (base / 'synthetic-start').exists()
        return self.reply(session, 'active' if active else 'verified' if (base / 'verified.json').exists() else 'handshaking')

    @staticmethod
    def reply(session, phase, answer=None, unnamed=False):
        value = {'session': session, 'phase': phase, 'answer': answer, 'pcm_opened': phase == 'active', 'failure': None}
        return dict(value, peer_unnamed=True) if unnamed else value

    def results(self):
        rows = []
        for session, process in self.sessions.items():
            try:
                process.wait(8)
            except subprocess.TimeoutExpired:
                process.kill()
            done = self.base / session / 'result.json'
            rows.append(json.loads(done.read_text()) if done.exists() else None)
        return rows


class Worker:
    """The installed media service itself, reached as Edge reaches it."""

    def __init__(self, networks, base):
        self.networks, self.base, self.log, self.streams = networks, base, [], {}
        accounts = base / 'passwd'
        accounts.write_text(Path('/etc/passwd').read_text() + ''.join(
            f'rustsimhub-{n}:x:{u}:{u}::/nonexistent:/usr/sbin/nologin\n' for n, u in (('core', CORE), ('edge', EDGE), ('media', MEDIA))))
        accounts.chmod(0o644)
        run('mount', '--bind', accounts, '/etc/passwd')
        self.binary = Path('/run/worker')
        shutil.copy(PEER, self.binary)
        ipc, config = Path('/run/rustsimhub/media'), Path('/run/media-config')
        for path in (ipc, config):
            path.mkdir(parents=True)
            os.chown(path, MEDIA, EDGE)
        ipc.chmod(0o2750)
        config.chmod(0o700)
        self.files = {'config.json': {'control_socket': str(ipc / 'control.sock'), 'core_socket': '/run/rustsimhub/core/media.sock',
                                      'bind_ip': DEVICE}, 'remote.json': networks.registration}
        for name, value in self.files.items():
            private(config / name, json.dumps(value))
            os.chown(config / name, MEDIA, MEDIA)
        self.ipc, self.config = ipc, config
        self.checked = self.command('--check-remote-relay', config / 'remote.json', stdout=subprocess.PIPE, text=True).communicate(timeout=15)[0]
        self.process = self.command('--serve-worker', config / 'config.json', stderr=(base / 'worker.log').open('w'))
        for _ in range(100):
            if (ipc / 'remote.sock').exists() and (ipc / 'control.sock').exists():
                break
            time.sleep(.05)

    def command(self, *args, **options):
        return inside('dev', 'setpriv', '--reuid', MEDIA, '--regid', MEDIA, '--groups', EDGE, self.binary, *args, **options)

    def exchange(self, session, command, keep=True):
        stream = self.streams.get(session)
        if not stream:
            stream = socket.socket(socket.AF_UNIX)
            stream.settimeout(12)
            os.setegid(EDGE)
            os.seteuid(EDGE)
            try:
                stream.connect(str(self.ipc / 'remote.sock'))
            finally:
                os.seteuid(0)
                os.setegid(0)
            if keep:
                self.streams[session] = stream
            self.number = 0  # each connection counts its own requests
        self.number += 1
        data = json.dumps({'protocol': 2, 'id': self.number, 'command': dict(command, session=session)}).encode()
        try:
            stream.sendall(struct.pack('>I', len(data)) + data)
            head = stream.recv(4, socket.MSG_WAITALL)
        except ConnectionError:
            head = b''
        if len(head) < 4:
            self.log.append((command['op'], 'closed'))
            return None
        size = struct.unpack('>I', head)[0]
        reply = json.loads(stream.recv(size, socket.MSG_WAITALL))['result']
        self.log.append((command['op'], reply))
        if not keep:
            stream.recv(1)  # Edge waits for this end too: one connection at a time
        assert 'secret' not in json.dumps(reply)
        return reply.get('Ok')

    def answer(self, body):
        command = body['command']
        op, session = command['op'], command['session']
        if op == 'relay':
            access = self.exchange(session, {'op': 'access', 'relay_handle': 'primary'}, keep=False)['access']
            return {'session': session, 'phase': 'closed', 'pcm_opened': False, 'relay': {
                'url': f"turns:{access['host']}:{access['port']}?transport=tcp", 'username': access['username'],
                'credential': access['credential'], 'expires_in_seconds': access['expires_in_seconds']}}
        if op in ('connect', 'prepare'):
            offer, key = relayed(command['offer'])
            self.key = key
            sent = {'op': 'prepare', 'relay_handle': 'primary', 'expected_peer': key, 'offer': offer}
        elif op == 'activate':
            # A well-formed ticket that no Core ever issued.
            sent = {'op': 'authorize', 'credentials': {'boot': 'b' * 64, 'ticket': 'c' * 64, 'peer_key': self.key}}
        else:
            sent = {'op': 'stop' if op == 'stop' else 'inspect'}
        value = self.exchange(session, sent)
        return value and {k: value[k] for k in ('session', 'phase', 'answer', 'pcm_opened', 'failure')}


def scenario(name, base):
    from playwright.sync_api import sync_playwright
    networks = Networks(base, cloud=name in ('relay-cloud', 'switch-relay'))
    networks.certificates()
    home = base / 'chromium'
    home.write_text(f'#!/bin/sh\nexport HOME={base}/home CHROMIUM_KEEP_HOME=1\nexec ip netns exec browser {CHROMIUM} --no-proxy-server "$@"\n')
    home.chmod(0o755)
    relay = name not in ('direct', 'switch-direct')
    if relay:
        networks.separate()
        networks.relay()
    device = (Worker if name == 'worker' else Synthetic)(networks, base)
    with sync_playwright() as play:
        browser = play.chromium.launch(executable_path=str(home), args=['--autoplay-policy=no-user-gesture-required'])
        try:
            page = browser.new_context(permissions=['microphone']).new_page()

            def route(r):
                path = r.request.url.removeprefix(ORIGIN)
                if path == '/api/media/v1':
                    body = r.request.post_data_json
                    try:
                        value = device.answer(body)
                    except NoRelay as reason:
                        device.log.append(f'no relay address ({reason})')
                        return r.fulfill(status=400, json={'error': 'media_no_relay_candidate'})
                    return r.fulfill(json={'protocol': 1, 'id': body['id'], 'result': value}) if value else r.fulfill(status=503, json={})
                if path.endswith('.js'):
                    return r.fulfill(body=(WEB / path[1:]).read_text(), content_type='text/javascript; charset=utf-8')
                return r.fulfill(body=PAGE, content_type='text/html; charset=utf-8')
            page.route('**/*', route)
            page.goto(ORIGIN + '/')
            page.wait_for_function('()=>window.booted')
            chosen = 'relay' if name in ('relay-cloud', 'worker') else 'auto'
            began = time.monotonic()
            said = page.evaluate('([a,b])=>call(a,b)', [chosen, relay])
            facts = {'name': name, 'said': said, 'path': page.evaluate('link.path'), 'connected_s': round(time.monotonic() - began, 1)}
            state = 'link.state'
            if name == 'worker':
                facts.update(checked=device.checked.strip(), state=page.evaluate(state), stopped=page.evaluate("tracks.every(t=>t.readyState==='ended')"),
                             prepared=[r['Ok']['phase'] for op, r in device.log if 'Ok' in r],
                             authorized=[r for op, r in device.log if op == 'authorize'])
                return worker_facts(facts, device)
            assert page.evaluate(state) == 'active', (facts, page.evaluate('said'), [x for x in device.log if x != 'poll'])
            page.wait_for_timeout(3000)
            facts['heard'] = round(page.evaluate('heard(2000)'), 2)
            if name.startswith('switch') or name == 'relay-gone':
                broken = time.monotonic()
                if name == 'relay-gone':
                    networks.close()
                    page.wait_for_function("()=>link.state==='closed'", timeout=15000)
                    facts['stopped'] = page.evaluate("tracks.every(t=>t.readyState==='ended')")
                    page.wait_for_timeout(3000)
                    assert page.evaluate(state) != 'active'
                    networks.relay()
                else:
                    networks.switch()
                    page.wait_for_function("()=>link.state!=='active'", timeout=15000)
                page.wait_for_function("()=>link.state==='active'", timeout=45000)
                facts.update(recovered_s=round(time.monotonic() - broken, 1), path_after=page.evaluate('link.path'))
                page.wait_for_timeout(3000)
                facts['heard_after'] = round(page.evaluate('heard(2000)'), 2)
            page.evaluate('link.stop()')
            facts.update(sent=page.evaluate("sent.filter(o=>o==='submit_call').length"), log=[x for x in device.log if x != 'poll'],
                         device=[r and {k: r[k] for k in ('loud_frames', 'closed')} for r in device.results()])
        finally:
            browser.close()
            networks.close()
    return facts


def worker_facts(facts, device):
    listening = {p.name for p in device.ipc.iterdir()}
    # Without its registration, or with a broken one, local calls keep working.
    device.process.terminate()
    ended = device.process.wait(10)
    private(device.config / 'remote.json', '{"protocol":3}')
    os.chown(device.config / 'remote.json', MEDIA, MEDIA)
    again = device.command('--serve-worker', device.config / 'config.json', stderr=subprocess.PIPE, text=True)
    time.sleep(1)
    alone = {p.name for p in device.ipc.iterdir() if p.is_socket()}
    alive = again.poll() is None
    again.terminate()
    errors = again.communicate(timeout=10)[1]
    return dict(facts, listening=sorted(x for x in listening if not x.startswith('.')), ended=ended, alone=sorted(alone), alive=alive,
                errors=errors, log=(device.base / 'worker.log').read_text())


def expect(row):
    name = row['name']
    if name == 'worker':
        assert row['checked'] == 'remote_relay reachable=true session=false pcm_opened=false', row
        assert 'verified' in row['prepared'] and 'active' not in row['prepared'], row
        assert row['state'] == 'closed' and row['stopped'], row
        assert row['listening'] == ['control.sock', 'pcm.sock', 'remote.sock'] and row['ended'] == 0, row
        assert row['alive'] and row['alone'] == ['control.sock', 'pcm.sock'] and 'remote media unavailable' in row['errors'], row
        return
    assert row['heard'] > .9 and row['sent'] == 1, row
    assert row['path'] == ('direct' if name in ('direct', 'switch-direct') else 'relay'), row
    assert row['device'][-1]['loud_frames'] > 80 and row['device'][-1]['closed'], row
    if 'recovered_s' in row:
        assert row['heard_after'] > .9 and row['path_after'] == row['path'] and row['recovered_s'] < 45, row
        assert row['log'].count('activate') == 2, row
    if name == 'relay-gone':
        assert row['stopped'], row
        assert not any(x == 'prepare' for x in row['log'][row['log'].index('activate'):]), row
    if name == 'relay':
        assert row['log'][:4] == ['connect', 'stop', 'relay', 'connect+relay'], row


NAMES = ['direct', 'relay', 'relay-cloud', 'switch-direct', 'switch-relay', 'relay-gone', 'worker']


def main():
    assert PEER.exists(), 'build native/audio-alsa with --features turn-relay first'
    if len(sys.argv) == 3 and sys.argv[1] == '--inside':
        with tempfile.TemporaryDirectory() as directory:
            Path(directory).chmod(0o755)
            print(json.dumps(scenario(sys.argv[2], Path(directory)), ensure_ascii=False))
        return
    running, waiting, rows = {}, sys.argv[1:] or list(NAMES), []
    while running or waiting:
        while waiting and len(running) < 3:
            name = waiting.pop(0)
            assert name in NAMES
            running[name] = subprocess.Popen(['unshare', '-n', '-m', '-p', '-f', '--mount-proc', '--kill-child', sys.executable, __file__, '--inside', name],
                                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
            running[name].deadline = time.monotonic() + 75
        for name, process in list(running.items()):
            if time.monotonic() > process.deadline and process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
            if process.poll() is not None:
                out, errors = running.pop(name).communicate()
                rows.append((name, json.loads(out) if process.returncode == 0 else None, errors))
        time.sleep(.1)
    failed = 0
    for name, row, errors in rows:
        try:
            assert row, errors[-1500:]
            expect(row)
            print(json.dumps(row, ensure_ascii=False))
        except AssertionError as error:
            failed += 1
            print(f'FAIL {name}: {error}')
    if failed:
        sys.exit(1)
    print('PASS calls from another network: direct, relayed, after a network change; synthetic only')


if __name__ == '__main__':
    main()
