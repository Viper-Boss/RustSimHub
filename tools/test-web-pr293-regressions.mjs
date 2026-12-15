// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { bindBluetooth } from '../crates/edge/src/web/bluetooth.js';
import { bindDataRoaming } from '../crates/edge/src/web/data-roaming.js';
import { networkView, signalLabel } from '../crates/edge/src/web/console.js';

// 1. Signal recency: fresh -> stale -> recovered, 0% preserved, roaming preserved while stale.
{
  const fresh = signalLabel(72, true);
  assert.equal(fresh.label, '良好');
  assert.equal(fresh.bars, 3);
  const zero = signalLabel(0, true);
  assert.equal(zero.label, '较弱');
  assert.equal(zero.bars, 0);
  const missing = signalLabel(null, true);
  assert.equal(missing.label, '未知');
  assert.equal(missing.bars, 0);
  const stale = signalLabel(72, false);
  assert.equal(stale.label, '上次读数');
  assert.equal(stale.bars, 0);
  assert.equal(stale.tone, 'off');
  const staleMissing = signalLabel(null, false);
  assert.equal(staleMissing.label, '待更新');
  const view = networkView({
    cellular: {
      operator: 'CHN-UNICOM',
      registration: 'roaming',
      access_technologies: ['lte'],
      signal_percent: 65,
      signal_recent: false
    }
  });
  assert.equal(view.registration, '漫游');
  assert.equal(view.signal.label, '上次读数');
  assert.equal(view.signal.bars, 0);
  assert.equal(view.signal_recent, false);
}

// 2. Data roaming modal: SIM swap or line lock cancels countdown with 0 set_data_roaming;
//    lost ack reply separates live reading from unconfirmed history and offers safe ack.
{
  const nodes = new Map();
  const $ = id => {
    if (!nodes.has(id)) {
      nodes.set(id, {
        id, hidden: false, disabled: false, textContent: '', open: false,
        attrs: new Map(), listeners: new Map(),
        setAttribute(k, v) { this.attrs.set(k, v); },
        addEventListener(type, fn) { this.listeners.set(type, fn); },
        showModal() { this.open = true; },
        close() { this.open = false; this.listeners.get('close')?.(); }
      });
    }
    return nodes.get(id);
  };
  let line = '1|e1|simA';
  let t = 0;
  let timerFn = null;
  const writes = [];
  let failSet = false;
  let roamingState = { available: true, enabled: false, applied: true, version: 'v1', last_request_id: null };
  const ctrl = bindDataRoaming({
    $,
    auth: async cmd => {
      if (cmd.op === 'data_roaming_status') return roamingState;
      if (cmd.op === 'prepare_data_roaming') return { version: 'v1', confirmation: 'a'.repeat(32), expires_in_seconds: 60 };
      if (cmd.op === 'set_data_roaming') {
        writes.push(cmd);
        if (failSet) throw Error('network lost');
        return { state: 'pending', request_id: '11111111-2222-3333-4444-555555555555' };
      }
      throw Error('unexpected ' + cmd.op);
    },
    signedIn: () => true,
    sessionEpoch: () => 1,
    run: fn => fn(),
    login: async () => {},
    lineKey: () => line,
    delay: async () => {},
    now: () => t,
    startTimer: fn => { timerFn = fn; return 1; },
    stopTimer: () => { timerFn = null; }
  });

  await ctrl.read();
  await $('data-roaming-toggle').onclick();
  assert.equal($('data-roaming-dialog').open, true);
  // Step 1 -> Step 2 (prepare)
  await $('data-roaming-form').listeners.get('submit')({
    submitter: $('data-roaming-submit'),
    preventDefault() {}
  });
  assert.equal($('data-roaming-dialog').open, true);
  // SIM B replaces SIM A during 10s countdown
  line = '2|e2|simB';
  ctrl.syncLine();
  assert.equal($('data-roaming-dialog').open, false);
  t = 11_000;
  timerFn?.();
  await $('data-roaming-form').listeners.get('submit')({
    submitter: $('data-roaming-submit'),
    preventDefault() {}
  });
  assert.equal(writes.length, 0, 'SIM swap during countdown must not send set_data_roaming');

  // Re-read on SIM B, then lose reply to set_data_roaming
  roamingState = { available: true, enabled: false, applied: true, version: 'v1', last_request_id: null };
  await ctrl.read();
  await $('data-roaming-toggle').onclick();
  await $('data-roaming-form').listeners.get('submit')({
    submitter: $('data-roaming-submit'),
    preventDefault() {}
  });
  t = 22_000;
  timerFn?.();
  failSet = true;
  await $('data-roaming-form').listeners.get('submit')({
    submitter: $('data-roaming-submit'),
    preventDefault() {}
  });
  assert.equal(writes.length, 1);
  // Device actually applied it, two subsequent refreshes return enabled=true, applied=true
  roamingState = { available: true, enabled: true, applied: true, version: 'v1', last_request_id: '99999999-2222-3333-4444-555555555555' };
  await ctrl.read();
  await ctrl.read();
  assert.match($('data-roaming-state').textContent, /当前读数：/);
  assert.equal($('data-roaming-ack').hidden, false);
  // User acknowledges current state without resending
  $('data-roaming-ack').onclick();
  assert.equal($('data-roaming-ack').hidden, true);
  assert.doesNotMatch($('data-roaming-state').textContent, /待核对/);
  assert.equal(writes.length, 1, 'acknowledging lost-reply state must never resend');
}

// 3. Bluetooth: return-to-page read() polls pending switch without re-sending set;
//    NAS relative expires_in_seconds ignores clock skew; window_seconds=null clears old code;
//    missing BlueZ dependency vs unpaired vs stopped are distinguished.
{
  const nodes = new Map();
  const $ = id => {
    if (!nodes.has(id)) nodes.set(id, { attrs: new Map(), setAttribute(k, v) { this.attrs.set(k, v); } });
    return nodes.get(id);
  };
  const ops = [];
  let pollCount = 0;
  let scheduledMs = null;
  let statusWindow = 120;
  const panel = bindBluetooth({
    $,
    auth: async cmd => {
      ops.push(cmd.op);
      if (cmd.op === 'bluetooth_mode_status') {
        pollCount++;
        if (pollCount === 1) return { mode: 'nassimhub', effective: null, pending: 'airsim', nas_configured: true };
        return { mode: 'nassimhub', effective: 'nassimhub', healthy: true, can_switch: true, nas_configured: true };
      }
      throw Error('unexpected ' + cmd.op);
    },
    nasAuth: async op => {
      ops.push('nas:' + op);
      if (op === 'airsim_status') return { enabled: true, pairings: [], window_seconds: statusWindow };
      if (op === 'airsim_open_pairing') {
        // Device clock is 10 minutes slow (expires_at in the past relative to wall clock),
        // but expires_in_seconds is 120s.
        return { code: '123456', expires_at: 100, expires_in_seconds: 120 };
      }
      throw Error('unexpected nas ' + op);
    },
    signedIn: () => true,
    sessionEpoch: () => 1,
    login: async () => {},
    confirm: () => true,
    delay: async () => {},
    clock: () => 700_000, // 700s wall clock > expires_at (100s)
    timers: { setTimeout: (_fn, ms) => { scheduledMs = ms; return 1; }, clearTimeout() {} }
  });

  await panel.read();
  assert.equal(ops.filter(op => op === 'bluetooth_mode_set').length, 0);
  assert.equal(ops.filter(op => op === 'bluetooth_mode_status').length, 2);
  assert.equal($('bt-nas-state').textContent, '使用中');

  await $('bt-nas-binding-read').onclick();
  await $('bt-nas-binding-code').onclick();
  assert.equal(scheduledMs, 120_000, 'relative expires_in_seconds must override skewed wall clock');
  assert.match($('bt-nas-binding-status').textContent, /123456/);

  // Window closed on device -> reading binding clears stale code
  statusWindow = null;
  await $('bt-nas-binding-read').onclick();
  assert.doesNotMatch($('bt-nas-binding-status').textContent, /123456/);
}

{
  for (const [serviceState, pattern] of [
    ['missing_dependency', /缺少系统蓝牙依赖/],
    ['unpaired', /尚未配对/],
    ['stopped', /未运行/]
  ]) {
    const nodes = new Map();
    const $ = id => {
      if (!nodes.has(id)) nodes.set(id, { attrs: new Map(), setAttribute(k, v) { this.attrs.set(k, v); } });
      return nodes.get(id);
    };
    const panel = bindBluetooth({
      $,
      auth: async () => ({
        mode: 'airsim', effective: null, healthy: false, can_switch: serviceState !== 'missing_dependency',
        nas_configured: false, bluez_available: serviceState !== 'missing_dependency', service_state: serviceState
      }),
      nasAuth: async () => { throw Error('unused'); },
      signedIn: () => true,
      sessionEpoch: () => 1,
      login: async () => {},
      confirm: () => true,
      delay: async () => {},
      clock: () => 0,
      timers: { setTimeout: () => 1, clearTimeout() {} }
    });
    await panel.read();
    assert.match($('bt-mode-status').textContent, pattern);
  }
}

console.log('PASS PR #293 regressions: signal recency, roaming modal/receipt separation, Bluetooth pending poll, NAS relative countdown, and BlueZ dependency states.');
