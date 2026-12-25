// SPDX-License-Identifier: AGPL-3.0-only
// Regression tests for PR #292 review comments:
// 1. Line swap during mic/audio wait cancels without prepare_call/submit_call.
// 2. Audio disconnect / mic track ended during second line_status cancels without submit_call.
// 3. Continuous DTMF never starves 30s lease renewal; expired lease stops DTMF & audio.
// 4. Manual connect() re-verifies lease & line after mic permission wait.
// 5. Reload after DTMF success retains independent activeCallRef so query() restores hangup/connect.
import assert from 'node:assert/strict';
import { DailyPhone } from '../crates/edge/src/web/phone.js';

const BOOT = 'a'.repeat(64);
const CALL_ID = '00000000-0000-4000-8000-000000000001';
const OP_DIAL = '00000000-0000-4000-8000-000000000010';
const OP_DTMF = '00000000-0000-4000-8000-000000000020';

function makeDom() {
  const els = new Map();
  const make = (id) => ({
    id, value: '', checked: false, disabled: false, hidden: false, readOnly: false, textContent: '',
    dataset: {}, classList: { remove() {}, add() {} },
    children: [],
    setAttribute() {},
    replaceChildren(...items) { this.children = items; },
    append(...items) { this.children.push(...items); },
  });
  return {
    getElementById(id) { if (!els.has(id)) els.set(id, make(id)); return els.get(id); },
    createElement(tag) { return make(tag); },
  };
}

function makeHarness(opts = {}) {
  const document = makeDom();
  document.getElementById('phone-number').value = '+12025550123';
  let now = 1000, line = opts.line ?? 2, calls = opts.calls ? [...opts.calls] : [];
  let pending = opts.pending ?? null, activeCall = opts.activeCall ?? null;
  let seq = 1, sent = [], lease = null, onSecondLine = opts.onSecondLine || null, lineReads = 0;
  const timers = [];
  const env = {
    performance: { now: () => now },
    crypto: { randomUUID: () => `00000000-0000-4000-8000-${String(seq++).padStart(12, '0')}` },
    setInterval(fn, ms) { const t = { fn, ms, cleared: false }; timers.push(t); return t; },
    clearInterval(t) { if (t) t.cleared = true; },
    setTimeout(fn, ms) { if (opts.deferTimers) { const t = { fn, ms, cleared: false }; timers.push(t); return t; } fn(); return 1; },
    clearTimeout(t) { if (t) t.cleared = true; },
  };
  let track = { readyState: 'live', enabled: true, stopped: false, stop() { this.stopped = true; this.readyState = 'ended'; } };
  const audio = {
    state: 'closed', muted: false, pc: { connectionState: 'connected' }, stream: null,
    async input() {
      track = { readyState: 'live', enabled: true, stopped: false, stop() { this.stopped = true; this.readyState = 'ended'; } };
      if (opts.onInput) await opts.onInput({ setLine: v => { line = v; }, advance: ms => { now += ms; }, track });
      const s = { getTracks: () => [track], getAudioTracks: () => [track] };
      this.stream = s;
      return s;
    },
    async connect(ctx, { stream }) {
      this.state = 'ready'; this.pc = { connectionState: 'connected' };
      if (opts.onConnect) await opts.onConnect({ setLine: v => { line = v; }, audio: this, track });
    },
    async preanswer() { this.state = 'ready'; this.pc = { connectionState: 'connected' }; },
    async start() { this.state = 'active'; },
    async hold() {},
    mute(m) { this.muted = !!m; },
    stop() { this.state = 'closed'; return Promise.resolve(); },
  };
  const phone = new DailyPhone({
    document, env, audio, audioReady: () => true,
    context: l => ({ token: 't'.repeat(64), lease: l }),
    getPending: () => pending,
    setPending: async v => { pending = v; },
    getActiveCall: () => activeCall,
    setActiveCall: async v => { activeCall = v; },
    archiveKnown: async () => {},
    archivePending: async () => {},
    blocked: () => false,
    setLease: l => { lease = l; },
    request: async cmd => {
      sent.push(cmd);
      if (opts.onRequest) {
        const custom = await opts.onRequest(cmd);
        if (custom !== null && custom !== undefined) return custom;
      }
      if (cmd.op === 'line_status') {
        lineReads++;
        if (onSecondLine && lineReads === 2) await onSecondLine({ audio, track, setLine: v => { line = v; } });
        return { status: 'ready', line };
      }
      if (cmd.op === 'call_status') return { available: true, live_calls: calls, active_calls: calls.filter(c => c.modem_state !== 7).length };
      if (cmd.op === 'call_detail') return { id: cmd.call_id, line, availability: 'observed', number: '+12025550123' };
      if (cmd.op === 'prepare_call') {
        const id = cmd.action === 'dtmf' ? OP_DTMF : OP_DIAL;
        return { operation: { id, state: 'prepared', line: cmd.line_epoch, call_id: cmd.call_id } };
      }
      if (cmd.op === 'submit_call') {
        if (opts.submitDelay) now += opts.submitDelay;
        const callId = CALL_ID;
        if (cmd.operation_id === OP_DIAL) {
          calls = [{ id: callId, line, direction: 2, modem_state: 4, state: 'active', availability: 'observed' }];
          return { operation: { id: OP_DIAL, state: 'submitted', line, call_id: callId }, lease: { call_id: callId, line, boot: BOOT, generation: 1, expires_in_seconds: 30 } };
        }
        return { operation: { id: cmd.operation_id, state: 'submitted', line, call_id: callId } };
      }
      if (cmd.op === 'call_operation') {
        const l = calls.length ? { call_id: CALL_ID, line, boot: BOOT, generation: 1, expires_in_seconds: 30 } : null;
        return { operation: { id: cmd.operation_id, state: 'submitted', line, call_id: CALL_ID }, lease: l };
      }
      if (cmd.op === 'renew_call') {
        return { lease: { ...cmd.lease, expires_in_seconds: 30 } };
      }
      throw Error('unexpected op ' + cmd.op);
    },
  });
  phone.start();
  lineReads = 0;
  return {
    phone, audio, sent, document, timers,
    advance: ms => { now += ms; },
    setLine: v => { line = v; },
    setCalls: v => { calls = v; },
    getPending: () => pending,
    getActiveCall: () => activeCall,
    getLease: () => lease,
  };
}

// 1. SIM swap during mic permission wait -> 0 prepare_call, 0 submit_call
{
  const h = makeHarness({ onInput: ({ setLine }) => setLine(3) });
  await h.phone.run(() => h.phone.begin('dial'));
  assert.equal(h.sent.filter(c => c.op === 'prepare_call').length, 0);
  assert.equal(h.sent.filter(c => c.op === 'submit_call').length, 0);
  assert.equal(h.audio.state, 'closed');
}

// 2a. Audio PC disconnected during second line_status -> 0 prepare_call, 0 submit_call
{
  const h = makeHarness({ onSecondLine: ({ audio }) => { audio.pc.connectionState = 'disconnected'; audio.state = 'closed'; } });
  await h.phone.run(() => h.phone.begin('dial'));
  assert.equal(h.sent.filter(c => c.op === 'prepare_call').length, 0);
  assert.equal(h.sent.filter(c => c.op === 'submit_call').length, 0);
}

// 2b. Mic track ended during second line_status on accept -> 0 prepare_call, 0 submit_call
{
  const incoming = [{ id: CALL_ID, line: 2, direction: 1, modem_state: 3, state: 'ringing_in', availability: 'observed' }];
  const h = makeHarness({ calls: incoming, onSecondLine: ({ track, audio }) => { track.stop(); audio.state = 'closed'; } });
  await h.phone.run(() => h.phone.begin('accept', CALL_ID));
  assert.equal(h.sent.filter(c => c.op === 'prepare_call').length, 0);
  assert.equal(h.sent.filter(c => c.op === 'submit_call').length, 0);
}

// 3. Continuous DTMF during working does NOT starve 30s lease renewal
{
  const h = makeHarness({ submitDelay: 350 });
  await h.phone.run(() => h.phone.begin('dial'));
  assert(h.phone.managing);
  h.advance(9000);
  h.phone.working = true; // Simulate in-flight DTMF colliding with 4s poll
  h.timers.find(t => !t.cleared && t.ms === 4000).fn();
  await Promise.resolve();
  await Promise.resolve();
  assert(h.sent.filter(c => c.op === 'renew_call').length >= 1, 'renew_call must run even when working=true');
}

// 4. Manual connect() after >31s elapsed during mic wait -> 0 audio start
{
  const h = makeHarness({
    onInput: ({ advance }) => advance(31_000),
  });
  await h.phone.run(() => h.phone.begin('dial'));
  h.audio.state = 'closed';
  await h.phone.run(() => h.phone.connect());
  assert.equal(h.audio.state, 'closed');
}

// 5. Dial -> DTMF success -> reload -> query() restores lease & hangup capability
{
  const h = makeHarness();
  await h.phone.run(() => h.phone.begin('dial'));
  assert(h.getActiveCall()?.id === OP_DIAL);
  h.document.getElementById('phone-tone').value = '1';
  await h.phone.run(() => h.phone.begin('dtmf', CALL_ID, '1'));
  assert.equal(h.getPending(), null, 'DTMF single receipt cleared');
  assert.equal(h.getActiveCall()?.id, OP_DIAL, 'Active call recovery ref retained independently');

  // Simulate reload with persisted activeCallRef only (pending=null)
  const reloaded = makeHarness({
    calls: [{ id: CALL_ID, line: 2, direction: 2, modem_state: 4, state: 'active', availability: 'observed' }],
    pending: null,
    activeCall: h.getActiveCall(),
  });
  assert.equal(reloaded.document.getElementById('phone-query').disabled, false);
  await reloaded.phone.run(() => reloaded.phone.query());
  assert(reloaded.phone.managing, 'query() restored active call control after reload');
  assert.equal(reloaded.getLease()?.call_id, CALL_ID);
  assert.equal(reloaded.audio.state, 'closed', 'query() must not auto-open mic');
}

// 6. Short remaining lease TTL (2s, 5s, 8s) renews before connect() opens audio
for (const ttl of [2, 5, 8]) {
  const events = [];
  const h = makeHarness({
    deferTimers: true,
    calls: [{ id: CALL_ID, line: 2, direction: 2, modem_state: 4, state: 'active', availability: 'observed' }],
    pending: null,
    activeCall: { id: OP_DIAL, type: 'call', kind: 'dial', line: 2, state: 'submitted' },
    onRequest: async cmd => {
      if (cmd.op === 'call_operation') {
        return {
          operation: { id: OP_DIAL, kind: 'dial', line: 2, state: 'submitted', call_id: CALL_ID },
          lease: { call_id: CALL_ID, line: 2, boot: BOOT, generation: 1, expires_in_seconds: ttl },
        };
      }
      if (cmd.op === 'renew_call') {
        events.push('renew');
        return { lease: { ...cmd.lease, expires_in_seconds: 30 } };
      }
      return null;
    },
  });
  const origStart = h.audio.start.bind(h.audio);
  h.audio.start = async (...args) => { events.push('audio'); return origStart(...args); };
  await h.phone.run(() => h.phone.query());
  await h.phone.run(() => h.phone.connect());
  assert.equal(events[0], 'renew', `TTL ${ttl}s must renew before starting audio`);
  assert.equal(events[1], 'audio', `TTL ${ttl}s must start audio after successful renewal`);
  assert.equal(h.getLease()?.expires_in_seconds, 30);
}

console.log('PASS PR #292 phone regressions: line-swap, audio-drop, DTMF lease renewal, reconnect fence, reload after DTMF, short-TTL renew');

// A delayed renewal, a stalled reader or throttling must not extend microphone use.
for (const cause of ['stalled', 'late', 'overload', 'reset', 'renewed']) {
  let release;
  const pending = new Promise(resolve => { release = resolve; });
  const h = makeHarness({deferTimers:true, onRequest:cmd => {
    if (cmd.op === 'renew_call') return pending;
  }});
  await h.phone.run(() => h.phone.begin('dial'));
  await h.phone.refresh();
  assert.equal(h.audio.state, 'active');
  const stream = h.audio.stream, old = h.getLease();
  const poll = h.timers.find(t => t.ms === 4000);
  const deadline = h.timers.find(t => t.ms === 30000 && !t.cleared);
  h.advance(8000);
  const renewal = h.phone.renewLeaseIfDue(h.phone.generation);
  assert.equal(h.sent.filter(c => c.op === 'renew_call').length, 1);
  const reply = {lease:{...old, expires_in_seconds:30}};
  if (cause === 'renewed') {
    release(reply); await renewal;
    h.advance(22000);
    deadline?.fn();
    assert.equal(h.audio.state, 'active');
    assert.notEqual(h.getLease(), old);
    assert.equal(h.phone.leaseRemainingMs(), 8000);
    h.phone.reset();
  } else {
    h.advance(22000);
    if (cause === 'reset') h.phone.reset();
    if (cause === 'late') { release(reply); await renewal; }
    if (cause === 'overload') {
      h.phone.nextPollAt = 60000;
      h.phone.working = true;
      poll.fn();
    }
    if (cause === 'stalled') deadline?.fn();
    assert.equal(h.audio.state, 'closed', cause+' did not close expired audio');
    assert.equal(h.getLease(), null);
    release(reply); await renewal;
    assert.equal(h.getLease(), null, 'late response cannot restore control');
    if (cause !== 'reset') assert.match(h.document.getElementById('phone-state').textContent, /到期/);
    h.phone.reset();
  }
  assert(stream.getTracks()[0].stopped);
  assert(h.document.getElementById('phone-connect').disabled);
  assert(h.document.getElementById('phone-tone-send').disabled);
  assert.equal(h.sent.filter(c => c.op === 'submit_call').length, 1);
  assert(!h.timers.some(t => !t.cleared), 'reset releases all live timers');
}
console.log('PASS call control deadline, delayed renewal, overload, stale expiry and reset');
// A stale monitor or lease reply must not disturb a recovered call.
{
  const pending=[];
  const h=makeHarness({deferTimers:true,onRequest:cmd=>cmd.op==='renew_call'
    ?new Promise(resolve=>pending.push(()=>resolve({lease:{...cmd.lease,expires_in_seconds:30}}))):null});
  await h.phone.run(()=>h.phone.begin('dial'));
  await h.phone.refresh();
  h.advance(8000);
  const first=h.phone.renewLeaseIfDue(h.phone.generation);
  h.phone.reset();
  h.phone.start();
  await h.phone.run(()=>h.phone.query());
  await h.phone.run(()=>h.phone.connect());
  h.advance(8000);
  const second=h.phone.renewLeaseIfDue(h.phone.generation);
  assert.equal(pending.length,2);
  pending[0]();await first;
  assert.equal(h.audio.state,'active');
  const duplicate=h.phone.renewLeaseIfDue(h.phone.generation);
  assert.equal(pending.length,2);
  pending[1]();await second;await duplicate;
  assert.equal(h.phone.leaseRemainingMs(),30000);
  h.phone.reset();
}
console.log('PASS late renewal cannot interrupt the next control session');

// Sound lost in a call: connected again under the same control, nothing else.
async function inCall(opts={}) {
  opts={deferTimers:true,...opts};
  const h=makeHarness(opts);
  await h.phone.run(()=>h.phone.begin('dial'));
  await h.phone.refresh();
  assert.equal(h.audio.state,'active');
  const submits=h.sent.filter(c=>c.op==='submit_call').length;
  h.lose=()=>{h.audio.state='closed';h.audio.onlost();};
  h.beat=async(ms=500)=>{h.advance(ms);h.phone.recovery?.timer.fn();for(let i=0;i<60;i++)await Promise.resolve();};
  h.settled=()=>{
    assert.equal(h.phone.recovery,null);
    assert.equal(h.sent.filter(c=>c.op==='submit_call').length,submits,'never dials or answers again');
  };
  return h;
}
{
  const h=await inCall();
  const starts=[];const start=h.audio.start;
  let broken=2;
  h.audio.start=async function(...a){starts.push(a);if(broken-->0)throw new TypeError('offline');return start.apply(this,a);};
  h.lose();await h.beat(0);
  assert.equal(starts.length,1);assert(h.phone.recovery);
  await h.beat(500);assert.equal(starts.length,1,'waits between tries');
  await h.beat(2000);assert.equal(starts.length,2);
  await h.beat(2500);assert.equal(starts.length,3);
  assert.equal(h.audio.state,'active');await h.beat();h.settled();
  assert.equal(starts[2][0].lease.generation,1);
  h.phone.reset();
}
{
  const h=await inCall();
  let tries=0;h.audio.start=async()=>{++tries;throw new TypeError('offline');};
  h.lose();
  for(let i=0;i<40;i++){await h.beat(2500);if(h.phone.lease)await h.phone.renewLeaseIfDue(h.phone.generation);}
  assert(tries>2&&tries<=8,String(tries));h.settled();
  assert.match(h.document.getElementById('phone-state').textContent,/没有自动恢复/);
  h.phone.reset();
}
for(const end of ['hangup','control','closed','logout','refused','button']){
  const h=await inCall();
  let tries=0;h.audio.start=async()=>{++tries;throw new TypeError('offline');};
  if(end==='refused')h.audio.input=async()=>{++tries;throw new DOMException('no','NotAllowedError');};
  h.lose();await h.beat(0);
  assert.equal(tries,1);
  if(end==='hangup')await h.phone.hangup();
  if(end==='control')h.phone.loseControl('x');
  if(end==='closed')void h.phone.closeMedia();
  if(end==='logout')h.phone.reset();
  if(end==='button')await h.phone.run(()=>h.phone.connect());
  const before=tries;
  for(let i=0;i<5;i++)await h.beat(2500);
  assert.equal(tries,before,end);assert.equal(h.phone.recovery,null,end);
  h.phone.reset();
}
{
  const h=await inCall();
  let tries=0;h.audio.start=async()=>{++tries;throw new TypeError('offline');};
  h.lose();await h.beat(0);
  h.phone.lease={...h.phone.lease,call_id:'00000000-0000-4000-8000-000000000009'};
  const before=h.sent.length;await h.beat(2500);
  assert.equal(tries,1);assert.equal(h.sent.length,before,'another call is not asked about');assert.equal(h.phone.recovery,null);
  h.phone.reset();
}
{
  const h=await inCall();
  h.phone.confirmedControl=false;h.lose();assert.equal(h.phone.recovery??null,null);
  h.phone.reset();h.audio.onlost();assert.equal(h.phone.recovery,null);
}
console.log('PASS sound lost in a call comes back under the same control, bounded, without dialing');
