import { RecordActions } from './record-actions.js';
import { bindBluetooth } from '/bluetooth.js';
import { bindUsageCounts, UsageParticipationPanel, participationJournal } from '/usage-stats.js';
import { ConfigurationIndicator } from '/indicator.js';
import { ConfigurationState } from '/configuration-state.js';
import { checkedWifiCatalogue, isNetworkTestLink, servingFrequencies } from '/network.js';
import { NetworkPolicy, renderNetworkLinks } from './network-controls.js';
import { WifiProfiles } from './wifi-profiles.js';
import { CallRecorder } from './call-recorder.js';
import { DeviceHealth } from './device-health.js';
import { DailyPhone, checkedCallOperation } from '/phone.js';
import { SmsManager, smsBodyText } from '/sms-management.js';
import { HistoryArchive } from './history.js';
import { CallTest } from '/call-test.js';
import { firmwareVersion, airsimPairingLifetime, callView, checkedAirsimStatus, cpuPercent, displayOwnNumber, hasCpuCounters, networkView, otpOf, PROCESS_NOTES, PROCESS_STATES, smsTime, transientReadError, usedPercent } from '/console.js';
import { EventSync } from '/event-sync.js';
import { bindDataRoaming } from '/data-roaming.js';
import { ApConfigurator, apWifiJournal, apWifiScanJournal } from '/ap-wifi.js';
import { bindUsbShare } from '/usb-share.js';

import { bindSipPhones } from './sip-phones.js';
import { bindDeviceBadge } from './device-badge.js';
import { NasBridgePanel, nasJournal } from '/nas-bridge.js';
import { NknProductPanel, nknJournal } from '/nkn-product.js';
import { ClientsPanel } from '/clients.js';
// SPDX-License-Identifier: AGPL-3.0-only
import { ForwardingPanel, ForwardingHistory, ForwardingQuickTest, forwardingJournals } from '/forwarding.js';
import { UpdatePackage } from '/update-package.js';
import { AutoUpdate } from '/auto-update.js';
import { diagnosticText } from '/diagnostics.js';
import { AudioLink } from '/media.js';

const $ = selector => selector.startsWith('.') || selector.startsWith('[') || selector.startsWith('#') ? document.querySelector(selector) : document.getElementById(selector);
const $$ = selector => [...document.querySelectorAll(selector)];
const text = (value, fallback = '—') => typeof value === 'string' && value.trim() ? value.trim() : fallback;
const finite = value => typeof value === 'number' && Number.isFinite(value) ? value : null;
const applicationVersion = sample => {
  const version = firmwareVersion(sample);
  return version ? '固件 '+version : null;
};

// Only typed numeric readings enter the shareable view. No screen capture,
// DOM cloning or free-form diagnostic strings from devices.
function safeSnapshot(sample) {
  const s = sample || {};
  const number = (v, unit, divisor = 1, max = Number.MAX_SAFE_INTEGER) =>
    Number.isFinite(v) && v >= 0 && v <= max ? Math.floor(v / divisor) + unit : '—';
  const capacity = (total, free) => Number.isSafeInteger(total) && total > 0 &&
    Number.isSafeInteger(free) ? number(free, ' MiB', 1048576, total) : '—';
  const app = capacity(s.app_storage_total_bytes, s.app_storage_free_bytes);
  const rows = [
    ['固件版本', firmwareVersion(s) || '—'],
    ['运行时间', number(s.uptime_seconds, ' 分钟', 60)],
    ['温度', number(s.temperature_c, ' °C', 1, 150)],
    ['可用内存', capacity(s.memory_total_bytes, s.memory_available_bytes)],
    ['应用分区可用', app],
    ['数据分区可用', capacity(s.data_storage_total_bytes, s.data_storage_free_bytes)]
  ];
  const advice = [];
  if (app === '—') advice.push('未获取应用分区容量，请刷新后再检查。');
  else if (s.app_storage_free_bytes <= 32 * 1048576) advice.push('应用空间已到预留线。升级前请检查维护页，保留当前和回退版本。');
  const low = (total,free) => capacity(total,free) !== '—' && free <= total / 10;
  if (low(s.data_storage_total_bytes,s.data_storage_free_bytes)) advice.push('数据分区剩余不超过 10%，请检查存储。');
  if (low(s.memory_total_bytes,s.memory_available_bytes)) advice.push('可用内存不超过 10%，请检查进程。');
  if (rows[2][1] !== '—' && s.temperature_c >= 75) advice.push('温度偏高，请检查散热。');
  return {rows, advice};
}

function renderAppSpace(sample) {
  const {app_storage_total_bytes:total, app_storage_free_bytes:free,
    app_storage_used_bytes:used, app_storage_reserved_bytes:reserved} = sample;
  const valid = Number.isSafeInteger(total) && total > 0 &&
    Number.isSafeInteger(free) && free >= 0 && free <= total;
  // Older devices only supply total and available. The difference includes reserved blocks.
  const split = valid && Number.isSafeInteger(used) && used >= 0 &&
    Number.isSafeInteger(reserved) && reserved >= 0 && used === total - free - reserved;
  const mib = n => (n > 0 && n < 1048576 / 10 ? '<0.1' : (n / 1048576).toFixed(1))+' MiB';
  const margin = 32 * 1048576;
  const low = valid && free <= margin;
  const available = valid ? mib(free) : '';
  const budget = !valid ? '' : free < margin ? '距 32 MiB 预留线还差 '+mib(margin-free)
    : free === margin ? '已达 32 MiB 预留线' : '扣除 32 MiB 升级预留后剩余 '+mib(free-margin);
  for (const prefix of ['appSpace','perfApp']) {
    const box = $(prefix);
    box.hidden = !valid;
    box.setAttribute('data-low',String(low));
    $(prefix+'Free').textContent = available;
    $(prefix+'Usage').style.width = valid ? (100 * ((split ? used : total-free) / total))+'%' : '0%';
    $(prefix+'Reserved').style.width = split ? (100 * (reserved / total))+'%' : '0%';
    $(prefix+'Budget').textContent = budget;
  }
  $('appSpaceTotal').textContent = !valid ? '' : split
    ? '已用 '+mib(used)+' · 系统预留 '+mib(reserved)+' · 共 '+mib(total)
    : '已用和系统预留合计 '+mib(total-free)+' / '+mib(total);
  $('hwAppSpace').textContent = valid ? '可用 '+available+' / '+mib(total) : '—';
}

const bytes = value => { let n = finite(value); if (n === null || n < 0) return '—'; const units = ['B','KB','MB','GB','TB']; let i = 0; while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; } return `${n.toFixed(i ? 2 : 0)} ${units[i]}`; };
function rate(value) {
  if (value === null) return '—';
  const bits = value * 8;
  if (bits > 0 && bits < 1) return '<1 bps';
  if (bits < 1000) return Math.round(bits)+' bps';
  if (bits < 1e6) return (bits/1000).toFixed(1)+' kbps';
  if (bits >= 1e9) return (bits/1e9).toFixed(2)+' Gbps';
  return (bits/1e6).toFixed(2)+' Mbps';
}
const networkRate = value => Number.isFinite(value) && value >= 0 && value <= Number.MAX_SAFE_INTEGER ? value : null;
// Match the network agent's special_apn classification, including qualified names.
const serviceApns = new Set(['ims','sos','emergency','xcap','volte','vowifi','voice','mms','supl','ia','mcx','cbs','fota']);
const serviceApn = apn => text(apn,'').toLowerCase().split(/[.-]/).some(part => serviceApns.has(part));
const disconnectedModemStates = new Set([20,30,120]);
const nmState = value => Number.isInteger(value) ? value : Number(/^[0-9]{2,3}(?= |$)/.exec(String(value))?.[0]);

function ordinaryDataStatus(line,sample,basic) {
  if (line?.status === 'absent' || line?.status === 'locked') return 'off';
  if (line?.status !== 'ready') return 'unknown';
  const data = sample?.available === true && sample.mobile_data?.available === true ? sample.mobile_data : null;
  if (typeof data?.enabled === 'boolean') return data.enabled ? 'on' : 'off';
  if (sample?.available !== true && basic?.schema === 1 &&
      (basic.networking === false || basic.cellular_enabled === false)) return 'off';
  const devices = sample?.available === true ? sample.devices : basic?.schema === 1 ? basic.devices : null;
  if (!Array.isArray(devices)) return 'unknown';
  const modems = devices.filter(device => device?.kind === 'cellular');
  let allDisconnected = modems.length > 0;
  for (const modem of modems) {
    const state = nmState(modem.state), apn = text(modem.apn,'').toLowerCase();
    if (sample?.available === true && serviceApn(apn)) continue;
    if (sample?.available === true && state === 100 && /^[a-z0-9][a-z0-9.-]{0,99}$/.test(apn)) return 'on';
    if (!disconnectedModemStates.has(state) || (sample?.available !== true && modem.managed !== true)) allDisconnected = false;
  }
  return allDisconnected ? 'off' : 'unknown';
}

function validSignalPercent(value) {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 100 ? value : null;
}

// A serving cell is queried on every network-agent poll, independently
// of the modem's generic SignalQuality cache. Use one display scale across
// line and network polls: -140 dBm = 0%, -80 dBm or stronger = 100%.
function servingLtePercent(sample) {
  const monitor = sample?.cellular, cell = monitor?.serving_cell;
  if (sample?.available !== true || !sample.boot_id || !Number.isSafeInteger(sample.sample_unix_seconds) ||
      !Number.isSafeInteger(sample.sample_age_seconds) || sample.sample_age_seconds < 0 ||
      monitor?.available !== true || !isRegistered(monitor.registration) ||
      cell?.available !== true || cell.technology !== 'lte' ||
      !/^[0-9]{5,6}$/.test(monitor.operator_code) || cell.operator_code !== monitor.operator_code ||
      !Number.isFinite(cell.rsrp) || cell.rsrp < -140 || cell.rsrp > -44) return null;
  return Math.min(100, Math.round((cell.rsrp + 140) * 100 / 60));
}

function currentRadio(line,sample,cachedSignal=null) {
  if (line?.status !== 'ready') return {};
  const passive = line.radio;
  const monitor = sample?.available === true && sample.cellular?.available !== false ? sample.cellular : null;
  const operators = [passive?.operator,monitor?.operator,passive?.operator_code,monitor?.operator_code];
  const operator = operators.find(value => typeof value === 'string' && !/^(?:unknown|未注册|未知|[-—]+)?$/i.test(value.trim()));
  const passiveSignal = validSignalPercent(passive?.signal_percent);
  const monitorSignal = validSignalPercent(monitor?.signal_percent);
  let signal_percent = null;
  let signal_recent = null;
  if (passiveSignal !== null) {
    signal_percent = passiveSignal;
    signal_recent = true;
  } else if (monitor?.signal_recent === true && monitorSignal !== null) {
    signal_percent = monitorSignal;
    signal_recent = true;
  } else if (monitor?.signal_recent === false || (passive && monitorSignal !== null && monitor?.signal_recent !== true)) {
    signal_percent = monitorSignal ?? validSignalPercent(cachedSignal);
    signal_recent = false;
  } else if (passive && passive.signal_percent == null && monitor?.signal_percent == null && cachedSignal !== null) {
    signal_percent = cachedSignal;
    signal_recent = false;
  } else if (!passive && monitorSignal !== null) {
    signal_percent = monitorSignal;
    // Unknown freshness (including older agents) is never a live gauge.
    signal_recent = false;
  }
  return {...monitor,...passive,signal_percent,signal_recent,operator:networkView({cellular:{operator}}).operator};
}

const homeStates = new Set(['home','home-sms-only','home-csfb-not-preferred']);
const roamingStates = new Set(['roaming','roaming-sms-only','roaming-csfb-not-preferred']);
const isRegistered = state => homeStates.has(state) || roamingStates.has(state);
const registrationLabels = new Map([
  ['idle','未注册'], ['home','已注册'], ['searching','搜索中'], ['denied','注册被拒绝'],
  ['roaming','漫游'], ['home-sms-only','仅短信'], ['roaming-sms-only','仅短信漫游'],
  ['emergency-only','仅紧急呼叫'], ['home-csfb-not-preferred','已注册'],
  ['roaming-csfb-not-preferred','漫游'], ['attached-rlos','受限服务']
]);

function radioGeneration(value) {
  const technologies = Array.isArray(value) ? value.filter(item => typeof item === 'string').map(item => item.toLowerCase()) : [];
  if (technologies.some(item => item === '5g' || item === '5gnr' || item === 'nr5g' || item === 'nr')) return '5G';
  if (technologies.some(item => item === '4g' || item === 'lte' || item === 'lte-advanced' || item === 'lte-cat-m' || item === 'lte-nb-iot')) return '4G';
  return '';
}

// Keep cumulative kernel bytes exact until after subtraction. at_ms is a
// monotonic time in the current Core, independent of client clock corrections.
function wifiSample(value) {
  const valid = n => Number.isSafeInteger(n) && n >= 0;
  if (!valid(value?.at_ms) || !valid(value.link_generation) || !valid(value.ifindex) || !value.ifindex) return null;
  const counters = [value.rx_bytes, value.tx_bytes];
  if (!counters.every(n => typeof n === 'string' && /^[0-9]{1,20}$/.test(n))) return null;
  const [rx,tx] = counters.map(n => BigInt(n));
  const max = (1n << 64n) - 1n;
  if (rx > max || tx > max) return null;
  return {at:value.at_ms, index:value.ifindex, generation:value.link_generation, rx, tx};
}

class TrafficSamples {
  wifi = [];
  cellular = [];
  previous = null;
  lastCellularAt = null;
  preferred = 'wifi';
  available = false;

  append(sample) {
    const current = wifiSample(sample?.wifi_counters);
    const last = this.previous;
    const elapsed = current && last ? current.at - last.at : 0;
    let wifi = [null,null];
    // The normal polling interval is five seconds. A resume, reconnect,
    // counter reset or immediate second refresh must not create a spike.
    if (elapsed >= 500 && elapsed <= 15000 && current.index === last.index &&
        current.generation === last.generation && current.rx >= last.rx && current.tx >= last.tx) {
      wifi = ['rx','tx'].map(key => networkRate(Number(current[key]-last[key])*1000/elapsed));
    }
    this.previous = current;
    this.available = sample?.available === true;
    const now = Date.now();
    const cellGap = this.lastCellularAt !== null && (now - this.lastCellularAt > 15000 || now < this.lastCellularAt);
    this.lastCellularAt = this.available ? now : null;
    const cellular = this.available && !cellGap ?
      [networkRate(sample.rx_bytes_per_second),networkRate(sample.tx_bytes_per_second)] : [null,null];
    this.wifi = [...this.wifi,wifi].slice(-60);
    this.cellular = [...this.cellular,cellular].slice(-60);
  }

  get dual() {
    return !!this.previous && this.cellular.at(-1).some(n => n !== null);
  }
  get source() {
    return this.dual ? this.preferred : this.previous ? 'wifi' : 'cellular';
  }
}

// Leave a gap wherever the device did not provide a sample.
function plot(samples,{width,top,bottom,min,max}) {
  const segments=[];
  let points=[];
  for (let i=0;i<samples.length;i++) {
    const value=samples[i];
    if (value===null) {
      if (points.length>1) segments.push(points);
      points=[];
      continue;
    }
    const x=i/Math.max(1,samples.length-1)*width;
    const y=bottom-(value-min)/(max-min)*(bottom-top);
    points.push([x.toFixed(1),y.toFixed(1)]);
  }
  if (points.length>1) segments.push(points);
  const line=segment=>segment.map(([x,y],index)=>(index?'L':'M')+x+' '+y).join(' ');
  return {
    line:segments.map(line).join(' '),
    area:segments.map(segment=>line(segment)+' L'+segment.at(-1)[0]+' '+bottom+' L'+segment[0][0]+' '+bottom+'Z').join(' ')
  };
}
function drawSeries(line,area,samples,bounds) {
  const path=plot(samples,bounds);
  $(line).setAttribute('d',path.line);
  if (area) $(area).setAttribute('d',path.area);
  return !!path.line;
}
const uptime = value => { const n = finite(value); if (n === null || n < 0) return '—'; const p = x => String(x).padStart(2, '0'); return `${Math.floor(n / 86400)} 天 ${p(Math.floor(n / 3600) % 24)}:${p(Math.floor(n / 60) % 60)}:${p(Math.floor(n) % 60)}`; };
const escapeHtml = value => String(value).replace(/[&<>'"]/g, c => ({ '&':'&amp;','<':'&lt;','>':'&gt;',"'":'&#39;','"':'&quot;' }[c]));
const icon = name => `<svg class="i" aria-hidden="true"><use href="#i-${name}"/></svg>`;
const LINE = { ready:'SIM 就绪', locked:'SIM 已锁定', observing:'正在确认 SIM', absent:'未检测到 SIM', unavailable:'SIM 不可用' };

export const SMS_MAX_BYTES = 4096;
const smsId = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
const smsStates = ['prepared','submitting','submitted','cancelled','unknown'];
const receiptLabels = {
  prepared:'已准备，等待提交',
  submitting:'正在提交，等待设备回执',
  submitted:'设备已接受提交，最终结果需核对',
  cancelled:'已取消',
  unknown:'结果未确认，请保留原操作编号'
};
const terminalSms = op => op?.type === 'sms' && ['submitted','cancelled','failed'].includes(op.state);
export const smsByteLength = body => new TextEncoder().encode(body).length;
export function smsDraftIssue(recipient,body) {
  if (recipient.length>32 || !/^\+?[0-9]{3,32}$/.test(recipient)) return '请输入有效的接收号码';
  const size=smsByteLength(body);
  if (!size || size>SMS_MAX_BYTES || body.includes('\0')) return '短信须为 1–4096 字节且不含空字符';
  return '';
}
function smsOperation(result,id,line) {
  const value=result?.operation || result;
  if (!smsId.test(value?.id || '') || (id && value.id!==id) || !smsStates.includes(value.state) ||
      !Number.isSafeInteger(value.line) || value.line<=0 || (line!==undefined && value.line!==line))
    throw Error('短信回执不匹配，请查询原操作');
  return value;
}

function networkTechnology(c) {
  const values = Array.isArray(c.access_technologies) ? c.access_technologies : [];
  if (radioGeneration(values) !== '4G') {
    return values
      .map(item => text(item,''))
      .filter(item => item && !/^(unknown|none)$/i.test(item))
      .join(' / ')
      .toUpperCase();
  }
  // Only the serving band identifies duplex mode. Configured bands can contain both.
  const cell = c.serving_cell;
  const band = cell?.available === false ? null : cell?.channel_derived?.band;
  if (Number.isInteger(band)) {
    if (band >= 33 && band <= 53) return '4G TD-LTE';
    if ([1,2,3,4,5,6,7,8,9,10,11,12,13,14,17,18,19,20,21,22,23,24,25,26,27,28,30,31,65,66,68,70,71,72,73,74,85,87,88].includes(band)) return '4G FDD-LTE';
  }
  return '4G LTE';
}

function bindMobileData(view) {
  const toggle = $('topbarDataSwitch'), confirm = $('mobileDataConfirm');
  const help = $('dataUnavailable');
  let sample, dialog, pending, reason = '';
  help.addEventListener('click', () => {
    if (!reason || dialog || pending) return;
    dialog = {info:reason};
    $('mobileDataStep').textContent = '蜂窝数据';
    $('mobileDataTitle').textContent = '为什么无法开启？';
    $('mobileDataLine').textContent = [$('topbarOperator'),$('topbarLineNumber')].map(el=>el.textContent).join(' · ');
    $('mobileDataNote').textContent = reason;
    $('mobileDataCancel').textContent = '知道了';
    confirm.hidden = confirm.disabled = true;
    view.openModal('mobileDataModal');
  });
  function reset() {
    clearInterval(dialog?.timer);
    confirm.hidden = false;
    $('mobileDataCancel').textContent = '取消';
    dialog = null;
    confirm.disabled = true;
  }
  function cancel() {
    if (dialog) view.closeModal('mobileDataModal');
    reset();
  }
  $('mobileDataModal').addEventListener('dismiss',reset);
  window.addEventListener('pagehide',cancel);
  window.addEventListener('hashchange',cancel);
  function paint() {
    toggle.disabled = !sample || !!pending;
    help.hidden = !reason || !!pending;
    toggle.title = pending ? '正在等待设备确认' : !sample ? reason || '当前无法控制蜂窝数据' :
      sample.enabled ? '关闭蜂窝数据' : '开启蜂窝数据';
  }
  function finish(message, applied = false) {
    clearTimeout(pending?.timer);
    pending = null;
    paint();
    if (applied) view.toast(message,'success','mobile-status');
    else if (message) view.toast(message,'info');
  }
  async function submit(enabled, confirmation, version) {
    if (pending || !sample || sample.version !== version || sample.enabled === enabled) return;
    view.toast.dismiss?.('mobile-status');
    const job = pending = {epoch:view.viewEpoch, enabled};
    cancel();
    paint();
    try {
      const result = await view.api.auth({op:'set_mobile_data', enabled, version, confirmation});
      if (pending !== job) return;
      if (result?.state !== 'pending' || !result.request_id) throw Error();
      job.id = result.request_id;
      job.timer = setTimeout(() => {
        if (pending === job) finish('尚未收到设备回执，请刷新核对数据状态');
      },25000);
      void view.refreshStatus();
    } catch {
      if (pending === job) finish('未确认操作结果，请刷新设备状态后重试');
    }
  }
  toggle.addEventListener('click',() => {
    if (!sample || pending || dialog) return;
    if (sample.enabled) return void submit(false,null,sample.version);
    dialog = {version:sample.version};
    $('mobileDataStep').textContent = '蜂窝数据 · 1 / 2';
    $('mobileDataTitle').textContent = '开启蜂窝数据？';
    $('mobileDataLine').textContent = [$('topbarOperator'),$('topbarLineNumber')].map(el=>el.textContent).join(' · ');
    $('mobileDataNote').textContent = '设备将使用这张 SIM 卡上网，可能消耗套餐流量或产生额外费用。';
    confirm.textContent = '继续';
    confirm.disabled = false;
    view.openModal('mobileDataModal');
  });
  confirm.addEventListener('click',async () => {
    const step = dialog;
    if (!step || step.info || confirm.disabled || sample?.version !== step.version || pending) return;
    if (step.token) {
      if (performance.now() >= step.deadline) await submit(true,step.token,step.version);
      return;
    }
    confirm.disabled = true;
    try {
      const result = await view.api.auth({op:'prepare_mobile_data',version:step.version});
      if (step !== dialog) return;
      if (!result?.confirmation) throw Error();
      step.token = result.confirmation;
      step.deadline = performance.now() + 3000;
      $('mobileDataStep').textContent = '蜂窝数据 · 2 / 2';
      $('mobileDataTitle').textContent = '确认使用这张卡的流量？';
      $('mobileDataNote').textContent = '请核对号码和套餐。倒计时结束后，仍需点击确认才会开启。';
      const tick = () => {
        if (step !== dialog) return;
        const left = Math.ceil((step.deadline - performance.now()) / 1000);
        if (left <= -11) { cancel(); view.toast('确认已过期，请重新操作','info'); return; }
        confirm.textContent = left > 0 ? '确认开启（' + left + ' 秒）' : '确认开启';
        confirm.disabled = left > 0;
      };
      tick();
      step.timer = setInterval(tick,100);
    } catch {
      if (step !== dialog) return;
      cancel();
      view.toast('无法准备开启，请核对所有者登录和设备网络状态','info');
    }
  });
  return (data,state,registration) => {
    const roaming = roamingStates.has(registration);
    const noProfile = data?.available === false && data.reason === '需要唯一、停用自动连接且能确认状态的普通蜂窝数据配置';
    const off = view.real && view.line?.status === 'ready' && state === 'off';
    reason = off && roaming ? '当前 SIM 卡正在漫游。此版本仅支持在归属网络开启普通蜂窝数据。' +
      (noProfile ? '设备也没有可用的普通蜂窝数据配置。' : '') + '接收短信不需要打开流量，转发可使用 Wi-Fi。'
      : off && noProfile ? '没有可用的 4G 上网配置。需要一份关闭自动连接、与当前 SIM 卡匹配的上网配置。通话和短信使用独立的服务。' : '';
    help.textContent = reason ? roaming ? '漫游受限' : '上网配置不可用' : '';
    help.title = reason;
    sample = !reason && view.real && view.line?.status === 'ready' && data?.available === true &&
      typeof data.enabled === 'boolean' && /^[a-f0-9]{64}$/.test(data.version) ? data : null;
    toggle.setAttribute('aria-checked', String(state === 'on'));
    if (dialog && (dialog.info ? dialog.info !== reason : sample?.version !== dialog.version || sample.enabled)) cancel();
    if (pending && !view.current(pending.epoch)) finish();
    if (pending?.id && data?.request_id === pending.id && ['applied','rejected','unknown'].includes(data.state)) {
      if (data.state === 'applied' && data.enabled === pending.enabled)
        finish(data.enabled ? '蜂窝数据已开启' : '蜂窝数据已关闭', true);
      else finish('操作未确认，请核对当前数据状态');
    }
    paint();
  };
}

export class DeviceIntegration {
  constructor({ api, toast, openModal, closeModal, onAuthenticated, onSmsChange, clearMessage, renderMessages, renderCalls, renderWifi, getMessages, getCalls, getWifiNetworks }) {
    Object.assign(this, { api, toast, openModal, closeModal, onAuthenticated, onSmsChange, clearMessage, renderMessages, renderCalls, renderWifi, getMessages, getCalls, getWifiNetworks });
    this.real = false;
    this.events = [];
    this.airsimView = 0;
    this.airsimStale = false;
    this.receiptView = 0;
    let savedLimit;
    try { savedLimit = Number(localStorage.getItem('rustsimhub-log-limit')); } catch {}
    this.logLimit = Number.isInteger(savedLimit) && savedLimit >= 1 && savedLimit <= 500 ? savedLimit : 100;
    $('sessionLogLimit').value = String(this.logLimit);
    this.deviceEvents = { sms:[], calls:[] };
    this.deviceEventFailures = {};
    this.eventSync = new EventSync({
      request:async command => {
        const generation = this.eventSync.generation, epoch = this.viewEpoch;
        for (const delay of [0,350,1000]) {
          if (delay) await new Promise(resolve => setTimeout(resolve,delay));
          this.requireCurrent(epoch);
          this.eventSync.current(generation);
          try { return await this.api.auth(command); }
          catch (error) {
            if (delay === 1000 || (error.coreCode !== 'denied' && !transientReadError(error))) throw error;
          }
        }
      },
      reload:{ sms:batch => this.appendDeviceEvents('sms',batch), calls:batch => this.appendDeviceEvents('calls',batch) }
    });
    this.systemPrev = null;
    this.trendSelection = null;
    this.resources = [];
    this.traffic = new TrafficSamples();
    this.network = null;
    this.line = null;
    this.poll = null;
    this.listPoll = null;
    this.wifiTrial = null;
    this.callDetailView = 0;
    this.callDetailId = null;
    this.callDetailLine = null;
    this.callNumberGeneration = 0;
    this.callNumberAuthEpoch = 0;
    this.callNumberHydrateGen = 0;
    this.callNumberDeniedScope = null;
    this.callNumberActiveScope = null;
    this.recordsViewEpoch = 0;
    this.testRunning = false;
    this.testTask = null;
    this.testEpoch = null;
    this.mediaAvailable = false;
    this.viewEpoch = 0;
    this.statusGeneration = 0;
    this.listGeneration = 0;
    this.inboxCursor = null;
    this.inboxVisibility = null;
    this.smsRead = new Set();
    this.olderPages = {sms:[],call:[]};
    this.callsCursor = null;
    this.inboxTotal = null;
    this.callsTotal = null;
    this.listsBusy = false;
    this.listNotice = {sms:'正在读取短信…',call:'正在读取通话记录…'};
    this.pendingOperation = null;
    this.smsReview = null;
    this.messageDetailGeneration = 0;
    this.airsimPairing = null;
    this.airsimPairingTimer = null;
    this.audio = new AudioLink($('callAudio'), (message, state) => {
      $('phone-audio-state').textContent = message;
      $('phone-audio-state').dataset.normal = String(message === '声音已连接');
      $('phone-audio-state').classList.toggle('call-audio-status',state === 'active');
      if (state === 'active' || state === 'closed') this.phone?.render();
      this.recorder?.linkChanged(state,message);
    });
    this.recorder = new CallRecorder({
      document, link:this.audio, device:() => this.real ? this.api.pin : null, confirm:message => window.confirm(message),
      call:() => {
        const number = $('phoneMetaNumber').textContent;
        return {id:this.callConnectedId, number:number === '号码未知' ? '' : number};
      },
      ended:id => this.getCalls().some(row => row.id === id && row.ended)
    });
    this.audio.onstop = () => this.recorder.linkStopping();
    $('phoneRouteKind').onchange = () => this.audio.setRoute($('phoneRouteKind').value);
    this.roaming = bindDataRoaming({
      $, auth:command => this.api.auth(command), signedIn:() => this.real, sessionEpoch:() => this.viewEpoch,
      lineKey:() => this.line?.status === 'ready' ? `${this.line.line ?? ''}|${this.line.line_epoch ?? ''}|${this.line.sim_tag ?? ''}` : this.line ? 'not-ready' : null,
      run:action => action().catch(error => this.toast(error.message,'info')),
      login:async() => {
        this.requireLogin();
        if (this.phoneBusy()) throw Error('请结束当前通话后再验证身份');
        await this.api.loginApproved();
      }
    });
    this.sip = bindSipPhones({ $, auth:command=>this.api.auth(command), signedIn:()=>this.real, busy:()=>this.phoneBusy() });
    this.deviceBadge = bindDeviceBadge({ $, auth:command=>this.api.auth(command), signedIn:()=>this.real });
    this.usbShare = bindUsbShare({ $, auth:command=>this.api.auth(command), signedIn:()=>this.real, sessionEpoch:()=>this.viewEpoch });
    this.firmware = new UpdatePackage({
      document, getToken: () => this.api.token, getDevicePin: () => this.real ? this.api.pin : null, request: command => this.api.auth(command),
      reconnect: () => {
        this.requireLogin();
        if (this.phoneBusy()) throw Error('当前有通话占用设备');
        return this.api.loginApproved();
      }
    });
    this.autoUpdate = new AutoUpdate({
      document, getToken: () => this.real ? this.api.token : null, installer: this.firmware, open: () => this.openModal('firmwareModal')
    });
    this.wifiBook = new WifiProfiles({
      document, request: command => this.api.auth(command, 12500),
      current: () => this.real && this.activePage === 'network',
      blocked: () => this.testRunning || this.phoneBusy() || this.callTest.running || this.wifiBusy ||
        this.wifiScanBusy || this.wifiReceipt() || this.savedWifiJob || this.networkTestJob ||
        this.apWifi.working || this.apWifi.managing || this.firmware.waiting()
    });
    this.api.awaitingUpdate = () => this.firmware.waiting() && Date.now() < this.firmware.watchUntil;
    const forwardingStores = forwardingJournals({
      stored:key => this.api.stored(key), atomicStored:(key, change) => this.api.atomicStored(key, change),
      getEpoch:() => this.viewEpoch, current:epoch => this.requireCurrent(epoch)
    });
    const common = { document, getToken:() => this.api.token, request:command => this.api.auth(command), confirm:message => window.confirm(message) };
    const storage = { stored:key => this.api.stored(key), atomicStored:(key, change) => this.api.atomicStored(key, change) };
    this.participation = new UsageParticipationPanel({
      ...common, ...participationJournal(storage), root:$('usageParticipation'),
      getToken:() => this.real ? this.api.token : null,
      login:async () => {
        this.requireLogin();
        if (this.testRunning || this.phoneBusy()) throw Error('请先结束测试或通话');
        await this.api.loginApproved();
      }
    });
    this.apWifi = new ApConfigurator({
      ...common, discardButton:$('ap-wifi-discard'), ...apWifiJournal(storage), login:() => this.api.loginApproved(),
      blocked:() => !this.real || this.testRunning || this.phoneBusy() || this.wifiBusy || !!this.wifiReceipt() ||
        (!!this.pendingOperation && !['submitted','cancelled','failed'].includes(this.pendingOperation.state)),
      scan:{
        ...apWifiScanJournal(storage,() => this.api.pin), requireHotspot:true,
        button:$('ap-wifi-rescan'), note:$('ap-wifi-scan-note'), facts:$('ap-wifi-scan-facts'),
        snapshot:value => this.showApWifiNetworks(value.networks.map(n => ({...n,selectable:n.security === 'wpa2_personal'})),true)
      }
    });
    $('ap-wifi-networks').onchange = event => {
      if (!event.target.value) return;
      $('ap-wifi-ssid').value = event.target.value;
      $('ap-wifi-passphrase').focus();
    };
    // Read-only: a phone that rejoins the hotspot sees the original result without a click.
    const resumeApWifi = () => { if (!document.hidden) void this.apWifi.reconnectQuery(); };
    window.addEventListener('online', resumeApWifi);
    document.addEventListener('visibilitychange', resumeApWifi);
    window.addEventListener('pagehide', () => this.apWifi.suspend());
    const getDevicePin = () => this.real && this.api.token ? this.api.pin : null;
    this.clientsPanel = new ClientsPanel({
      ...common,
      request:async command => {
        if (!['pending_pairings','clients'].includes(command.op)) return this.api.auth(command);
        const epoch = this.viewEpoch;
        const current = () => this.current(epoch) && this.activePage==='security';
        return this.readSnapshot(command,current);
      },
      onUnavailable:error => {
        $('clientCount').textContent = '—';
        const denied = this.needsOwnerLogin(error);
        $('clientsReauth').hidden = !denied;
        if (denied) return '查看配对和授权列表需要重新验证所有者身份。';
      },
      onClients:clients => {
        $('clientsReauth').hidden = true;
        $('clientCount').textContent = String(clients.filter(client => client.active && client.kind !== 'owner').length);
      }
    });
    this.nasPanel = new NasBridgePanel({ ...common, getDevicePin, ...nasJournal({
      ...storage, getDevicePin, getDb:() => this.api.db, getEpoch:() => this.viewEpoch, current:epoch => this.requireCurrent(epoch)
    }) });
    this.nknPanel = new NknProductPanel({
      ...common, root:$('nknControls'), ...nknJournal(storage), workspace:true,
      request:command => this.api.auth(command, command.op === 'nkn_status' ? 3000 : undefined),
      copy:text => navigator.clipboard.writeText(text)
    });
    const resetAccess = () => { this.nasPanel.reset(); this.nknPanel.reset(); this.participation.reset(); };
    window.addEventListener('pagehide', resetAccess);
    document.addEventListener('visibilitychange', () => { if (document.hidden) resetAccess(); });
    this.forwardPanel = new ForwardingPanel({...common, ...forwardingStores.config});
    this.forwardHistory = new ForwardingHistory({...common, ...forwardingStores.history});
    $('forwarding-history-refresh').onclick = () => this.forwardHistory.action(g => this.forwardHistory.read(g));
    const testRequest = command => {
      this.requireCurrent(this.testEpoch);
      return this.api.auth(command);
    };
    const notify = message => {
      if (this.current(this.testEpoch)) $('testReport').textContent = message;
    };
    this.callTest = new CallTest({
      audio:this.audio, login:() => this.requireCurrent(this.testEpoch), request:testRequest,
      context:lease => ({token:this.api.token,lease}), getPending:() => this.pendingOperation,
      setPending:value => this.saveTestCall(value),
      archivePending:record => this.api.atomicStored('phone-operation-receipts',rows => {
        this.requireCurrent(this.testEpoch);
        return [...(rows || []).filter(row => row.id !== record.id),record].slice(-64);
      }),
      onLease:() => {}, notify
    });
    this.quickTest = new ForwardingQuickTest({
      ...forwardingStores.config, login:() => this.requireCurrent(this.testEpoch), request:testRequest, notify
    });
    window.addEventListener('pagehide', () => { void this.callTest.stop(false); });
    this.phone = new DailyPhone({
      document, audio:this.audio, audioReady:() => this.mediaAvailable,
      keypadInputId:'phone-number', pollWhen:() => (this.activePage === 'phone' && !document.hidden) || this.phone.managing,
      canDial:() => !this.communicationHold(),
      answerContext:id=>this.real&&!document.hidden&&this.activePage!=='phone'&&this.ringing?.id===id&&
        this.ringing.line===this.line?.line ? [this.viewEpoch,this.activePage,this.line.line,id].join('/') : null,
      confirmDestination:(number,line)=>{
        if(line!==this.line?.line)return false;
        if(!/^(\+|00)/.test(number)&&!roamingStates.has(this.registration))return true;
        return window.confirm(number+' · '+this.dialRegion(number)+'。确认拨出？');
      },
      onCallStatus:status => this.renderCallStatus(status),
      onRender:() => {
        this.renderCallMeta();
        if (this.pendingCallReveal && this.lastCallPhaseCode != null) this.revealCallControls(false, false);
      },
      reviewContext:() => this.activePage==='phone'&&!document.hidden ? this.recordsViewEpoch : null,
      confirmManual:message=>confirm(message),
      ensureSession:() => this.api.session.ensure(), context:lease => ({token:this.api.token,lease}),
      request:command => this.api.auth(command), getPending:() => this.pendingOperation,
      setPending:(value,check) => this.savePhoneOperation(value,check),
      getActiveCall:() => this.activeCallOperation,
      setActiveCall:(value,check) => this.saveActiveCallOperation(value,check),
      archiveKnown:record => this.archivePhoneOperation(record,false),
      archivePending:record => this.archivePhoneOperation(record,true),
      blocked:() => this.testRunning || this.smsBusy || this.wifiBusy || this.apWifi.working || this.apWifi.managing,
      setLease:() => {}
    });
    window.addEventListener('pagehide', () => {
      this.phone.reset();
      this.resetAirsim();
      this.smsReview = null;
    });
    window.addEventListener('pageshow', event => {
      if (event.persisted) this.renderPendingOperation();
    });
    window.addEventListener('pageshow', event => { if (event.persisted && this.real) this.phone.start(); });
    this.smsManager = new SmsManager({
      document, request:command => this.api.auth(command),
      canChange:() => !this.records?.job && !this.records?.needsReview('sms'),
      verifyOwner:() => this.verifySmsAction(),
      reviewButton:$('smsReviewChange'), onReviewChange:() => this.renderRecordActions(),
      reloadInbox:async () => (await this.refreshLists(true))?.sms === true,
      confirm:message => confirm(message), clearDetail:() => this.clearMessage(), onTrashRows:() => this.renderRecordActions(), onRead:id => this.markSmsRead(id)
    });
    window.addEventListener('pagehide', () => this.smsManager.reset());
    this.networkPolicy = new NetworkPolicy({
      api:this.api, current:epoch => this.current(epoch), epoch:() => this.viewEpoch,
      refresh:() => this.refreshStatus(), open:() => this.openModal('policyModal'), toast:this.toast
    });
    this.health = new DeviceHealth({
      document, storage:localStorage, toast:this.toast,
      read:(command,current) => this.readSnapshot(command,current), current:() => this.real, active:() => this.activePage,
      copy:(value,message) => this.copyText(value,message), download:(value,name) => this.downloadJson(value,name),
      exportCsv:(csv,name) => this.downloadText(csv,name,'text/csv;charset=utf-8')
    });
    this.configurationState = new ConfigurationState({document,root:$('workspaceConfiguration'),read:null});
    this.configurationIndicator = new ConfigurationIndicator(command => {
      const token = this.api.token, epoch = this.viewEpoch;
      return () => this.sendConfigurationHint(command,token,epoch);
    });
    document.addEventListener('visibilitychange', () => {
      if (this.configurationEnabled) void this.configurationIndicator.set(!document.hidden);
      if (document.hidden) {
        this.configurationState.reset();
        this.resetForwardingHealth();
      }
      else {
        if (this.real && !this.statusPending) void this.refreshStatus();
        if (this.activePage === 'overview') void this.readForwardingHealth(true);
        if (this.real && this.activePage === 'phone') void this.phone.refresh();
      }
    });
    window.addEventListener('pagehide', () => {
      if (this.configurationEnabled) void this.configurationIndicator.set(false);
      this.configurationState.reset();
    });
    window.addEventListener('pageshow', event => {
      if (event.persisted && this.real && this.configurationEnabled) void this.configurationIndicator.set(!document.hidden);
    });
    this.records = new RecordActions({
      request:command => this.api.auth(command),
      verifySms:() => this.verifySmsAction(),
      reauthenticateCalls:() => this.reauthenticateAccount(),
      refresh:kind => this.refreshRecords(kind),
      onChange:() => this.renderRecordActions(),
      currentView:kind => {
        const epoch = this.viewEpoch, view = this.recordsViewEpoch, page = kind === 'call' ? 'phone' : 'messages';
        return () => this.current(epoch) && this.recordsViewEpoch===view && this.activePage === page &&
          (kind === 'call' || $('trashCard').hidden === (kind !== 'trash'));
      }
    });
    this.bind();
    this.bindSimPin();
  }

  bind() {
    const click = (id, fn) => $(id).addEventListener('click', () => Promise.resolve().then(fn).catch(error => this.toast(error.message, 'info')));
    click('openSimSms',()=>this.openSimRecords(false));
    click('homeSimSms',()=>this.openSimRecords(false));
    click('openSimContacts',()=>this.openSimRecords(true));
    click('closeSimRecords',()=>this.closeSimRecords());
    $('simRecords').addEventListener('cancel',()=>this.closeSimRecords());
    click('safeButton', () => {
      const {rows, advice} = safeSnapshot(this.real ? this.systemPrev : null);
      $('safeMetrics').replaceChildren(...rows.flatMap(([label, value]) => {
        const term = document.createElement('dt'), data = document.createElement('dd');
        term.textContent = label;
        data.textContent = value;
        return [term, data];
      }));
      $('safeAdvice').textContent = advice.join(' ');
      $('safeSnapshot').showModal();
    });
    this.updateMobileData = bindMobileData(this);
    this.setupOverview();
    this.setupContacts();
    document.addEventListener('visibilitychange',()=>this.showRinging(null));
    click('overviewForwardCheck', () => this.readForwardingHealth());
    click('endSession', () => this.signOut());
    click('accountLogout', () => this.signOut());
    click('accountReauth', () => this.reauthenticateAccount());
    click('copyDeviceKey', () => this.copyText(this.api.pin,'设备公钥已复制'));
    click('accountCopyBrowser', () => this.copyText(this.browserKey(),'浏览器公钥已复制'));
    click('configurationStart', () => this.setConfiguration(true));
    click('configurationStop', () => this.setConfiguration(false));
    click('prepaidStrip', () => {
      if ($('prepaidStrip').hidden || this.activePage !== 'overview') return;
      const card = $('prepaidCountdownCard');
      card.hidden = !card.hidden;
      $('prepaidStrip').setAttribute('aria-expanded', String(!card.hidden));
      if (!card.hidden) {
        const y = card.getBoundingClientRect().top - $('.topbar').getBoundingClientRect().bottom - 12;
        window.scrollBy({top:y,behavior:'instant'});
      }
    });
    click('prepaidQuickReset', () => this.resetPrepaid());
    click('prepaidSettingsReset', () => this.resetPrepaid());
    click('prepaidSave', () => this.savePrepaid());
    for (const id of ['prepaidRetry', 'prepaidOverviewRetry', 'prepaidOverviewCheck', 'prepaidSettingsCheck']) click(id, () => this.readPrepaid());
    for (const event of ['input','change']) {
      $('prepaidSettingsCard').addEventListener(event, () => this.editPrepaid());
    }
    $('prepaidMode')?.addEventListener('change', () => this.syncPrepaidModeFields());
    $('prepaidPreset')?.addEventListener('change', () => this.applyPrepaidPreset());
    click('connectDevice', () => this.real ? location.hash = 'account' : this.openLogin());
    click('checkUpdate', () => {
      this.requireLogin();
      this.openModal('firmwareModal');
      return this.firmware.query();
    });
    $('retryLoginConnection').addEventListener('click', () => {
      if (!$('retryLoginConnection').hidden && !this.api.identity) void this.init();
    });
    $('deviceLoginForm').addEventListener('submit', event => { event.preventDefault(); void this.loginPassword(); });

    $('ownerSetupForm').addEventListener('submit', event => { event.preventDefault(); void this.setupOwner(); });

    click('moreMessages', () => this.loadMoreMessages());
    click('moreCalls', () => this.loadMoreCalls());
    for (const kind of ['sms','trash','call']) {
      click(kind+'Select', () => this.records.toggle(kind));
      click(kind+'Batch', () => this.runRecordAction(kind,false));
      click(kind+'AllShown', () => this.records.selectVisible(kind,this.visibleRecordIds(kind)));
      click(kind+'Clear', () => this.runRecordAction(kind,true));
      click(kind+'Reconcile', async () => {
        await this.records.reconcile(kind);
        if (!this.records.needsReview(kind)) $(kind+'RecordsState').textContent='已刷新设备记录，请核对列表。';
      });
    }
    click('otpClear', () => {
      if (!this.smsManager.otpFolderApi) throw Error('当前设备未提供全量验证码删除。');
      return this.runRecordAction('otp',true);
    });
    click('moreOtpMessages', () => this.readSmsOtp(true));
    click('callDetailClose', () => this.closeCallDetail());
    click('pendingOperationQuery', () => this.queryPendingOperation());
    click('pendingOperationClear', () => this.clearPendingOperation());
    click('manualWifi', () => this.openWifi());
    click('wifiBegin', () => this.beginWifi());
    click('wifiTrialQuery', () => this.wifiAction('wifi_status'));
    click('wifiConfirm', () => this.wifiAction('wifi_confirm'));
    click('wifiCancelTrial', () => this.wifiAction('wifi_cancel'));
    click('policySave', () => this.networkPolicy.save());
    click('policyQuery', () => this.refreshStatus());
    click('policyDismiss', () => this.networkPolicy.dismiss());
    click('clientsReauth', async () => {
      if (this.clientsPanel.busy || $('clientsReauth').disabled) return;
      $('clientsReauth').disabled = true;
      try {
        await this.reauthenticateAccount();
        if (this.activePage==='security') await this.loadSecurityPage();
      } finally { $('clientsReauth').disabled = false; }
    });
    click('networkOwnerLogin', async () => {
      if (this.phoneBusy() || this.callTest.running || this.wifiBusy) throw Error('请先结束正在处理的操作');
      await this.api.loginApproved();
      await this.refreshStatus();
      if (this.activePage==='network') await this.readSavedWifiCapability();
    });
    click('networkDetailsRefresh', async () => {
      await this.refreshStatus();
      if (this.activePage==='network') await this.readSavedWifiCapability();
    });
    click('trashButton', () => this.openTrash());
    click('trashBack', () => this.closeTrash());
    click('savedWifiStart', () => this.startSavedWifiTest());
    click('savedWifiAcknowledge', () => {
      if (this.savedWifiJob) return;
      sessionStorage.removeItem(this.savedWifiStorageKey());
      this.renderSavedWifiTest();
    });
    click('networkConnectivity', () => this.runNetworkTest('connectivity'));
    click('networkDownload', () => this.runNetworkTest('download'));
    $('networkTestInterface').onchange = () => {
      $('networkTestCellular').checked = false;
      this.updateNetworkTestControls();
    };
    $('networkTestCellular').onchange = () => this.updateNetworkTestControls();
    click('copyClientKey', () => this.copyClientKey());
    click('airsimRead', () => this.readAirsim());
    click('airsimEnable', () => this.configureAirsim(true));
    click('airsimDisable', () => this.configureAirsim(false));
    click('airsimPair', () => this.openAirsimPairing());
    click('airsimClosePairing', () => this.changeAirsim({op:'airsim_close_pairing'}));
    click('airsimSaveRate', () => this.configureAirsim(true));
    click('apWifiOpen', () => { location.hash = 'wifi-setup'; });
    const busy = () => this.phoneBusy() || this.callTest.running || this.apWifi.working || this.wifiBusy;
    this.bluetoothPanel = bindBluetooth({
      $, signedIn:() => this.real && this.activePage === 'bluetooth', sessionEpoch:() => this.viewEpoch,
      auth:command => {
        if (command.op === 'bluetooth_mode_set' && busy()) throw Error('请先结束通话或配网');
        return this.api.auth(command);
      },
      nasAuth:(op,fields) => {
        if (op !== 'airsim_status' && busy()) throw Error('请先结束通话或配网');
        return this.api.request({op:'nas_bluetooth',request:{...fields,op,token:this.api.token}},false);
      },
      login:() => {
        if (busy()) throw Error('请先结束通话或配网');
        return this.api.loginApproved();
      }
    });
    window.addEventListener('pagehide', () => this.bluetoothPanel.reset());
    window.addEventListener('pageshow', event => { if (event.persisted && this.real && this.activePage === 'bluetooth') void this.bluetoothPanel.read(); });
    click('eventsRefresh', () => this.readDeviceEvents());
    $('deviceEventFilter').addEventListener('input', () => this.renderDeviceEvents());
    click('eventsRestart', () => {
      if (this.eventSync.active) return;
      this.eventSync.reset();
      this.deviceEvents = {sms:[], calls:[]};
      this.deviceEventFailures = {};
      this.renderDeviceEvents();
      return this.readDeviceEvents();
    });
    click('sessionLogSave', () => this.saveLogLimit());
    click('sessionLogClear', () => {
      if (this.events.length && confirm('清空当前浏览器会话的操作日志？')) {
        this.events = [];
        this.renderEvents();
      }
    });
    $$('[data-monitor]').forEach(button => button.addEventListener('click', () => {
      for (const tab of $$('[data-monitor]')) {
        const active = tab === button;
        tab.setAttribute('aria-pressed',String(active));
        tab.classList.toggle('active',active);
        $(tab.dataset.monitor).hidden = !active;
      }
    }));
    $$('[data-traffic-source]').forEach(button => button.addEventListener('click', () => {
      if (!this.traffic.dual) return;
      this.traffic.preferred = button.dataset.trafficSource;
      this.renderTraffic();
    }));
    $('processSort').onchange = () => this.renderProcesses(1);
    click('processRefresh', () => this.readProcesses());
    click('processPrevious', () => this.renderProcesses(this.processPage - 1));
    click('processNext', () => this.renderProcesses(this.processPage + 1));
    click('gnssRefresh', () => this.readGnss());
    for (const [id,metric] of [['perfCpu','cpu'],['perfMemory','memory'],['overviewTemperature','temp'],['perfData',null],['perfStorage',null]]) {
      $(id).addEventListener('click',event => {
        if (event.ctrlKey || event.shiftKey || event.metaKey || event.altKey) return;
        if ((this.trendMetric || null) !== metric) this.toggleTrendMetric(metric || this.trendMetric);
      });
    }
    $$('[data-trend-window]').forEach(button => {
      button.onclick = () => this.setTrendWindow(Number(button.dataset.trendWindow));
    });
    $$('[data-trend-metric]').forEach(button => {
      button.onclick = () => this.toggleTrendMetric(button.dataset.trendMetric);
    });
    $('trendCursor').oninput = event => this.selectTrend(this.trendPoints()[event.target.valueAsNumber]);
    click('trendLive', () => {
      this.selectTrend(null);
      $('trendCursor').focus();
    });
    $('processFilter').addEventListener('input', () => this.renderProcesses(1));
    $('processHideSleeping').addEventListener('change', () => this.renderProcesses(1));
    $$('[data-test]').forEach(button => button.addEventListener('click', () => this.runTest(button.dataset.test).catch(error => this.toast(error.message, 'info'))));
    click('testCopy', () => this.copyText($('testReport').textContent, '测试结果已复制'));
    click('testStop', () => { this.stopTestRequested = true; return this.callTest.stop(); });
    click('receiptQuery', () => this.queryReceipt());
    $('diagnosticsReport').addEventListener('toggle', () => {
      if ($('diagnosticsReport').open && this.real) this.renderDiagnostics();
    });
    click('diagnosticsCopy', () => this.copyText(this.renderDiagnostics(),'脱敏诊断已复制'));
    for (const id of ['diagnosticsDownload','diagnosticsButton']) click(id, () => this.downloadDiagnostics());
    this.archive = new HistoryArchive({
      request:command => this.api.auth(command),
      verify:() => this.reauthenticateAccount()
    });
    window.addEventListener('pagehide', () => this.archive.reset());
    window.addEventListener('pageshow', event => { if (event.persisted && this.real && this.activePage === 'history') void this.archive.open(); });
    $$('[data-refresh-page]').forEach(button => button.addEventListener('click', () => this.refreshAll().catch(error => this.toast(error.message, 'info'))));
    this.api.onSessionChange = (active, oldToken) => {
      if (active) {
        if (!oldToken) {
          this.resetCallNumberState({ clearCache: false, bumpAuth: true });
          if (this.real && this.activePage === 'phone') this.hydrateCallNumbers();
        }
        if (this.real && this.activePage === 'account') this.renderAccount();
        return;
      }
      if (!this.real) return;
      this.viewEpoch++;
      this.real = false;
      this.refreshNknTopbar?.suspend?.();
      this.participation?.reset();
      this.recentUsage = null;
      this.copyNotice = null;
      this.toast?.clear?.();
      this.closeModal('finderModal');
      this.deviceBadge.reset();
      this.showRinging(null);
      this.book?.reset();
      this.library?.reset();
      this.composeTools?.reset();
      this.linkCheck?.reset();
      this.smsSearch?.reset();
      this.closeModal('composeModal');
      $('smsRecipient').value=$('smsBody').value=$('messageSearch').value='';
      $('phoneRecordTools').open = $('recordingCard').open = false;
      $('dialRegion').hidden=true;
      $('phone-number').value='';
      this.lastCallMetaArgs=null;
      this.renderCallMeta([],null);
      void this.recorder?.load();
      this.resetCallNumberState({ clearCache: true, bumpAuth: true });
      this.clearSystemReadings();
      this.health.reset();
      this.resetForwardingHealth();
      this.clearPrepaid();
      this.clearSimPin();
      this.resetWifiEntry();
      this.sip.reset();
      this.usbShare.reset();
      this.smsReview = null;
      this.smsRead.clear();
      document.documentElement.dataset.session = 'signed-out';
      this.line = null;
      this.idleCallBadge = null;
      this.lastSignalCache = null;
      this.lastRadioSample = null;
      this.renderVoiceStatus(null);
      this.lastRadioAt = null;
      this.network = null;
      this.closeSimRecords();
      this.renderSimCapacity();
      this.priorLineSample = null;
      this.traffic = new TrafficSamples();
      this.renderDeviceAddress('');
      this.renderDeviceLine();
      this.renderDeviceNetwork();
      $('.app-shell').hidden = $('.mobile-nav').hidden = true;
      $('loginPage').hidden = false;
      this.resetAirsim();
      this.archive.reset();
      this.records.reset();
      this.closeCallDetail();
      this.bluetoothPanel.reset();
      clearInterval(this.configurationTimer);
      this.configurationEnabled = false;
      this.configurationState.reset();
      this.cancelNetworkTest();
      this.networkPolicy.reset();
      this.smsManager.reset();
      this.resetSmsOtp();
      this.eventSync.reset();
      this.roaming.reset();
      void this.callTest.stop(false);
      this.apWifi.suspend();
      this.clientsPanel.reset();
      this.firmware.reset();
      this.autoUpdate.reset();
      this.nasPanel.reset(); this.nknPanel.reset();
      this.resetProcesses();
      this.stopPolling(); this.phone.reset();
      window.location.reload();
    };
  }

  async init() {
    $('retryLoginConnection').hidden = true;
    $('loginStatus').textContent = '正在连接设备…';
    this.updateLoginButtons(true);
    this.forwardPanel.reset();
    this.forwardHistory.reset();
    try {
      await this.api.init();
      this.renderBrowserKeys();
      $('connectionLabel').textContent = '设备可连接 · 点击登录';
      $('loginStatus').textContent = this.api.identityChanged
        ? '请使用用户名和密码重新登录。'
        : '请输入这台设备的用户名和密码。';
      this.renderEnrollment();
      if (await this.api.restoreSession()) await this.afterLogin();
    } catch (error) {
      $('loginStatus').textContent = error.message;
      if (!this.api.identity) {
        $('connectionLabel').textContent = '设备暂不可用';
        $('retryLoginConnection').hidden = !error.retryConnection;
      }
    } finally {
      this.updateLoginButtons(false);
    }
  }

  openLogin() {
    const setup = this.api.identity?.owner_setup_available === true && !this.api.identityChanged;
    const target = setup ? $('#firstOwnerUsb a') : $('loginUsername');
    target.focus();
  }
  renderEnrollment() {
    const setup = this.api.identity.owner_setup_available === true && !this.api.identityChanged;
    $('firstOwnerUsb').hidden = $('firstOwnerDetails').hidden = !setup;
    $('deviceLoginForm').hidden = setup;
    if (setup) $('loginStatus').textContent = '设备尚未初始化所有者。';
  }
  updateLoginButtons(busy) {
    const ready = Boolean(this.api.db && this.api.identity);
    $('passwordLogin').disabled = busy || !ready;
    $('setupOwner').disabled = busy || !ready || this.api.identityChanged;
  }
  browserKey() {
    return Array.from(this.api.publicKey || [],byte => byte.toString(16).padStart(2,'0')).join('');
  }
  renderBrowserKeys() {
    const value = this.browserKey();
    for (const id of ['clientPublicKey','accountBrowserKey']) $(id).textContent = value;
  }
  renderAccount() {
    const minutes = Math.ceil(this.api.session.remaining() / 60000);
    $('accountLifetime').textContent = minutes > 0 ? `约 ${minutes} 分钟` : '会话已到期';
    $('accountOrigin').textContent = location.origin;
    $('accountDeviceKey').textContent = this.api.pin;
    this.renderBrowserKeys();
  }
  async reauthenticateAccount() {
    if (this.phoneBusy() || this.callTest.running || this.apWifi.working || this.wifiBusy) throw Error('请先结束正在进行的操作');
    const button = $('accountReauth'), epoch = this.viewEpoch;
    button.disabled = true;
    try {
      await this.api.loginApproved();
      this.requireCurrent(epoch);
      this.resetCallNumberState({ clearCache: false, bumpAuth: true });
      this.renderAccount();
      $('accountSession').textContent = '已重新验证此浏览器。';
      if (this.activePage === 'phone') this.hydrateCallNumbers();
    } finally { if (this.current(epoch)) button.disabled = false; }
  }
  async sendConfigurationHint(command,token,epoch) {
    if (!token) return;
    const id = crypto.randomUUID();
    try {
      const response = await fetch('/api/v2',{
        method:'POST',headers:{'Content-Type':'application/json','X-RustSimHub-Request':'2'},
        body:JSON.stringify({protocol:2,id,command:{...command,token}}),
        credentials:'omit',cache:'no-store',redirect:'error',keepalive:true,signal:AbortSignal.timeout(4000)
      });
      const value = await response.json();
      if (!response.ok || value?.protocol !== 2 || value.id !== id || value.result?.ok !== true ||
          value.result.expires_in_seconds !== 25) {
        const unavailable = value?.protocol === 2 && value.id === id && value.result?.available === false;
        throw Object.assign(Error('设备未确认配置提示'), { unavailable });
      }
      if (this.current(epoch) && !document.hidden) $('accountIndicator').textContent = command.active ? '当前标签页已开启配置提示。' : '当前标签页已结束配置。';
    } catch (error) {
      if (this.current(epoch)) {
        if (command.active) {
          clearInterval(this.configurationTimer);
          this.configurationEnabled = false;
          $('configurationStart').disabled = false;
          $('configurationStop').disabled = true;
        }
        if (!document.hidden) {
          $('accountIndicator').textContent = error?.unavailable ? '当前设备未启用指示灯服务，配置提示未生效。' : '设备暂未确认配置提示。';
        }
      }
    }
  }
  setConfiguration(enabled) {
    this.requireLogin();
    clearInterval(this.configurationTimer);
    this.configurationEnabled = enabled;
    $('configurationStart').disabled = enabled;
    $('configurationStop').disabled = !enabled;
    $('accountIndicator').textContent = '正在核对设备配置提示…';
    if (enabled) this.configurationTimer = setInterval(() => {
      if (this.real && !document.hidden) void this.configurationIndicator.set(true);
    },10000);
    return this.configurationIndicator.set(enabled && !document.hidden);
  }
  signOut() {
    if (this.configurationEnabled) void this.configurationIndicator.set(false);
    this.api.signOut().catch(error => this.toast(error.message, 'error'));
  }
  syncPrepaidModeFields() {
    const mode = $('prepaidMode')?.value || 'days';
    $('prepaidBillingRow').hidden = mode === 'plan_expiry';
    if ($('prepaidDaysRow')) $('prepaidDaysRow').hidden = mode !== 'days';
    if ($('prepaidMonthsRow')) $('prepaidMonthsRow').hidden = mode !== 'months';
    if ($('prepaidLastDateRow')) $('prepaidLastDateRow').hidden = mode === 'plan_expiry';
    if ($('prepaidPlanExpiryRow')) $('prepaidPlanExpiryRow').hidden = mode !== 'plan_expiry';
  }
  applyPrepaidPreset() {
    const preset = $('prepaidPreset')?.value || 'custom';
    const notes = {
      '180d': '保守参考：每 180 天记录一次有效通信。实际保号规则请以运营商官方说明为准。',
      '6m': '保守参考：按 6 个自然月推算截止日，月末日期自动对齐目标月末。',
      'clubsim_365d': '香港 Club SIM 官方说明：最后一个服务组合结束后 365 天内再订服务组合。请核对套餐并续订，普通通信不会自动推迟套餐截止日。',
      'vodafone_easy_180d': '葡萄牙 Vodafone Easy 官方说明：每 6 个月一次非免费通信或充值。此预设仅供参考，不会套用到其他葡萄牙卡。',
      'custom': '自定义周期或套餐截止日，可独立设置不被普通通信推迟的硬截止日。',
    };
    if ($('prepaidPresetNote')) $('prepaidPresetNote').textContent = notes[preset] || '';
    if (preset === '180d' || preset === 'vodafone_easy_180d') {
      $('prepaidMode').value = 'days';
      $('prepaidDays').value = '180';
      if (preset === 'vodafone_easy_180d') $('prepaidActionHint').value = '完成一次非免费通信或充值（请核对计费状态）';
    } else if (preset === '6m') {
      $('prepaidMode').value = 'months';
      $('prepaidMonths').value = '6';
    } else if (preset === 'clubsim_365d') {
      $('prepaidMode').value = 'plan_expiry';
      $('prepaidActionHint').value = '核对 Club SIM 服务组合并在 365 天期限内续订新组合';
    }
    this.syncPrepaidModeFields();
  }
  closePrepaidStrip() {
    $('prepaidStrip').hidden = $('prepaidCountdownCard').hidden = true;
    $('prepaidStrip').title = '';
    $('prepaidStrip').setAttribute('aria-expanded','false');
    for (const id of ['Alias','Days','Deadline','Reminder']) $('prepaidStrip'+id).textContent = '';
  }
  clearPrepaid() {
    this.prepaidGeneration = (this.prepaidGeneration || 0) + 1;
    this.prepaidData = this.prepaidDraftTag = this.pendingPrepaidResetId = this.prepaidTag = null;
    this.prepaidReading = this.prepaidSaving = this.prepaidResetting = false;
    this.prepaidRefreshAt = 0;
    this.renderPrepaid({enabled:false,status:'disabled',targets:[]});
    this.prepaidData = null;
    this.syncPrepaidButtons();
    $('prepaidSettingsPill').textContent = '待读取';
    $('prepaidSettingsStatus').textContent = '等待读取当前 SIM 卡配置。';
  }
  editPrepaid() {
    if (this.prepaidSaving || this.prepaidResetting) return;
    if (this.prepaidData?.sim_ready && this.prepaidData.sim_tag) {
      this.prepaidDraftTag = this.prepaidData.sim_tag;
      this.showPrepaidDraft();
    }
  }
  showPrepaidDraft() {
    $('prepaidSettingsPill').textContent = '未保存';
    $('prepaidSettingsPill').className = 'pill neutral';
    $('prepaidSettingsStatus').textContent = $('prepaidEnabled').checked
      ? '请先保存设置，启用后即可重新计时。' : '保存后关闭当前 SIM 卡的倒计时。';
    this.syncPrepaidButtons();
  }
  syncPrepaidButtons() {
    const confirmed = Boolean(this.prepaidData?.sim_ready && this.prepaidData?.sim_tag);
    const busy = this.prepaidSaving || this.prepaidResetting || this.prepaidReading;
    $('prepaidSave').disabled = !confirmed || Boolean(busy);
    for (const id of ['prepaidRetry', 'prepaidOverviewRetry', 'prepaidOverviewCheck', 'prepaidSettingsCheck']) $(id).disabled = Boolean(busy);
    $('prepaidRetry').hidden = confirmed && !this.prepaidReadError;
    for (const field of $('prepaidSettingsCard').querySelectorAll('input,select')) {
      field.disabled = Boolean(this.prepaidSaving || this.prepaidResetting || (!confirmed && !this.prepaidDraftTag));
    }
    const canReset = confirmed && this.prepaidData.enabled && !busy && !this.prepaidDraftTag;
    for (const id of ['prepaidQuickReset', 'prepaidSettingsReset']) $(id).disabled = !canReset;
  }
  async readPrepaid() {
    if (!this.real || this.prepaidSaving || this.prepaidResetting) return;
    const epoch = this.viewEpoch, gen = (this.prepaidGeneration = (this.prepaidGeneration || 0) + 1);
    const current = () => this.current(epoch) && gen === this.prepaidGeneration;
    this.prepaidReading = true;
    this.prepaidRefreshAt = Date.now() + 60000;
    $('prepaidSettingsStatus').textContent = '正在读取当前 SIM 卡配置…';
    this.syncPrepaidButtons();
    try {
      const data = await this.readSnapshot({op:'prepaid_status'}, current);
      if (!current()) return;
      if (typeof data?.sim_ready !== 'boolean' || (data.sim_ready && !data.sim_tag)) throw Error('SIM 身份未确认');
      this.renderPrepaid(data);
    } catch {
      if (!current()) return;
      this.prepaidData = null;
      this.prepaidReadError = true;
      this.closePrepaidStrip();
      $('prepaidReadWarning').hidden = false;
      $('prepaidReadReason').textContent = '预付费卡倒计时暂时无法读取';
      this.prepaidRefreshAt = Date.now() + 15000;
      this.renderPrepaidReceipt(null);
      $('prepaidSettingsPill').className = 'pill warning';
      $('prepaidSettingsPill').textContent = '读取失败';
      $('prepaidSettingsStatus').textContent = this.prepaidDraftTag
        ? '读取失败，已保留填写内容。请重新读取，核对当前 SIM 卡后再保存。'
        : '读取失败，请点击“重新读取”确认当前 SIM 卡。';
    } finally {
      if (current()) {
        this.prepaidReading = false;
        this.syncPrepaidButtons();
      }
    }
  }
  renderPrepaidReceipt(data) {
    const notice = data?.sim_ready && data.enabled && data.last_notice;
    const labels = {
      queued: ['等待投递', 'neutral'],
      in_flight: ['正在投递', 'neutral'],
      confirmed: ['通道已确认接收', 'success'],
      failed: ['投递失败，请查看转发记录', 'danger'],
      cancelled: ['投递已取消', 'neutral'],
      unknown: ['结果未知，请先核对收件情况', 'warning'],
      not_queued: ['尚未入队，请检查转发通道', 'warning'],
      unavailable: ['暂无回执，无法核实投递结果', 'warning']
    };
    const state = notice?.state || (notice?.delivered ? 'confirmed' : notice?.queued ? 'unavailable' : 'not_queued');
    const [result, tone] = Object.hasOwn(labels, state) ? labels[state] : labels.unavailable;
    const event = notice?.kind === 'prepaid_activation_reset' ? '重新计时通知'
      : notice?.kind === 'prepaid_activation_daily_reminder' ? '到期提醒' : '提醒通知';
    // Use the SIM reminder clock even if the browser is in another country.
    const offset = data?.timezone_offset_minutes;
    const validOffset = Number.isInteger(offset) && offset >= -720 && offset <= 840;
    let when = '';
    if (Number.isSafeInteger(notice?.at) && notice.at > 0 && notice.at < 8640000000000) {
      const instant = new Date((notice.at + (validOffset ? offset * 60 : 0)) * 1000);
      if (Number.isFinite(instant.getTime())) {
        const pad = n => String(n).padStart(2,'0');
        const zone = validOffset ? 'UTC'+(offset < 0 ? '-' : '+')+pad(Math.floor(Math.abs(offset)/60))+':'+pad(Math.abs(offset)%60) : 'UTC';
        when = pad(instant.getUTCMonth()+1)+'/'+pad(instant.getUTCDate())+' '+pad(instant.getUTCHours())+':'+pad(instant.getUTCMinutes())+' '+zone;
      }
    }
    for (const place of ['Overview', 'Settings']) {
      const prefix = 'prepaid'+place;
      const row = $(prefix+'Receipt');
      row.hidden = !notice;
      row.dataset.tone = tone;
      $(prefix+'Event').textContent = notice ? '最近'+event+(when ? (state === 'not_queued' ? ' · 失败记录 ' : ' · ')+when : '') : '';
      $(prefix+'Result').textContent = notice ? result : '';
    }
  }
  renderPrepaid(data) {
    if (!data || !$('prepaidCountdownCard')) return;
    const previousTag = this.prepaidTag;
    const keepDraft = this.prepaidDraftTag && (!data.sim_ready || this.prepaidDraftTag === data.sim_tag);
    const changed = this.prepaidDraftTag && !keepDraft;
    if (!keepDraft) this.prepaidDraftTag = null;
    if (data.sim_ready) {
      // A lost reply can be followed by a different activity on the same SIM.
      // Retry only the same confirmation with the previous request ID.
      if (this.prepaidTag !== data.sim_tag ||
          (data.pending_activity?.reference && this.pendingPrepaidReference !== data.pending_activity.reference)) {
        this.pendingPrepaidResetId = null;
      }
      this.prepaidTag = data.sim_tag;
    }
    this.prepaidData = data;
    const strict = data.enabled && data.sim_ready && data.confirm_billing === true && data.mode !== 'plan_expiry';
    const pending = strict && data.pending_activity;
    for (const id of ['prepaidBillingOverview','prepaidBillingPending']) {
      $(id).hidden = !pending;
      $(id).textContent = pending ? pending.when+' · '+pending.label+'。请核对是否计费，确认前截止日不变。' : '';
    }
    $('prepaidQuickReset').textContent = $('prepaidSettingsReset').textContent =
      pending ? '核对计费并重计' : strict ? '确认今日有效通信' : '重新计时';
    this.renderPrepaidReceipt(data);
    this.prepaidReadError = false;
    const card = $('prepaidCountdownCard');
    const waiting = data.sim_ready === false && this.line?.status === 'ready';
    $('prepaidReadWarning').hidden = !waiting;
    $('prepaidReadReason').textContent = waiting ? '正在确认倒计时对应的 SIM 卡' : '';
    const strip = $('prepaidStrip');
    if (!data.enabled || !data.sim_ready || !data.sim_tag) this.closePrepaidStrip();
    else {
      if (strip.hidden || previousTag !== data.sim_tag) {
        card.hidden = true;
        strip.setAttribute('aria-expanded','false');
      }
      strip.hidden = false;
      strip.dataset.state = data.status || 'needs_setup';
      $('prepaidStripAlias').textContent = text(data.alias,'当前 SIM 卡');
      $('prepaidStripDays').textContent = data.status === 'expired' ? '已到期'
        : Number.isInteger(data.remaining_days) ? data.remaining_days+' 天' : '待设置';
      $('prepaidStripDeadline').textContent = data.effective_deadline || '待设置';
      $('prepaidStripReminder').textContent = data.next_reminder_date || '—';
      if (data.pending_activity && data.confirm_billing && data.mode !== 'plan_expiry') {
        $('prepaidStripAlias').textContent += ' · 待核对计费';
      }
      strip.title = [$('prepaidStripAlias').textContent,'预计到期 '+$('prepaidStripDeadline').textContent,
        '下次提醒 '+$('prepaidStripReminder').textContent].join(' · ');
    }
    card.dataset.prepaidState = data.status || 'disabled';
    if ($('prepaidAliasLabel')) $('prepaidAliasLabel').textContent = data.alias || (data.sim_tag ? `SIM-${data.sim_tag.slice(0, 6)}` : '当前 SIM 卡');
    const pillMap = {
      ok: ['正常', 'success'],
      warning: [data.remaining_days === 1 ? '明天到期' : '临近到期', 'warning'],
      expired: ['已到期 · 需核实', 'danger'],
      needs_setup: ['请设置起点日期', 'neutral'],
      disabled: ['已关闭', 'neutral'],
    };
    const [pillText, pillCls] = pillMap[data.status] || ['待读取', 'neutral'];
    for (const id of ['prepaidStatusPill', 'prepaidSettingsPill']) {
      const el = $(id);
      if (!el) continue;
      el.textContent = pillText;
      el.className = `pill ${pillCls}`;
    }
    $('prepaidRemainingCaption').textContent = data.mode === 'days' && Number.isInteger(data.days)
      ? '剩余时间 · ' + data.days + ' 天周期' : '剩余时间';
    if ($('prepaidRemainingDays')) {
      if (data.status === 'expired') $('prepaidRemainingDays').textContent = '已到期';
      else if (typeof data.remaining_days === 'number') $('prepaidRemainingDays').textContent = `${data.remaining_days} 天`;
      else $('prepaidRemainingDays').textContent = '待设置';
    }
    if ($('prepaidDeadlineValue')) $('prepaidDeadlineValue').textContent = data.effective_deadline || '未设置';
    if ($('prepaidHardDeadlineRow')) {
      $('prepaidHardDeadlineRow').hidden = !data.hard_deadline;
      if (data.hard_deadline && $('prepaidHardDeadlineValue')) $('prepaidHardDeadlineValue').textContent = data.hard_deadline;
    }
    if ($('prepaidLastResetValue')) {
      const when = data.last_activity_date || '尚未记录';
      $('prepaidLastResetValue').textContent = data.last_reason_label ? `${when} · ${data.last_reason_label}` : when;
    }
    if ($('prepaidNextReminderValue')) $('prepaidNextReminderValue').textContent = data.next_reminder_date || '无';
    if ($('prepaidOverviewNote')) {
      if (data.status === 'needs_setup') $('prepaidOverviewNote').textContent = '尚未录入有效起点或截止日，请先在设置中录入上次有效日期（不以开机或首次开启时间冒充）。';
      else if (data.status === 'expired') $('prepaidOverviewNote').textContent = '预计截止日已到，请核实运营商实际状态（本设备不推断已停机）。';
      else if (data.dropped_pending_notices > 0) $('prepaidOverviewNote').textContent = `存在 ${data.pending_notices_count || 0} 条待重发通知，另有 ${data.dropped_pending_notices} 条历史通知因队列上限被合并丢弃，请检查转发通道。`;
      else if (data.pending_notices_count > 0) $('prepaidOverviewNote').textContent = `有 ${data.pending_notices_count} 条通知待重试投递，本地重计状态已保留。`;
      else $('prepaidOverviewNote').textContent = '';
    }
    if (keepDraft) {
      this.showPrepaidDraft();
      if (!data.sim_ready) $('prepaidSettingsStatus').textContent = 'SIM 卡未就绪，已保留填写内容，请重新读取。';
      return;
    }
    if (!data.sim_ready) $('prepaidSettingsPill').textContent = '等待 SIM 卡';
    $('prepaidBilling').checked = data.confirm_billing === true;
    if ($('prepaidEnabled')) $('prepaidEnabled').checked = Boolean(data.enabled);
    if ($('prepaidAlias')) $('prepaidAlias').value = data.alias || '';
    if ($('prepaidPreset')) $('prepaidPreset').value = data.preset || '180d';
    if ($('prepaidMode')) $('prepaidMode').value = data.mode || 'days';
    $('prepaidDays').value = String(data.days || 180);
    $('prepaidMonths').value = String(data.months || 6);
    if ($('prepaidLastDate')) $('prepaidLastDate').value = data.last_activity_date || '';
    if ($('prepaidPlanExpiry')) $('prepaidPlanExpiry').value = data.plan_expiry_date || '';
    if ($('prepaidHardDeadline')) $('prepaidHardDeadline').value = data.hard_deadline || '';
    $('prepaidTimezone').value = String(data.timezone_offset_minutes ?? 480);
    $('prepaidPresetNote').textContent = '';
    if ($('prepaidActionHint')) $('prepaidActionHint').value = data.action_hint || '';
    const select = $('prepaidTargetId');
    if (select) {
      const targets = Array.isArray(data.targets) ? data.targets : [];
      select.replaceChildren();
      const empty = document.createElement('option');
      empty.value = '';
      empty.textContent = targets.length ? '不推送（仅页面显示）' : '暂无可用转发目标';
      select.append(empty);
      for (const t of targets) {
        const opt = document.createElement('option');
        opt.value = t.id;
        opt.textContent = `${t.kind} · ${t.id.slice(0, 8)}`;
        select.append(opt);
      }
      if (data.target_id && !targets.some(target => target.id === data.target_id)) {
        const old = document.createElement('option');
        old.value = data.target_id;
        old.textContent = '原提醒通道（暂不可用）';
        select.append(old);
      }
      select.value = data.target_id || '';
      if ($('prepaidTargetWarning')) {
        const missing = data.enabled && (data.forwarding_available === false || !data.forwarding_enabled || !targets.some(target => target.id === select.value));
        $('prepaidTargetWarning').hidden = !missing;
        if (missing) {
          $('prepaidTargetWarning').textContent = data.forwarding_available === false
            ? '暂时无法读取转发通道，请稍后刷新。'
            : !targets.length
            ? '当前尚未配置转发目标，请先在「短信转发」中配置钉钉等现有渠道。'
            : !data.forwarding_enabled
              ? '转发服务当前处于关闭状态，提醒推送将无法发出。'
              : '未选择推送渠道：到期提醒与重计推送将不会发送。';
        }
      }
    }
    this.syncPrepaidModeFields();
    this.syncPrepaidButtons();
    if ($('prepaidSettingsStatus')) {
      $('prepaidSettingsStatus').textContent = !data.sim_ready ? 'SIM 卡未就绪，请重新读取。'
        : changed ? 'SIM 卡已更换，已加载新卡配置，请重新填写。'
        : data.enabled ? '已加载当前 SIM 卡的倒计时设置。' : '勾选并保存后即可重新计时。';
    }
  }
  async savePrepaid() {
    this.requireLogin();
    const button = $('prepaidSave');
    if (button.disabled || !this.prepaidData?.sim_ready || !this.prepaidData?.sim_tag) return;
    for (const [id, label, limit] of [['prepaidAlias','卡别名',48],['prepaidActionHint','操作说明',160]]) {
      if (new TextEncoder().encode($(id).value.trim()).length > limit) {
        $('prepaidSettingsStatus').textContent = label+'过长，请缩短到 '+limit+' 字节以内。';
        $(id).focus();
        return;
      }
    }
    const mode = $('prepaidMode').value;
    const days = Number($('prepaidDays').value), months = Number($('prepaidMonths').value);
    const period = mode === 'days' ? [days,3650,'prepaidDays','天数']
      : mode === 'months' ? [months,60,'prepaidMonths','月数'] : null;
    if (period) {
      const [value,max,id,label] = period;
      if (!Number.isInteger(value) || value < 1 || value > max) {
        $('prepaidSettingsStatus').textContent = '有效'+label+'请填写 1 到 '+max+' 之间的整数。';
        $(id).focus();
        return;
      }
    }
    this.prepaidSaving = true;
    this.syncPrepaidButtons();
    $('prepaidSettingsStatus').textContent = '正在保存设置…';
    const epoch = this.viewEpoch, gen = (this.prepaidGeneration = (this.prepaidGeneration || 0) + 1);
    try {
      const config = {
        expected_sim_tag: this.prepaidData?.sim_tag || null,
        enabled: $('prepaidEnabled').checked,
        confirm_billing: mode !== 'plan_expiry' && $('prepaidBilling').checked === true,
        alias: $('prepaidAlias').value.trim(),
        preset: $('prepaidPreset').value,
        mode,
        ...(mode === 'days' ? {days} : mode === 'months' ? {months} : {}),
        last_activity_date: $('prepaidLastDate').value || null,
        plan_expiry_date: $('prepaidPlanExpiry').value || null,
        hard_deadline: $('prepaidHardDeadline').value || null,
        timezone_offset_minutes: Number($('prepaidTimezone').value) || 0,
        target_id: $('prepaidTargetId').value || null,
        action_hint: $('prepaidActionHint').value.trim(),
      };
      const data = await this.api.auth({ op: 'prepaid_configure', config });
      if (!this.current(epoch) || gen !== this.prepaidGeneration) return;
      if (!data?.sim_ready || data.sim_tag !== config.expected_sim_tag || data.enabled !== config.enabled ||
          Boolean(data.confirm_billing) !== config.confirm_billing)
        throw Error('未确认当前 SIM 卡的保存结果，请重新读取。');
      this.prepaidDraftTag = this.pendingPrepaidResetId = null;
      this.renderPrepaid(data);
      $('prepaidSettingsStatus').textContent = data.enabled ? '设置已保存，倒计时已启用。' : '设置已保存，倒计时已关闭。';
    } catch (error) {
      if (this.current(epoch) && gen === this.prepaidGeneration) {
        this.prepaidReadError = true;
        $('prepaidSettingsStatus').textContent = error.coreCode === 'busy'
          ? '设备忙，设置未保存，请稍后再试。' : '保存结果未确认，请重新读取。'+error.message;
      }
    } finally {
      if (this.current(epoch)) {
        this.prepaidSaving = false;
        this.syncPrepaidButtons();
        if (gen !== this.prepaidGeneration && this.line?.status === 'ready') void this.readPrepaid();
      }
    }
  }
  async resetPrepaid() {
    this.requireLogin();
    if (this.prepaidResetting || this.prepaidReading || this.prepaidSaving || this.prepaidDraftTag ||
        !this.prepaidData?.enabled || !this.prepaidData.sim_ready || !this.prepaidData.sim_tag) return;
    const {confirm_billing, mode, pending_activity: pending} = this.prepaidData;
    const strict = confirm_billing === true && mode !== 'plan_expiry';
    if (strict && !window.confirm(pending
        ? pending.when+' · '+pending.label+'。确认已计费并从这次通信当天重新计时？'
        : '确认今天已完成符合套餐条件的通信或充值，并从今天重新计时？')) return;
    this.prepaidResetting = true;
    const epoch = this.viewEpoch, gen = (this.prepaidGeneration = (this.prepaidGeneration || 0) + 1);
    const requestId = this.pendingPrepaidResetId || crypto.randomUUID();
    this.pendingPrepaidResetId = requestId;
    this.pendingPrepaidReference = pending?.reference;
    this.syncPrepaidButtons();
    try {
      const planExpiry = $('prepaidMode')?.value === 'plan_expiry' ? ($('prepaidPlanExpiry')?.value || null) : null;
      const data = await this.api.auth({
        op: 'prepaid_reset',
        ...(strict ? {confirmation: pending?.reference || 'manual'} : {}),
        request_id: requestId,
        plan_expiry_date: planExpiry,
        expected_sim_tag: this.prepaidData.sim_tag,
      });
      if (!this.current(epoch) || gen !== this.prepaidGeneration) return;
      if (!data?.sim_ready || data.sim_tag !== this.prepaidData.sim_tag || !data.enabled)
        throw Error('未确认当前 SIM 卡的重计结果，请重新读取。');
      this.pendingPrepaidResetId = null;
      this.renderPrepaid(data);
      const detail = !data.target_id ? '未设置推送渠道。'
        : data.pending_notices_count > 0 ? '有通知待重试，请检查转发通道。'
        : data.last_notice ? '' : '通知状态待核对。';
      $('prepaidSettingsStatus').textContent = '已重新计时。'+detail;
    } catch (error) {
      if (this.current(epoch) && gen === this.prepaidGeneration) {
        const msg = `重计结果待核对（${error.message}），请刷新或重试（将沿用原请求编号不重复推送）。`;
        if ($('prepaidOverviewNote')) $('prepaidOverviewNote').textContent = msg;
        if ($('prepaidSettingsStatus')) $('prepaidSettingsStatus').textContent = msg;
      }
    } finally {
      if (this.current(epoch)) {
        this.prepaidResetting = false;
        this.syncPrepaidButtons();
        if (gen !== this.prepaidGeneration && this.line?.status === 'ready') void this.readPrepaid();
      }
    }
  }
  async readConfiguration({signal}) {
    const epoch = this.viewEpoch, token = this.api.token, started = performance.now();
    if (document.hidden || this.phoneBusy() || this.callTest.running || this.wifiBusy) throw Error('当前无法查询配置状态');
    const value = await this.api.auth({op:'forwarding_status'},3000);
    this.requireCurrent(epoch);
    const elapsed = performance.now() - started;
    if (signal.aborted || token !== this.api.token || this.activePage !== 'tools' || elapsed < 0 || elapsed >= 3000 ||
        value?.available !== true || value.configuration_api !== true || value.service_management_api !== true ||
        value.service_action !== 'completed' || value.process_state_verified !== true ||
        !Number.isSafeInteger(value.generation) || value.generation < 0 ||
        !(value.enabled === true && value.state === 'running' || value.enabled === false && value.state === 'disabled')) throw Error('设备未提供可核对的进程证据');
    return {source:'forwarding',age_ms:1+Math.ceil(elapsed),data:{configuration_applied:false,process_state_verified:true,enabled:value.enabled,state:value.state}};
  }
  requireLogin() { if (!this.real) { this.openLogin(); throw new Error('请先连接并登录设备'); } }

  async loginPassword() {
    const username = $('loginUsername').value.trim(), password = $('loginPassword').value;
    if ($('passwordLogin').disabled || !username || !password) return;
    this.updateLoginButtons(true); $('loginPassword').value = ''; $('passwordLogin').textContent = '正在验证…';
    try {
      await this.api.loginPassword(username, password);
      await this.afterLogin();
    } catch (error) { $('loginStatus').textContent = error.message; }
    finally { this.updateLoginButtons(false); $('passwordLogin').textContent = '登录设备'; }
  }
  async setupOwner() {
    if ($('setupOwner').disabled) return;
    const code = $('setupCode').value.trim();
    $('setupCode').value = '';
    this.updateLoginButtons(true);
    try { await this.api.setupOwner(code); await this.afterLogin(); }
    catch (error) { $('loginStatus').textContent = error.message; }
    finally { this.updateLoginButtons(false); }
  }
  current(epoch = this.viewEpoch) { return this.real && epoch === this.viewEpoch; }
  requireCurrent(epoch = this.viewEpoch) { if (!this.current(epoch)) throw new Error('设备会话已变化，请刷新后重试'); }

  phoneBusy() { return this.phone?.working || this.phone?.managing; }
  async savePhoneOperation(value, check) {
    const old = this.pendingOperation;
    const next = value && {...value,created_at:old?.id === value.id ? old.created_at : new Date().toISOString()};
    await this.writeOperation(next,check);
    this.pendingOperation = next;
    this.renderPendingOperation();
  }
  async saveActiveCallOperation(value, check = () => {}) {
    const epoch = this.viewEpoch;
    const next = value && {...value,created_at:this.activeCallOperation?.id === value.id ? this.activeCallOperation.created_at : new Date().toISOString()};
    await this.api.atomicStored('operation:active-call', () => {
      this.requireCurrent(epoch);
      check();
      return next;
    });
    this.requireCurrent(epoch);
    this.activeCallOperation = next;
    this.renderPendingOperation();
  }
  async archivePhoneOperation(record, uncertain) {
    const epoch = this.viewEpoch;
    await this.api.atomicStored(uncertain ? 'ended-hangup-receipts' : 'phone-operation-receipts', stored => {
      this.requireCurrent(epoch);
      const rows = stored || [];
      if (!Array.isArray(rows)) throw Error('电话回执存储不可用');
      if (rows.some(row => row.id === record.id)) return rows;
      if (uncertain && rows.length >= 64) throw Error('不确定回执已满，请保留并核对当前操作');
      return [...rows,record].slice(-64);
    });
  }
  async writeOperation(next, check = () => {}) {
    const epoch = this.viewEpoch;
    const previous = this.persistedOperation;
    await this.api.atomicStored('operation:current', saved => {
      this.requireCurrent(epoch);
      check();
      if ((saved?.id ?? null) !== (previous?.id ?? null) || saved?.state !== previous?.state ||
          saved?.submit_started !== previous?.submit_started) throw Error('另一操作已更新回执，请刷新并核对');
      return next;
    });
    this.requireCurrent(epoch);
    this.persistedOperation = next && {...next};
  }
  async saveSmsOperation(next,previous,check=()=>{}) {
    await this.writeOperation(next,()=>{
      if (this.pendingOperation!==previous) throw Error('当前操作已经变更，请查询原操作');
      check();
    });
    this.pendingOperation=next;
    this.renderPendingOperation();
  }
  async archiveSmsOperation(op,epoch) {
    await this.api.atomicStored('sms-operation-receipts',saved=>{
      this.requireCurrent(epoch);
      const records=saved || [];
      if (!Array.isArray(records)) throw Error('短信回执存储不可用');
      if (records.some(item=>item.id===op.id)) return records;
      return [...records,{...op,local_discarded:op.state==='prepared'}].slice(-64);
    });
    this.requireCurrent(epoch);
  }
  canCloseOperation(op) {
    return op && (['submitted','cancelled','failed'].includes(op.state) || (op.state === 'prepared' && op.submit_started === false));
  }
  renderPendingOperation() {
    this.phone?.render();
    const op = this.pendingOperation;
    const phoneOp = op?.type === 'call' ? op : (this.activeCallOperation?.type === 'call' ? this.activeCallOperation : null);
    $('pendingOperationCard').hidden = !op;
    $('pendingPhoneLink').hidden = !phoneOp;
    const receipt = $('phoneReceipt');
    receipt.hidden = !phoneOp;
    // Keep recovery actions in view for a pending or unresolved operation.
    if (receipt.dataset) {
      const mode = !phoneOp ? 'none' : phoneOp.state === 'submitted' && phoneOp.id === this.activeCallOperation?.id && this.phone?.managing ? 'live' : 'review';
      if (receipt.dataset.mode !== mode || receipt.dataset.op !== phoneOp?.id) receipt.open = mode === 'review';
      receipt.dataset.mode = mode;
      receipt.dataset.op = phoneOp?.id || '';
    }
    $('pendingOperationQuery').hidden = $('pendingOperationClear').hidden = op?.type === 'call';
    $('phone-sms-pending').hidden = op?.type !== 'sms';
    $('pendingSmsReview').hidden = !this.reviewableSms();
    this.onSmsChange?.();
    const reference = $('pendingOperationReference'), number = $('pendingOperationId');
    if (!op || op.id !== number.textContent) reference.open = false;
    number.textContent = op?.id || '';
    const phoneTech = $('phoneReceiptTechnical'), phoneTechBody = $('phoneReceiptTechnicalBody');
    if (phoneTech?.dataset && phoneTechBody) {
      if (!phoneOp || phoneOp.id !== phoneTech.dataset.opId) phoneTech.open = false;
      phoneTech.dataset.opId = phoneOp ? (phoneOp.id || '') : '';
      const lineMismatch = phoneOp && Number.isSafeInteger(phoneOp.line) && Number.isSafeInteger(this.line?.line) && phoneOp.line !== this.line.line;
      phoneTechBody.textContent = phoneOp
        ? [`操作编号：${phoneOp.id || '—'}`, `动作：${phoneOp.action || '—'}`, `状态：${phoneOp.state || '—'}`,
           lineMismatch ? '提示：当前 SIM 代次已变化，请仅核对原回执，切勿自动重发。' : ''].filter(Boolean).join('\n')
        : '';
    }
    if (!op) return;
    const call = op.type === 'call';
    const action = !call ? '短信发送' : op.action === 'hangup' && op.rejection ? '拒接' :
      ({dial:'拨号', accept:'接听', reject:'拒接', hangup:'挂断', dtmf:'通话按键'})[op.action] || '通话';
    const prepared = op.state === 'prepared' && op.submit_started === false;
    const state = prepared ? '已准备' : op.state === 'submitted' ? '已提交' :
      op.state === 'cancelled' ? '已取消' : op.state === 'failed' ? '已失败' :
      op.state === 'unknown' ? '状态未知' : '结果待确认';
    const time = new Date(op.created_at);
    $('pendingOperationTitle').textContent = action + '回执';
    $('pendingOperationIcon').setAttribute('href', call ? '#i-phone' : '#i-message');
    $('pendingOperationTime').textContent = Number.isFinite(time.getTime()) ? '创建于 ' + time.toLocaleString('zh-CN') : '';
    $('pendingOperationState').textContent = state;
    $('pendingOperationState').className = 'pill ' + (this.canCloseOperation(op) ?
      (op.state === 'failed' ? 'operation-failed' : 'neutral') : 'operation-uncertain');
    const next = call ? '请到电话页核对原操作，确认后保存回执并关闭。' : '核对后可归档并关闭。';
    let hint = next;
    if (op.state === 'submitted') {
      hint = !call ? '设备已接受短信发送请求，送达情况请另行核实。' + next :
        op.action === 'dial' ? '拨号请求已提交，不代表电话已接通。' + next : next;
    } else if (prepared) {
      hint = call ? '尚未提交。请到电话页核对，或取消这次准备。' :
        this.reviewableSms() ? '尚未发送。请核对收件人和内容，或放弃这次操作。' :
          '尚未发送。可查询原操作，或放弃这次操作并保留草稿。';
    } else if (!this.canCloseOperation(op)) {
      hint = call ? '请到电话页查询原通话操作，核对结果前不要重复操作。' :
        '请保留回执并查询原操作，核对结果前不要重复发送。';
    }
    $('pendingOperationDetail').textContent = hint;
    $('pendingOperationQuery').disabled = !!this.smsBusy;
    $('pendingOperationClear').disabled = !!this.smsBusy || !this.canCloseOperation(op);
    $('pendingOperationClear').textContent=prepared?'放弃未发送操作':'归档并关闭';
    $('receiptType').value = op.type === 'sms' ? 'sms_operation' : 'call_operation';
    $('receiptId').value = op.id;
  }
  async restorePendingOperation() {
    const epoch = this.viewEpoch;
    const [operation, activeCall] = await Promise.all([
      Promise.resolve(this.api.loadOperation('current')),
      Promise.resolve(this.api.loadOperation('active-call')).catch(() => null),
    ]);
    if (!this.current(epoch)) return;
    this.pendingOperation = operation;
    this.activeCallOperation = activeCall?.type === 'call' ? activeCall : null;
    this.persistedOperation = this.pendingOperation && {...this.pendingOperation};
    this.renderPendingOperation();
    if (operation && !this.canCloseOperation(operation)) {
      this.toast(operation.type === 'call' ? '上次通话操作的结果尚未确认，请到电话页核对，避免重复操作' :
        '上次短信发送的结果尚未确认，请在工具与诊断查询原操作，避免重复发送', 'info');
    }
  }
  async queryPendingOperation() {
    await this.withSmsTask(async () => {
      const op=this.pendingOperation, epoch=this.viewEpoch;
      if (op?.type!=='sms') throw Error('没有待查询的短信操作');
      const result=await this.api.auth({op:'sms_operation',operation_id:op.id});
      this.requireCurrent(epoch);
      const receipt=smsOperation(result,op.id,op.line);
      if (receipt.state!=='prepared') this.smsReview=null;
      await this.saveSmsOperation({...op,line:receipt.line,state:receipt.state},op);
      if (this.activePage === 'tools') this.renderReceipt(receipt);
      this.toast('已查询原操作，未重新提交');
    });
  }
  async clearPendingOperation() {
    await this.withSmsTask(async () => {
      const op=this.pendingOperation,epoch=this.viewEpoch;
      if (op?.type!=='sms' || !this.canCloseOperation(op)) throw Error('请先核对当前短信操作，再关闭回执');
      if (op.state==='prepared' && !confirm('放弃未发送的短信？编辑器内容会保留。')) return;
      await this.archiveSmsOperation(op,epoch);
      this.smsReview=null;
      await this.saveSmsOperation(null,op);
      this.toast(op.state==='prepared'?'已关闭未发送操作，草稿已保留':'短信回执已归档');
    });
  }

  async afterLogin() {
    const epoch = ++this.viewEpoch;
    this.copyNotice = null;
    this.toast?.clear?.();
    this.real = true;
    this.deviceBadge.reset();
    void this.recorder?.load();
    this.clearPrepaid();
    this.resetWifiEntry();
    this.nknPanel.reset();
    this.firmware.reset();
    this.autoUpdate.reset();
    $('connectionLabel').textContent = '已连接设备';
    $('connectDevice').classList.add('connected');
    $('ownerAction').textContent = '查看会话';
    $('accountSession').textContent = '此浏览器已通过设备签名验证。';
    this.renderAccount();
    $('workspaceDeviceState').textContent = '已连接';
    $('loginStatus').textContent = '设备会话已建立。';
    document.documentElement.dataset.session = 'signed-in';
    $('.security-metrics .card:first-child strong').textContent = '设备身份已验证';
    $('.fingerprint strong').textContent = this.api.pin.toUpperCase();
    $('loginPage').hidden = true;
    $('.app-shell').hidden = $('.mobile-nav').hidden = false;
    if (!this.refreshNknTopbar) {
      const readUsage = signal => this.requestUsageCounts(signal);
      this.refreshNknTopbar = bindUsageCounts([$('nknTopbarCounts'), $('nknToolsCounts')], readUsage);
    } else {
      void this.refreshNknTopbar.resume?.();
    }
    $('.workspace-card').setAttribute('href', '#settings');
    this.onAuthenticated();
    if (!document.querySelector('#page-settings.active')) void this.deviceBadge.read();
    this.linkCheck?.reset();
    this.library?.reset();
    void this.book?.load();

    this.systemPrev = this.trendSelection = this.trendUptime = null;
    this.resources = [];
    this.statusIssue = '';
    this.resetSmsOtp();
    this.resetCallNumberState({ clearCache: true, bumpAuth: true });
    this.callNumberRealm = null;
    this.inboxVisibility = this.inboxCursor = this.callsCursor = null; this.inboxTotal = this.callsTotal = null;
    this.loadingMessages = this.loadingCalls = false;
    $('moreMessages').disabled = false; $('moreMessages').textContent = '加载更多短信';
    this.syncCallPaging();
    this.getMessages().splice(0); this.getCalls().splice(0);
    this.renderMessages(); this.renderCalls();
    this.getWifiNetworks().splice(0);
    this.renderWifi();
    $('.wifi-card .pill').textContent = '未扫描';
    this.prepareRealModeView();
    this.forwardPanel.reset();
    this.forwardHistory.reset();
    this.clientsPanel.reset();
    $('clientCount').textContent = '—';
    this.emit('设备会话已建立', 'g');
    try {
      await this.restorePendingOperation();
      if (!this.current(epoch)) return;
      await this.networkPolicy.restore();
      if (!this.current(epoch)) return;
      await this.refreshAll();
    } catch (error) {
      if (this.current(epoch)) throw error;
      return;
    }
    if (!this.current(epoch)) return;
    this.phone.start();
    this.startPolling();
    this.onPage(document.querySelector('.page.active').id.slice(5));

  }

  setupOverview() {
    const groups = [
      ['.hero-grid','设备与信号'],['.overview-links','连接与转发'],['#homePulse','今日通信与趋势'],
      ['.metrics-grid','通信与温度'],['.dashboard-lower','性能与摘要'],['.dashboard-bottom','连接路径与快捷操作']
    ];
    const root = $('page-overview'), footer=root.querySelector('.page-footer');
    const blocks=groups.map(([selector])=>root.querySelector(selector));
    const key='rsh:home:v1';
    const defaults=()=>groups.map((_,id)=>({id,show:true}));
    let entries=defaults();
    try {
      const saved=JSON.parse(localStorage.getItem(key));
      if (Array.isArray(saved) && saved.length===groups.length &&
          saved.every(row=>Number.isInteger(row?.id)&&groups[row.id]&&typeof row.show==='boolean') &&
          new Set(saved.map(row=>row.id)).size===groups.length) entries=saved;
    } catch {}
    const draw=(save,focus)=>{
      const choices=$('homeChoices');
      choices.replaceChildren();
      for (const [index,item] of entries.entries()) {
        const block=blocks[item.id];
        root.insertBefore(block,footer);
        block.hidden=!item.show;
        const row=document.createElement('div'),label=document.createElement('label');
        const input=document.createElement('input');
        input.type='checkbox';input.checked=item.show;
        input.onchange=()=>{item.show=input.checked;block.hidden=!input.checked;persist();};
        label.append(input,groups[item.id][1]);row.append(label);
        for(const [delta,caption] of [[-1,'上移'],[1,'下移']]){
          const other=index+delta,button=document.createElement('button');
          button.type='button';button.className='button secondary';button.textContent=caption;
          button.setAttribute('aria-label',caption+groups[item.id][1]);
          button.disabled=!entries[other];
          button.onclick=()=>{
            [entries[index],entries[other]]=[entries[other],item];
            draw(true,item.id);
          };
          row.append(button);
        }
        choices.append(row);
        if(focus===item.id)input.focus();
      }
      if(save)persist();
    };
    const persist=()=>{try{localStorage.setItem(key,JSON.stringify(entries));}catch{this.toast('浏览器未保存布局，本页仍可使用','info');}};
    $('organizeHome').onclick=()=>{
      const panel=$('homeLayout');
      panel.hidden=!panel.hidden;
      $('organizeHome').setAttribute('aria-expanded',String(!panel.hidden));
    };
    $('homeDefault').onclick=()=>{entries=defaults();draw(true);};
    draw(false);
  }
  showActivity(data) {
    const day=Number.isSafeInteger(data?.day)&&data.day>0&&data.day<1000000?data.day:null;
    $('dayZone').textContent=day?new Date(day*86400000).toISOString().slice(5,10)+' · UTC+8':'UTC+8';
    for(const [name,key] of [['Received','received'],['Submitted','submitted'],['Incoming','incoming'],['Missed','missed']]){
      const n=data?.[key];
      $('today'+name).textContent=day&&Number.isSafeInteger(n)&&n>=0?String(n):'—';
    }
    if(this.activityDay!==day) $('todayRate').textContent='等待读取';
    this.activityDay=day;
  }
  showDelivery(data) {
    const {confirmed,failed,unknown,day}=data||{};
    const ok=[confirmed,failed,unknown].every(v=>Number.isSafeInteger(v)&&v>=0);
    const sum=confirmed+failed;
    $('todayRate').textContent=!ok||!this.activityDay||day!==this.activityDay?'—':
      (sum?Math.round(100*confirmed/sum)+'% · 成功 '+confirmed+' / 失败 '+failed:'暂无已确认结果')+
      (unknown?' · 结果不明 '+unknown:'');
  }
  showSignalHistory(sample) {
    const count=sample?.observed_boots;
    const boot=$('bootSummary');
    const valid=sample?.available===true && Number.isSafeInteger(count) && count>0;
    boot.hidden=!valid;
    const reason=new Map([['panic','内核异常'],['watchdog','看门狗'],['reboot','系统重启'],['power','电源启动']]);
    boot.textContent=valid?'已记录 '+count+' 次启动 · 本次原因 '+(reason.get(sample.boot_reason)||'引导未提供'):'';
    const points=sample?.cellular?.signal_history;
    const t=sample?.sample_unix_seconds;
    const slot=Math.floor(t/300);
    const path=[],values=[];
    if(this.line?.status==='ready' && sample?.available===true && Number.isSafeInteger(t) &&
        Array.isArray(points) && points.length<=288){
      let last=slot-288;
      for(const pair of points){
        if(!Array.isArray(pair))continue;
        const [time,pct]=pair;
        if(!Number.isSafeInteger(time)||time<=last||time>slot||!Number.isInteger(pct)||pct<0||pct>100) continue;
        last=time;
        path.push('M'+(575-2*(slot-time))+' 100V'+(99-pct*.98));
        values.push(pct);
      }
    }
    $('dayBars').setAttribute('d',path.join(' '));
    $('dayRange').textContent=values.length?Math.min(...values)+'–'+Math.max(...values)+'% · '+values.length+' 个读数':'暂无有效读数';
  }
  voiceDetails(reply) {
    const result=[];
    const valid=v=>Number.isSafeInteger(v)&&v>0&&v<8640000000000;
    const time=at=>new Date(at*1000).toLocaleString('zh-CN',{hour12:false});
    const {connected_at:start,ended_at:end}=reply;
    if(valid(start))result.push('接通 '+time(start));
    if(valid(end))result.push('结束 '+time(end));
    if(valid(start)&&valid(end)&&end>=start){
      const seconds=end-start;
      result.push('通话时长 '+Math.floor(seconds/60)+' 分 '+seconds%60+' 秒');
    } else if(reply.modem_state===7)result.push('无完整接通时长记录');
    if(reply.modem_state===7) result.push('结束原因 '+(new Map([[4,'正常结束'],[5,'对方忙或拒接'],[6,'号码或网络错误'],[7,'通话音频建立失败'],[8,'已转接'],[9,'已改接']]).get(reply.reason)||'设备未提供'));
    return result;
  }
  showRinging(call) {
    const popup=$('callFloat');
    this.ringing=call;
    popup.hidden=!call||!this.real||this.activePage==='phone'||document.hidden;
    $('floatCaller').textContent=popup.hidden?'':this.phone?.number?.id===call.id&&this.phone.number.line===call.line?this.phone.number.value:'打开电话查看';
    for(const [id,action] of [['floatAnswer','accept'],['floatDecline','reject']]){
      const button=$(id);
      button.disabled=popup.hidden||!!(this.phone?.working||this.phone?.managing||this.phone?.lease||this.phone?.controlHold);
      button.onclick=()=>{
        if(button.disabled||!call||call.id!==this.ringing?.id||call.line!==this.line?.line||document.hidden)return;
        void this.phone.run(()=>this.phone.begin(action,call.id))?.finally?.(()=>this.showRinging(this.ringing));
      };
    }
  }
  async measureAudio() {
    const pc=this.audio?.pc, node=$('audioQuality');
    if(!pc?.getStats||this.audio?.state!=='active'||!this.callConnectedId){
      node.hidden=true;node.textContent='';this.qualityRead=null;return;
    }
    if(this.qualityRead===pc)return;
    this.qualityRead=pc;
    const generation=this.audio.generation, id=this.callConnectedId;
    try {
      const stats=await pc.getStats();
      if(pc!==this.audio.pc||generation!==this.audio.generation||this.callConnectedId!==id||!this.real)return;
      let rtt,lost,received,samples,concealed;
      stats.forEach(r=>{
        if(r.type==='candidate-pair'&&r.state==='succeeded'&&r.nominated)rtt=r.currentRoundTripTime;
        if(r.type==='inbound-rtp'&&(r.kind||r.mediaType)==='audio'){
          lost=r.packetsLost;received=r.packetsReceived;samples=r.totalSamplesReceived;
          concealed=r.concealedSamples-(r.silentConcealedSamples||0);
        }
      });
      const ms=Number.isFinite(rtt)&&rtt>=0?Math.round(rtt*1000)+' ms':'—';
      const share=(part,whole)=>[part,whole].every(n=>Number.isSafeInteger(n)&&n>=0)&&whole?(part*100/whole).toFixed(1)+'%':'—';
      // Totals hide a bad minute in a long call, so the last few seconds count too.
      const last=this.qualityLast?.pc===pc?this.qualityLast:null;
      this.qualityLast={pc,lost,received,samples,concealed};
      const recent=last?' · 近期丢包 '+share(lost-last.lost,lost-last.lost+received-last.received)+' · 近期补音 '+share(concealed-last.concealed,samples-last.samples):'';
      const delay=this.phone?.soundDelay?.()||'';
      node.textContent='浏览器 ↔ 设备 · '+(this.audio.path==='relay'?'经声音中继 · ':'')+'往返 '+ms+' · 累计下行丢包 '+share(lost,lost+received)+recent+(delay?' · '+delay:'');node.hidden=false;
    } catch { if(pc===this.audio.pc)node.hidden=true; }
    finally {if(this.qualityRead===pc)this.qualityRead=null;}
  }
  dialRegion(number) {
    const dest=number.replace(/^00/,'+');
    const regions=[['+852','中国香港'],['+351','葡萄牙'],['+86','中国内地']];
    const code=value=>regions.find(([prefix])=>value.startsWith(prefix))?.join(' ')||'';
    const own=displayOwnNumber(this.line||{})||'';
    const source=code(own);
    if(!number)return '';
    if(dest.startsWith('+'))return '目的地 '+(code(dest)||'请核对国际区号')+' · 请核对资费';
    return (source?'本卡 '+source+' · ':'')+(roamingStates.has(this.registration)?'漫游中，建议使用 +国家或地区区号':'跨境拨号请带 + 和区号');
  }
  setupContacts() {
    const update=()=>{
      const hint=$('dialRegion');
      hint.textContent=this.dialRegion($('phone-number').value);
      hint.hidden=!hint.textContent||$('phone-number').readOnly;
    };
    $('phone-number').addEventListener('input',update);
    for(const id of ['c-ph-keys','c-ph-back','dialClear'])$(id).addEventListener('click',()=>queueMicrotask(update));
  }
  clearSystemReadings() {
    // The shell survives logout. Drop the previous session's samples before
    // rendering placeholders, without adding a fake sample to the next graph.
    this.systemPrev = this.trendSelection = this.trendUptime = null;
    this.resources = [];
    this.renderSystem(null);
    this.resources = [];
    $('settingsSample').textContent = $('perfTime').textContent = '等待设备采样';
    $('hwTempState').textContent = $('hwTrendState').textContent = '等待采样';
    $('trendTime').textContent = $('trendEnd').textContent = '';
    $('trendCursor').setAttribute('aria-valuetext','等待采样');
    $('settingsDeviceReading').textContent = '待读取';
    $('overviewTemperature').querySelector('.pill').textContent = '待读取';
    for (const name of ['Cpu','Memory','Storage','Data']) {
      $('hw'+name+'State').textContent = '等待采样';
      for (const prefix of ['perf','settings']) $(prefix+name).querySelector('small').textContent = '等待采样';
    }
  }
  prepareRealModeView() {
    this.clearSystemReadings();
    this.resetForwardingHealth();
    this.renderDeviceAddress(location.hostname);
    this.renderDeviceLine();
    this.renderDeviceNetwork();
    $('syncTime').textContent = '等待设备数据';
    const protocol = location.protocol === 'https:' ? 'HTTPS' : 'HTTP';
    $('flowProtocol').textContent = protocol;
    $('heroTransport').textContent = $('networkAccessMode').textContent = $('sessionTransport').textContent = protocol+' 会话';
    $('heroModel').textContent = 'RustSimHub 设备';
    $('heroSystem').textContent = '正在读取系统信息';
    $('.chart-total strong').textContent = '正在读取';
    $('.network-primary p').textContent = '正在读取当前网络…';
    $('.network-primary .pill').textContent = '读取中';
  }

  startPolling() {
    this.stopPolling();
    const gen = (this.pollGeneration = (this.pollGeneration || 0) + 1);
    const epoch = this.viewEpoch;
    // The phone controller observes the active call itself. Avoid competing
    // with its lease renewal and hangup while the modem is ringing.
    const defer = () => document.hidden || this.callTest?.running || this.phoneBusy();
    const active = () => this.real && this.pollGeneration === gen && this.viewEpoch === epoch;
    this.statusBackoffMs = 5000;
    // Edge shares 114 ordinary requests per minute across all open consoles.
    // Calls keep their own cadence. Polling begins after the login snapshot.
    let ticks = this.statusGeneration ? 0 : Infinity;
    const pollIncoming = async () => {
      const revision = this.callRevision, generation = this.statusGeneration;
      const current = () => active() && !defer() && this.activePage !== 'phone' &&
        generation === this.statusGeneration && revision === this.callRevision;
      const snapshot = await this.readSnapshot({op:'call_status'},current).catch(() => null);
      if (current()) this.renderCallStatus(snapshot || {available:false});
    };
    const scheduleStatus = () => {
      if (!active()) return;
      this.poll = setTimeout(async () => {
        this.poll = null;
        if (!active()) return;
        if (!defer() && !this.statusPending) {
          // DailyPhone already observes the line and call every four seconds.
          const phone = this.activePage === 'phone';
          const interval = phone ? 6 : ['hardware','network'].includes(this.activePage) ? 2 : 3;
          try {
            if (++ticks >= interval || this.statusBackoffMs !== 5000) {
              ticks = 0;
              await this.refreshStatus();
            } else if (!phone) {
              await pollIncoming();
            }
          } catch { ticks = Infinity; }
        } else {
          ticks = Infinity;
        }
        if (active() && !defer() && this.activePage === 'overview') void this.readForwardingHealth(true);
        if (active()) scheduleStatus();
      }, this.statusBackoffMs);
    };
    scheduleStatus();
    let skipPhoneLists = !!this.listGeneration;
    this.listPoll = setInterval(() => {
      if (!active() || defer() || this.listsBusy || this.loadingMessages || this.loadingCalls) {
        skipPhoneLists = false;
        return;
      }
      // An idle dial pad only needs alternate history reads. Catch up at the
      // first opportunity after an active call; manual refresh is unaffected.
      if (this.activePage === 'phone' && skipPhoneLists) {
        skipPhoneLists = false;
        return;
      }
      skipPhoneLists = this.activePage === 'phone';
      void this.refreshLists();
      if (this.activePage === 'sim') void this.roaming.poll();
      if (this.activePage === 'overview' && !this.prepaidReading &&
          (this.prepaidReadError || this.prepaidData?.enabled || this.prepaidData?.sim_ready === false) &&
          Date.now() >= this.prepaidRefreshAt) void this.readPrepaid();
    }, 12000);
  }
  stopPolling() { this.pollGeneration = (this.pollGeneration || 0) + 1; clearTimeout(this.poll); clearInterval(this.listPoll); this.poll = this.listPoll = null; this.statusInFlight = this.listsInFlight = null; }

  onPage(page) {
    if (this.activePage !== page) {
      this.smsSearch?.reset();
      if (this.book) this.closeModal('contactsModal');
      this.copyNotice = null;
      this.toast?.dismiss?.('clipboard');
      this.toast?.dismiss?.('mobile-status');
    }
    if (this.activePage !== page && ['phone','messages'].includes(this.activePage)) {
      this.recordsViewEpoch++;
      this.records.reset();
      this.closeCallDetail();
    }
    if (this.activePage === 'overview' && page !== 'overview') {
      $('prepaidCountdownCard').hidden = true;
      $('prepaidStrip').setAttribute('aria-expanded','false');
    }
    if (this.activePage === 'messages' && page !== 'messages') {
      this.messageDetailGeneration++;
      if (!this.smsManager.active) {
        this.smsManager.select(null);
        this.clearMessage();
      }
      this.closeTrash(false);
    }
    if (this.activePage === 'messages' && page !== 'messages') this.resetSmsOtp();
    if (this.activePage === 'history' && page !== 'history') this.archive.reset();
    if (page === 'history') void this.archive.open();
    if (this.activePage === 'network' && page !== 'network') this.cancelNetworkTest();
    if (this.activePage === 'processes' && page !== 'processes') this.resetProcesses();
    if (this.activePage === 'events' && page !== 'events') this.eventSync.cancel();
    if (this.activePage === 'sim' && page !== 'sim') this.roaming.reset();
    if (this.activePage === 'sim' && page !== 'sim') this.clearSimPin();
    if (page === 'sim') {
      void this.roaming.read();
      void this.readSimPin();
    }
    if (this.activePage === 'account' && page !== 'account' && this.configurationEnabled) {
      void this.setConfiguration(false);
    }
    if (this.activePage === 'settings' && page !== 'settings') { this.sip.reset(); this.usbShare.suspend(); }
    if (page === 'settings') {
      void this.deviceBadge.read();
      void this.sip.read();
      void this.usbShare.read();
      void this.readPrepaid();
    }
    if (page === 'overview') void this.readPrepaid();
    if (this.activePage === 'forwarding' && page !== 'forwarding') {
      this.forwardPanel.suspend();
      this.forwardHistory.reset();
    }
    if (this.activePage === 'security' && page !== 'security') {
      this.nasPanel.reset();
      this.resetAirsim();
    }
    if (this.activePage === 'tools' && page !== 'tools') {
      this.receiptView++;
      $('receiptResult').textContent = '尚未查询';
      $('diagnosticsReport').open = false;
      $('diagnosticsPreview').textContent = '';
      this.configurationState.read = null;
      this.configurationState.reset();
      this.nknPanel.reset();
    }
    if (this.activePage === 'wifi-setup' && page !== 'wifi-setup') this.apWifi.suspend();
    if (this.activePage === 'network' && page !== 'network') this.wifiBook?.reset();
    if (page !== this.activePage) this.resetForwardingHealth();
    this.activePage = page;
    if (page === 'network') this.linkCheck?.render();
    this.showRinging(this.ringing);
    if (page === 'overview') void this.readForwardingHealth(true);
    if (page === 'phone') this.hydrateCallNumbers();
    if (page === 'messages') void this.readSmsOtp();
    if (page === 'gnss') void this.readGnss();
    else this.gnssJob = null;
    if (page === 'network') void this.readSavedWifiCapability();
    if (page === 'account') this.renderAccount();
    if (page === 'phone') {
      void this.readTestCapabilities();
      void this.phone.refresh();
    }
    if (page === 'wifi-setup') void this.openApWifi().catch(error => this.toast(error.message, 'info'));
    if (page === 'bluetooth') void this.bluetoothPanel.read();
    else this.bluetoothPanel.reset();
    if (page === 'security') void this.loadSecurityPage();
    if (page === 'events') { this.renderEvents(); this.renderDeviceEvents(); void this.readDeviceEvents(); }
    if (page === 'forwarding') void this.forwardPanel.enter();
    if (page === 'hardware' && this.real) void this.health.refresh(true);
    if (page === 'processes') this.readProcesses().catch(error => { $('processState').textContent = error.message; });
    if (page === 'tools') {
      this.configurationState.read = options => this.readConfiguration(options);
      this.configurationState.reset();
      this.emit('打开工具与诊断', 'b');
      void this.readSmsCapability();
      void this.readTestCapabilities();
      void this.readForwardingHealth();
    }
  }

  async refreshAll() {
    if (!this.real) { this.openLogin(); return; }
    const reads = [this.refreshStatus(true), this.refreshLists(false,true)];
    if (this.activePage === 'processes') reads.push(this.readProcesses());
    if (this.activePage === 'hardware') reads.push(this.health.refresh(true));
    if (this.activePage === 'forwarding') reads.push(this.forwardPanel.refresh());
    if (this.activePage === 'events') reads.push(this.readDeviceEvents());
    if (this.activePage === 'gnss') reads.push(this.readGnss());
    if (this.activePage === 'settings') reads.push(this.usbShare.read(), this.readPrepaid(), this.sip.read());
    if (this.activePage === 'overview') reads.push(this.readPrepaid(), this.readForwardingHealth(true));
    if (this.activePage === 'network') reads.push(this.readSavedWifiCapability());
    if (this.activePage === 'sim') {
      reads.push(this.readSimPin());
      reads.push(this.roaming.read());
    }
    if (this.activePage === 'bluetooth') reads.push(this.bluetoothPanel.read());
    if (this.activePage === 'account') this.renderAccount();
    if (this.activePage === 'tools') {
      reads.push(this.readTestCapabilities(), this.readForwardingHealth());
    }
    await Promise.allSettled(reads);
  }
  async readSnapshot(command, current) {
    // Core uses a shared state lock. Give short overlapping reads time to finish.
    // Stagger conflicting readers on retries only. Never replay a mutation here.
    const offset = {line_status:50,call_status:100,inbox_recent:150,calls_recent:200}[command.op] || 0;
    const lastDelay=750+offset;
    for (const delay of [0,300+offset,lastDelay]) {
      if (delay) await new Promise(resolve=>setTimeout(resolve,delay));
      if (!current()) throw Error('当前读取已结束');
      try { return await this.api.auth(command); }
      catch (error) {
        if (error.coreCode!=='busy' || delay===lastDelay) throw error;
      }
    }
  }
  async refreshStatus(force = false) {
    if (!this.real) return;
    if (this.statusInFlight && !force) return this.statusInFlight;
    if (force) this.statusBackoffMs = 5000;
    const generation = ++this.statusGeneration;
    this.statusPending = true;
    const job = (async () => {
      try { await this.readStatus(generation); }
      finally {
        if (generation === this.statusGeneration) {
          this.statusPending = false;
          this.statusInFlight = null;
        }
      }
    })();
    this.statusInFlight = job;
    return job;
  }
  async readStatus(generation) {
    const epoch = this.viewEpoch;
    const current=()=>this.current(epoch)&&generation===this.statusGeneration;
    const read=op=>this.readSnapshot({op},current);
    $('syncTime').textContent = '更新中…';
    // Publish hardware as soon as its current reply arrives. NetworkManager
    // and the modem can take longer or fail independently.
    const publishSystem = value => {
      const sample = value?.schema === 1 ? value : null;
      if (current()) {
        $('healthLabel').textContent = sample ? '设备在线' : '设备状态待确认';
        $('heroConnection').textContent = sample ? '设备在线' : '状态待确认';
        this.renderSystem(sample,Date.now());
        this.renderDeviceAddress(location.hostname,sample?.wifi);
      }
      return sample;
    };
    const publishLine = value => {
      if (current()) this.renderLine(value ?? {status:'unavailable'});
      return value;
    };
    const callRevision=this.callRevision;
    const skipCallPoll = this.activePage === 'phone' && this.phone?.managing;
    const [system, line, call] = await Promise.allSettled([
      read('system_status').then(publishSystem, error => { publishSystem(null); throw error; }),
      read('line_status').then(publishLine, error => { publishLine(null); throw error; }),
      skipCallPoll ? Promise.resolve(null) : read('call_status')
    ]);
    if (!current()) return;
    // A phone operation may have supplied a newer call snapshot while the other reads waited.
    const publishCall=!skipCallPoll && callRevision===this.callRevision && !this.phoneBusy() && !this.callTest?.running;
    if (publishCall) this.renderCallStatus(call.status==='fulfilled' ? call.value : {available:false});
    const [network] = await Promise.allSettled([read('network_diagnostics')]);
    if (!current()) return;
    let basic;
    if (network.value?.available !== true && network.reason?.status !== 429) {
      this.renderDeviceNetwork();
      basic = await read('network_status').catch(() => null);
      if (!current()) return;
    }
    const failures = [];
    const responded = [system,line,call,network].some(result => result.status === 'fulfilled' && result.value !== null);
    this.statusBackoffMs = responded ? 5000 : Math.min((this.statusBackoffMs || 5000) * 2, 30000);
    document.documentElement.dataset.connection = responded ? 'online' : 'uncertain';
    $('connectionLabel').textContent = responded ? '已连接设备' : '连接待确认';
    $('workspaceDeviceState').textContent = responded ? '已连接' : '连接待确认';
    $('connectDevice').classList.toggle('connected',responded);
    if (!system.value) failures.push('硬件');
    if (line.status !== 'fulfilled') failures.push('SIM');
    this.renderDeviceNetwork(network.value,basic);
    try {
      if (network.status !== 'fulfilled' || typeof network.value?.available !== 'boolean') throw Error('缺少网络状态');
      this.renderNetwork(network.value,basic);
    } catch {
      this.renderNetwork({available:false,reason:network.reason?.message},basic);
      failures.push('网络');
    }
    this.linkCheck?.render({responded,basic});
    if (publishCall && call.status!=='fulfilled') failures.push('通话');
    const issue = failures.join('、');
    $('syncTime').textContent = issue ? issue+'更新失败' : `刚刚 · ${new Date().toLocaleTimeString('zh-CN', { hour:'2-digit', minute:'2-digit' })}`;
    if (responded) this.health?.poll();
    if (issue !== (this.statusIssue || '')) {
      this.statusIssue = issue;
      if (issue) this.emit('状态更新失败：'+issue,'n');
      else this.emit('设备状态已恢复更新');
    }
    if (!responded) {
      this.mediaCapabilityKnown = false;
      this.resetForwardingHealth();
    }
    const simReady = line.status === 'fulfilled' && this.line?.status === 'ready';
    let callHealth = this.lastCallHealth || { label: '待确认', ok: false };
    if (!skipCallPoll) {
      if (call.status !== 'fulfilled' || call.value?.available !== true) {
        callHealth = { label: '不可用', ok: false };
      } else if (call.value?.control_api === false) {
        callHealth = { label: '仅只读', ok: false };
      } else if (!simReady) {
        callHealth = { label: '待就绪', ok: false };
      } else if (['home-sms-only','roaming-sms-only'].includes(this.registration)) {
        callHealth = { label: '仅短信', ok: false };
      } else if (call.value.control_api !== true || !isRegistered(this.registration)) {
        callHealth = { label: '待确认', ok: false };
      } else {
        // The control API does not establish IMS registration or call completion.
        callHealth = { label: '可控制', ok: true };
      }
      this.lastCallHealth = callHealth;
    } else if (!simReady) {
      callHealth = { label: '待就绪', ok: false };
    }
    this.renderServiceHealth({
      api: responded,
      network: network.status === 'fulfilled' && network.value?.available === true,
      call: callHealth,
    });
  }
  paintForwardingHealth(label,detail,state='unknown') {
    const pill = $('healthForwarding');
    pill.textContent = label;
    pill.classList.toggle('success',state === 'online');
    pill.classList.toggle('neutral',state !== 'online');
    $('overviewForward').dataset.state = state;
    $('overviewForwardState').textContent = label;
    $('overviewForwardDetail').textContent = detail;
    this.showDelivery(null);
    $('overviewForwardReceipt').textContent = '';
    $('overviewForwardReceipt').hidden = true;
    $('overviewForwardCheck').disabled = state === 'loading';
  }
  resetForwardingHealth() {
    this.fwHealthGen = (this.fwHealthGen || 0) + 1;
    this.fwNextRead = 0;
    this.fwReading = false;
    clearTimeout(this.fwExpiry);
    this.paintForwardingHealth('待刷新','查看投递队列与服务状态');
  }
  async readForwardingHealth(background = false) {
    if (!this.real || document.hidden || this.fwReading) return;
    if (background && (this.activePage !== 'overview' || Date.now() < this.fwNextRead || this.phoneBusy() || this.callTest?.running)) return;
    if (this.phoneBusy() || this.callTest?.running) {
      this.toast?.('正在处理通话，请结束后再刷新转发状态','info');
      return;
    }
    const first = !this.fwNextRead;
    this.fwReading = true;
    this.fwNextRead = Date.now() + 15000;
    const epoch = this.viewEpoch, gen = this.fwHealthGen = (this.fwHealthGen || 0) + 1, token = this.api.token;
    clearTimeout(this.fwExpiry);
    if (!background || first) this.paintForwardingHealth('读取中','正在核对投递服务','loading');
    let status;
    let failure;
    // Only retry a read. Do not retry a refusal, an invalid payload or a write.
    const transient = error => error?.coreCode === 'busy' || error?.name === 'AbortError' ||
      error?.transportFailure === true || [408,429,502,503,504].includes(error?.status);
    for (let attempt=0; attempt<2; attempt++) {
      try {
        status = await this.api.auth({op:'forwarding_status'},4000);
        failure = null;
        break;
      } catch (error) {
        failure = error;
        if (attempt || error?.status === 429 || !transient(error) || !this.current(epoch) || gen !== this.fwHealthGen) break;
        await new Promise(resolve => setTimeout(resolve,750));
        if (!this.current(epoch) || gen !== this.fwHealthGen) return;
        if (token !== this.api.token || document.hidden || this.phoneBusy() || this.callTest?.running) {
          this.resetForwardingHealth();
          return;
        }
      }
    }
    if (!this.current(epoch) || gen !== this.fwHealthGen) return;
    this.fwReading = false;
    if (token !== this.api.token || document.hidden) return this.resetForwardingHealth();
    if (status?.available !== true || status.configuration_api !== true ||
        !Number.isSafeInteger(status.generation) || status.generation < 0 || typeof status.enabled !== 'boolean') {
      if (transient(failure)) {
        this.paintForwardingHealth('暂未更新','设备忙或连接不稳定，稍后自动刷新');
      } else {
        const denied = failure?.coreCode === 'denied' || [401,403].includes(failure?.status);
        this.paintForwardingHealth('读取失败',denied?'请核对当前账号的转发权限':'未取得有效的服务状态，请刷新重试','attention');
      }
      return;
    }
    // Expire stale evidence even when a call suspends background reads.
    this.fwExpiry = setTimeout(() => {
      if (this.current(epoch) && gen === this.fwHealthGen) this.resetForwardingHealth();
    },30000);
    const verified = status.service_management_api === true && status.process_state_verified === true &&
      status.service_action === 'completed';
    const running = verified && status.enabled && status.state === 'running' && status.delivery_api === true;
    const count = n => Number.isSafeInteger(n) && n >= 0;
    const {failed,unknown,queued,in_flight} = status;
    const issues = [count(failed) && failed && '失败 '+failed, count(unknown) && unknown && '结果不明 '+unknown].filter(Boolean);
    const tasks = [count(queued) && queued && '待发 '+queued, count(in_flight) && in_flight && '递送中 '+in_flight].filter(Boolean);
    const age = status.oldest_pending_seconds;
    const stalled = count(age) && age >= 300 && tasks.length > 0;
    if (stalled) issues.push('最久等待 '+Math.floor(age/60)+' 分钟');
    if (status.quick_test_active === true) this.paintForwardingHealth('测试中','临时测试不代表已开启转发');
    else if (!status.enabled) {
      const stopped = verified && status.state === 'disabled';
      this.paintForwardingHealth(stopped?'已关闭':'策略关闭',stopped?'转发服务已停止':'进程状态待确认');
    } else if (!running) this.paintForwardingHealth('待确认','策略已开启 · 服务未核实','attention');
    else if (issues.length) this.paintForwardingHealth(stalled?'转发积压':'待核对',issues.join(' · '),'attention');
    else if (![failed,unknown,queued,in_flight].every(count)) this.paintForwardingHealth('服务运行中','队列信息不完整');
    else this.paintForwardingHealth('运行中',tasks.join(' · ') || '队列为空 · 查看转发记录','online');
    this.showDelivery(status.sms_today);
    const confirmed = status.last_confirmed_at;
    if (count(confirmed) && confirmed > 0 && confirmed < 8640000000000) {
      const stamp = new Date(confirmed*1000).toLocaleString('zh-CN',{hour12:false});
      const el = $('overviewForwardReceipt');
      el.textContent = '最近通道确认 '+stamp;
      el.hidden = false;
    }
    if (running && !status.quick_test_active && [failed,unknown,queued,in_flight].every(count)) {
      const incident = stalled ? '转发积压' : issues.length ? '转发有异常' : '';
      const key = incident ? [epoch,status.generation,incident].join('/') : '';
      if (key && key !== this.fwIncident) this.toast?.(incident+'，请查看转发记录','info');
      this.fwIncident = key;
    }
  }
  renderServiceHealth(probe = {}) {
    const paint = (id, label, ok) => {
      const el = $(id);
      if (!el) return;
      el.textContent = label;
      el.classList?.toggle?.('success', ok === true);
      el.classList?.toggle?.('neutral', ok !== true);
    };
    if (probe.api !== undefined) paint('healthApi', probe.api ? '正常' : '异常', probe.api);
    if (probe.network !== undefined) paint('healthNetwork', probe.network ? '正常' : '待确认', probe.network);
    const smsOk = !this.listNotice?.sms && this.inboxTotal !== undefined && this.inboxTotal !== null;
    paint('healthSms', this.listNotice?.sms ? '异常' : smsOk ? '正常' : '待读取', smsOk);
    if (probe.call !== undefined) paint('healthCall', probe.call.label, probe.call.ok);
    const mediaLabel = probe.api === false || !this.mediaCapabilityKnown ? '待确认' : (this.mediaAvailable ? '已启用' : '未启用');
    paint('healthMedia', mediaLabel, probe.api !== false && this.mediaCapabilityKnown === true && this.mediaAvailable === true);
  }
  closeMessage() {
    this.messageDetailGeneration++;
    this.smsManager.select(null);
    this.clearMessage();
  }
  listReadFailed(kind,error) {
    const sms=kind==='sms', label=sms?'短信':'通话记录';
    const denied=error?.coreCode==='denied' || [401,403].includes(error?.httpStatus);
    const rows=sms?this.getMessages():this.getCalls();
    this.listNotice[kind]=denied ? '无权读取'+label+'，请核对当前账号权限' :
      label+'读取失败，'+(rows.length?'当前显示上次读取的内容':'请稍后刷新');
    if (denied) {
      rows.splice(0);
      if (sms) {
        this.inboxTotal=this.inboxCursor=this.inboxVisibility=null;
        this.smsSearch?.invalidate('暂无短信读取权限，请检查登录状态。');
        this.resetSmsOtp();
        this.smsRead.clear();
        this.closeMessage();
        $('moreMessages').hidden=true;
        $('#page-overview .metric-card:first-child .metric-bottom strong').textContent='—';
      } else {
        this.callsTotal=this.callsCursor=null;
        this.callNumberRealm=null;
        this.resetCallNumberState({clearCache:true});
        this.library?.reset();
        this.closeCallDetail();
        this.syncCallPaging();
      }
    }
    this.renderRecordActions();
    this.emit(label+'更新失败：'+(error?.message || '请求失败'),'n');
  }
  async refreshLists(force = false, refreshOtp = false) {
    if (!this.real) return;
    if (this.listsInFlight && !force) {
      if (!refreshOtp) return this.listsInFlight;
      // A manual refresh needs a snapshot taken after the click. Share the
      // follow-up read with other waiters and yield to a newer forced read.
      const epoch=this.viewEpoch, generation=this.listGeneration;
      await this.listsInFlight;
      if (!this.current(epoch)) return;
      if (generation!==this.listGeneration) return this.listsInFlight;
    }
    this.listsBusy = true;
    const epoch = this.viewEpoch, generation = ++this.listGeneration;
    const current=()=>this.current(epoch)&&generation===this.listGeneration;
    const job = (async () => {
      try {
        const [inbox, calls] = await Promise.allSettled(['inbox_recent','calls_recent'].map(op=>
          this.readSnapshot({op,before:null,limit:16},current)));
        if (!current()) return;
        const results={sms:false,call:false};
        let syncOtp=refreshOtp || force || !!this.smsOtpIssue;
        for (const [kind,result,field] of [['sms',inbox,'messages'],['call',calls,'calls']]) {
          try {
            if (result.status==='rejected') throw result.reason;
            const page=result.value;
            if (!Array.isArray(page?.[field]) || !Number.isSafeInteger(page.total) || page.total<page[field].length)
              throw Error('设备返回的记录列表不完整');
            this.listNotice[kind]='';
            if (kind==='sms') syncOtp=this.applyInbox(page,force) || syncOtp;
            else this.applyCalls(page,force);
            results[kind]=true;
          } catch (error) { this.listReadFailed(kind,error); }
        }
        this.renderServiceHealth();
        if (results.sms && syncOtp) {
          await this.readSmsOtp();
          if (this.listNotice.sms) results.sms=false;
        }
        if (results.sms) await this.syncOlderPage('sms',current);
        if (results.call) await this.syncOlderPage('call',current);
        if (current()) return results;
      } finally {
        if (generation === this.listGeneration) {
          this.listsBusy = false;
          this.listsInFlight = null;
        }
      }
    })();
    this.listsInFlight = job;
    return job;
  }
  // Another browser, or the NAS, may read a record on an earlier page. Each
  // refresh checks one of those pages in turn, so every page is caught up
  // without reading the whole history again.
  async syncOlderPage(kind,current) {
    const pages=this.olderPages[kind];
    if (!current() || !pages.length) return;
    const sms=kind==='sms', before=pages.shift();
    pages.push(before);
    let page;
    try { page=await this.api.auth({op:sms?'inbox_recent':'calls_recent',before,limit:16}); }
    catch { return; }
    if (!current() || pages!==this.olderPages[kind] || page?.cursor?.db_epoch!==before.db_epoch ||
        (sms && page.visibility_seq!==this.inboxVisibility)) return;
    const fresh=new Map((page[sms?'messages':'calls'] || []).map(row=>[row.id,sms?this.mapMessage(row):this.mapCall(row)]));
    let changed=false;
    for (const row of sms?this.getMessages():this.getCalls()) {
      const next=fresh.get(row.id);
      if (!next || (!sms && next.line!==row.line)) continue;
      for (const field of sms?['read']:['label','missed','kind','connected_at','ended_at']) {
        if (next[field]!==row[field]) { row[field]=next[field]; changed=true; }
      }
    }
    if (changed) this.renderRecordActions();
  }
  resetSmsOtp() {
    this.smsOtpJob=null;
    this.smsOtp=null;
    this.smsOtpIssue='';
    $('moreOtpMessages').hidden=true;
    $('moreOtpMessages').disabled=false;
  }
  async readSmsOtp(more=false) {
    if (!this.real || !this.inboxCursor || this.activePage!=='messages' || !$('trashCard').hidden) return;
    if (more && (this.smsOtpJob || !this.smsOtp?.hasMore)) return;
    const job={}, epoch=this.viewEpoch, view=this.recordsViewEpoch;
    const current=()=>this.current(epoch) && this.recordsViewEpoch===view && this.smsOtpJob===job;
    const previous=more?this.smsOtp:null, button=$('moreOtpMessages');
    this.smsOtpJob=job;
    button.disabled=true;
    try {
      if (!more) {
        await this.smsManager.permissions();
        if (!current()) return;
        if (!this.smsManager.otpFolderApi) { this.resetSmsOtp(); this.renderRecordActions(); return; }
      }
      const page=await this.readSnapshot({op:'sms_otp_recent',before:previous?.cursor??null,limit:16},current);
      if (!current()) return;
      const cursor=page?.cursor, sequence=value=>typeof value==='string' && /^(0|[1-9][0-9]{0,18})$/.test(value);
      if (!Array.isArray(page?.messages) || page.messages.length>16 || typeof page.has_more!=='boolean' ||
          !sequence(page.visibility_seq) || !sequence(cursor?.seq) ||
          typeof cursor.db_epoch!=='string' || !cursor.db_epoch || cursor.db_epoch.length>64 ||
          page.has_more && !page.messages.length) throw Error('验证码列表响应无效');
      // Both views are read in separate transactions. Never append or publish
      // a folder from a different database or delete/restore revision.
      if (page.visibility_seq!==this.inboxVisibility || cursor.db_epoch!==this.inboxCursor?.db_epoch ||
          previous && (page.visibility_seq!==previous.visibility || cursor.db_epoch!==previous.cursor.db_epoch))
        throw Error('短信列表已变化');
      if (previous && page.messages.length && BigInt(cursor.seq)>=BigInt(previous.cursor.seq)) throw Error('验证码分页未继续');
      const rows=previous?[...previous.rows]:[], ids=new Set(rows.map(row=>row.id));
      for (const message of page.messages) {
        if (typeof message?.id!=='string' || !smsId.test(message.id) || ids.has(message.id) ||
            typeof message.otp_code!=='string' || !/^[0-9]{4,8}$/.test(message.otp_code)) throw Error('验证码记录无效');
        ids.add(message.id);
        rows.push({...this.mapMessage(message),code:message.otp_code});
      }
      this.smsOtp={rows,cursor,visibility:page.visibility_seq,hasMore:page.has_more};
      this.smsOtpIssue='';
      button.hidden=!page.has_more;
      this.renderRecordActions();
    } catch (error) {
      if (!current()) return;
      if (error?.coreCode==='denied' || [401,403].includes(error?.httpStatus)) {
        this.listReadFailed('sms',error);
        return;
      }
      this.smsOtp=null;
      this.smsOtpIssue='验证码列表同步失败，仅显示已加载短信中的验证码。';
      button.hidden=true;
      this.renderRecordActions();
    } finally {
      if (current()) { this.smsOtpJob=null; button.disabled=false; }
    }
  }
  async loadMoreMessages() {
    this.requireLogin();
    if ($('moreMessages').disabled) return;
    if (this.listsInFlight) {
      const waitEpoch = this.viewEpoch;
      await this.listsInFlight.catch(() => {});
      if (!this.current(waitEpoch)) return;
    }
    if (!this.inboxCursor || this.listsBusy || $('moreMessages').disabled) return;
    const epoch = this.viewEpoch, generation = this.listGeneration;
    this.loadingMessages = true;
    $('moreMessages').disabled = true; $('moreMessages').textContent = '加载中…';
    try {
      const page = await this.api.auth({ op:'inbox_recent', before:this.inboxCursor, limit:16 }); this.requireCurrent(epoch);
      if (generation !== this.listGeneration) return;
      if (page.visibility_seq !== this.inboxVisibility || !page.cursor || !page.messages?.length ||
          page.cursor.db_epoch !== this.inboxCursor?.db_epoch || page.cursor.seq===this.inboxCursor?.seq) {
        await this.refreshLists(true);
        return;
      }
      this.olderPages.sms.push(this.inboxCursor);
      this.appendInbox(page); this.inboxCursor = page.cursor; this.inboxTotal = page.total;
      $('moreMessages').hidden = this.getMessages().length >= Number(page.total);
    } catch (error) {
      if (this.current(epoch) && generation===this.listGeneration) this.listReadFailed('sms',error);
    }
    finally {
      if (this.current(epoch)) {
        this.loadingMessages = false; $('moreMessages').disabled = false; $('moreMessages').textContent = '加载更多短信';
      }
    }
  }
  syncCallPaging() {
    const done = !this.callsCursor || this.getCalls().length >= this.callsTotal;
    $('moreCalls').hidden = done;
    $('moreCalls').disabled = $('allCalls').disabled = done || !!this.loadingCalls;
    $('moreCalls').textContent = this.loadingCalls ? '加载中…' : '加载更多通话';
  }
  async loadMoreCalls() {
    this.requireLogin();
    if (!this.callsCursor || this.loadingCalls || this.getCalls().length >= this.callsTotal) return;
    const epoch = this.viewEpoch, generation = this.listGeneration, before = this.callsCursor;
    this.loadingCalls = true;
    this.syncCallPaging();
    try {
      // Calls render before OTP and older-page reconciliation has finished.
      // Reserve both buttons now, but only read against that same snapshot.
      if (this.listsInFlight) {
        const refreshed = await this.listsInFlight;
        if (!refreshed?.call || !this.current(epoch) || generation!==this.listGeneration ||
            before!==this.callsCursor || this.getCalls().length >= this.callsTotal) return;
      }
      if (this.listsBusy) return;
      const page = await this.api.auth({op:'calls_recent',before,limit:16});
      if (!this.current(epoch) || generation!==this.listGeneration || before!==this.callsCursor) return;
      if (!page.cursor || page.cursor.db_epoch!==before.db_epoch || page.total!==this.callsTotal ||
          page.cursor.seq===before.seq || !page.calls?.length) {
        await this.refreshLists(true);
        return;
      }
      this.olderPages.call.push(before);
      this.appendCalls(page);
      this.callsCursor = page.cursor;
    } catch (error) {
      if (this.current(epoch) && generation===this.listGeneration) this.listReadFailed('call',error);
    } finally {
      if (this.current(epoch)) {
        this.loadingCalls = false;
        this.syncCallPaging();
      }
    }
  }

  renderSystem(sample,receivedAt) {
    const s = sample || {};
    // Never join a sleeping tab, a reboot or a clock change to live readings.
    const at = receivedAt ?? Date.now();
    const last = this.resources?.at(-1);
    const uptimeValid = Number.isSafeInteger(s.uptime_seconds) && s.uptime_seconds >= 0;
    if ((last && (at < last.at || at - last.at > 15000)) ||
        (uptimeValid && s.uptime_seconds < this.trendUptime)) {
      this.resources = [];
      this.systemPrev = this.trendSelection = this.trendUptime = null;
    }
    if (uptimeValid) this.trendUptime = s.uptime_seconds;
    const previous = this.systemPrev;
    this.systemPrev = sample;
    this.showActivity(sample?.daily_activity);
    const warnings = sample ? safeSnapshot(sample).advice.filter(message=>!message.startsWith('未获取')) : [];
    const banner = $('resourceWarnings');
    if (banner) {
      banner.hidden = !warnings.length;
      banner.textContent = warnings.join(' ');
    }
    const cpu = cpuPercent(previous,s);
    const cores = Number.isSafeInteger(s.cpu_cores) && s.cpu_cores > 0 ? s.cpu_cores+' 核' : '—';
    const load = finite(s.load_1m) !== null && s.load_1m >= 0 ? s.load_1m.toFixed(2) : '—';
    const degrees = finite(s.temperature_c);
    const temp = degrees !== null && degrees >= -40 && degrees <= 150 ? degrees : null;
    const temperature = temp === null ? '—' : Math.round(temp)+' °C';
    const uptimeText = uptime(s.uptime_seconds);
    const sampled = sample ? new Date(at).toLocaleTimeString('zh-CN',{hour12:false}) : null;
    const cpuText = cpu !== null ? cpu+'%' : hasCpuCounters(s) ? '采样中' : '—';
    // Keep fractional occupancy in the bar and reserve 0% and 100% for
    // genuinely empty and full partitions, including small persistent stores.
    const occupancy = (total,used) => {
      const percent = used / total * 100;
      const label = percent > 0 && percent < 1 ? '<1%'
        : percent > 99 && percent < 100 ? '>99%' : Math.round(percent)+'%';
      return {percent,label};
    };
    const capacity = (total,free) => {
      const percent = usedPercent(total,free);
      if (percent === null) return {percent,detail:'暂无读数'};
      return {percent,usage:bytes(total-free)+' / '+bytes(total),detail:'可用 '+bytes(free)};
    };
    const storageCapacity = (total,available,used,reserved) => {
      const fallbackPercent = usedPercent(total,available);
      if (fallbackPercent === null) return {percent:null,detail:'暂无读数'};
      const validBreakdown = Number.isSafeInteger(used) && used >= 0 &&
        Number.isSafeInteger(reserved) && reserved >= 0 &&
        used + reserved + available === total;
      if (validBreakdown) {
        const detail = reserved > 0 ?
          `系统预留 ${bytes(reserved)} · 可用 ${bytes(available)}` :
          `可用 ${bytes(available)}`;
        return {...occupancy(total,used), usage:`已用 ${bytes(used)} / ${bytes(total)}`, detail};
      }
      return {
        ...occupancy(total,total-available),
        usage: bytes(total - available) + ' / ' + bytes(total),
        detail: total > available ? `含系统预留 · 可用 ${bytes(available)}` : `可用 ${bytes(available)}`
      };
    };
    const memory = capacity(s.memory_total_bytes,s.memory_available_bytes);
    const storage = storageCapacity(s.storage_total_bytes,s.storage_free_bytes,s.storage_used_bytes,s.storage_reserved_bytes);
    const data = storageCapacity(s.data_storage_total_bytes,s.data_storage_free_bytes,s.data_storage_used_bytes,s.data_storage_reserved_bytes);
    const cpuDetail = [cores === '—' ? null : cores, load === '—' ? null : '1 分钟负载 '+load]
      .filter(Boolean).join('\n') || '暂无读数';
    const readings = {Cpu:{percent:cpu,detail:cpuDetail}, Memory:memory, Storage:storage, Data:data};
    const keepUnitsTogether = value => value.replace(/(\d) ([KMGT]?B)\b/g,'$1\u00a0$2');
    for (const [name,reading] of Object.entries(readings)) {
      const value = name==='Cpu' ? cpuText : reading.percent===null ? '—' : (reading.label ?? reading.percent+'%');
      const width = (reading.percent ?? 0)+'%';
      const state = reading.percent !== null ? 'ready' : value === '采样中' ? 'sampling' : 'missing';
      const usageText = keepUnitsTogether(reading.usage ?? '');
      const detail = sample ? reading.detail : '更新失败';
      for (const prefix of ['perf','settings']) {
        const tile = $(prefix+name);
        const usage = tile.querySelector('.performance-usage');
        tile.querySelector('strong').textContent = value;
        tile.querySelector('small').textContent = keepUnitsTogether(detail);
        usage.hidden = !usageText;
        usage.textContent = usageText;
        tile.setAttribute('data-reading',state);
        tile.style.setProperty('--amount',width);
      }
      $('hw'+name).textContent = value;
      $('hw'+name).setAttribute('data-reading',state);
      $('hw'+name+'Bar').style.width = width;
      $('hw'+name+'Bar').setAttribute('data-reading',state);
      $('hw'+name+'State').textContent = usageText ?
        usageText+'\n'+keepUnitsTogether(detail) : detail.replaceAll('\n',' · ');
    }
    $('settingsSample').textContent = $('perfTime').textContent = sampled ? '采样于 '+sampled : '设备读数更新失败';
    $('settingsDeviceReading').textContent = sample ? '已读取' : '读数不可用';
    $('settingsDeviceReading').classList.toggle('success',!!sample);
    $('settingsDeviceReading').classList.toggle('neutral',!sample);
    $('settingsTemperature').textContent = $('hwTemp').textContent = temperature;
    $('hwLoad').textContent = load;
    $('hwCores').textContent = cores;
    $('hwUptime').textContent = $('.hero-footer strong').textContent = uptimeText;
    const model = text(s.model,'RustSimHub 设备');
    renderAppSpace(s);
    const app = applicationVersion(s);
    $('settingsRelease').textContent = app || (sample ? '固件版本未报告' : '固件待读取');
    $('settingsVersion').textContent = sample ?
      (app || '固件版本未报告') :
      '暂未读取到版本。';
    $('hwModel').textContent = sample ? model : '—';
    $('heroModel').textContent = model;
    this.deviceBadge.setModel(model);
    $('hwOs').textContent = text(s.os);
    $('hwKernel').textContent = text(s.kernel);
    $('hwVersion').textContent = sample ? app || '未报告' : '—';
    $('.sidebar-footer b').textContent = app || '固件版本未知';
    $('heroSystem').textContent = !sample ? '系统读数更新失败' :
      [text(s.os,''),app].filter(Boolean).join(' · ') || '系统信息未提供';
    $('.hero-footer span:nth-child(2) strong').textContent = uptimeValid ?
      new Date(at-s.uptime_seconds*1000).toLocaleString('zh-CN') : '—';
    const settingsValues = { '设备型号':$('hwModel').textContent,'在线核心':cores,'操作系统':$('hwOs').textContent,
      '内核版本':$('hwKernel').textContent,'运行时间':uptimeText };
    $$('#page-settings .info-list>div').forEach(row => {
      const label=row.querySelector('span')?.textContent;
      if (Object.hasOwn(settingsValues,label)) row.querySelector('strong').textContent=settingsValues[label];
    });
    const overviewTemp = $('overviewTemperature');
    const temperatureState = overviewTemp.querySelector('.pill');
    overviewTemp.querySelector('.metric-bottom strong').textContent = temp===null ? '—' : String(Math.round(temp));
    overviewTemp.querySelector('.metric-bottom > span').hidden = temp===null;
    temperatureState.textContent = !sample ? '更新失败' : temp===null ? '未提供' : '已采样';
    temperatureState.classList.toggle('success',temp!==null);
    temperatureState.classList.toggle('neutral',temp===null);
    this.drawHardwareTrend(cpu,memory.percent,temp,at,!!sample,storage.percent,data.percent);
  }
  drawHardwareTrend(cpu,memory,temp,at,sampleAvailable,storage=null,data=null) {
    this.resources=[...this.resources,{cpu,memory,temp,at,storage,data}].slice(-60);
    // Use the same percentage scale across tiles. A missing current reading clears the preview.
    const recent=this.resources.slice(-30);
    for (const name of ['Cpu','Memory','Storage','Data']) {
      const values=recent.map(point=>point[name.toLowerCase()]);
      const run=values.slice(values.lastIndexOf(null)+1);
      const path=plot(run,{width:100,top:2,bottom:30,min:0,max:100});
      for (const prefix of ['perf','settings']) {
        $(prefix+name+'MiniLine').setAttribute('d',path.line);
        $(prefix+name+'MiniArea').setAttribute('d',path.area);
      }
    }
    const temps=this.resources.slice(-30).map(point=>point.temp);
    const validTemps=temps.filter(value=>value!==null);
    let spark='',range='';
    if (validTemps.length>1) {
      const min=Math.min(...validTemps), max=Math.max(...validTemps);
      spark=plot(temps,{width:100,top:2,bottom:26,min:min-1,max:max+1}).line;
      const low=Math.round(min), high=Math.round(max);
      range=(low===high ? low : low+'–'+high)+' °C';
    }
    $('hwTempLine').setAttribute('d',spark);
    $('overviewTempLine').setAttribute('d',temp===null ? '' : spark);
    const tempState=$('hwTempState');
    if (temp===null) {
      const status=sampleAvailable ? '暂无读数' : '更新失败';
      tempState.textContent=spark ? status+' · 历史 '+range : status;
    } else {
      tempState.textContent=spark ? '近期 '+range : '实时采样';
    }
    tempState.classList.toggle('success',temp!==null);

    this.renderTrendWindow();
  }

  trendPoints() {
    return this.resources.slice(-(this.trendWindow || 60));
  }

  setTrendWindow(size) {
    if (![12,30,60].includes(size)) return;
    this.trendWindow=size;
    $$('[data-trend-window]').forEach(button =>
      button.setAttribute('aria-pressed',String(Number(button.dataset.trendWindow)===size)));
    this.renderTrendWindow();
  }

  toggleTrendMetric(metric) {
    if (!['cpu','memory','temp'].includes(metric)) return;
    this.trendMetric=this.trendMetric===metric ? null : metric;
    $$('[data-trend-metric]').forEach(button => {
      const selected=button.dataset.trendMetric===this.trendMetric;
      button.setAttribute('aria-pressed',String(selected));
      button.title=selected?'再次点击查看 CPU 和内存对比':'单独查看此项趋势';
    });
    this.renderTrendWindow();
  }

  renderTrendWindow() {
    const points=this.trendPoints();
    const solo=this.trendMetric, thermal=solo==='temp';
    const temps=points.map(point=>point.temp).filter(Number.isFinite);
    const bounds={width:600,top:6,bottom:154,min:0,max:100};
    // Keep four equal intervals with integer labels, including for flat traces.
    if (thermal && temps.length) {
      const min=Math.min(...temps), max=Math.max(...temps);
      const step=Math.ceil((max-min+2)/4), center=Math.round((min+max)/2);
      bounds.min=center-2*step;
      bounds.max=center+2*step;
    }
    this.trendBounds=bounds;
    Array.from($('trendAxis').children).forEach((tick,index)=>{
      const value=bounds.max-index*(bounds.max-bounds.min)/4;
      tick.textContent=thermal ? (temps.length ? value+'°C' : '') : value+'%';
    });
    const label={cpu:'CPU 占用百分比',memory:'内存占用百分比',temp:'设备温度（°C）'}[solo]||'CPU 与内存占用百分比';
    $('trendGraph').setAttribute('aria-label','按采样顺序显示'+label);
    for (const name of ['Cpu','Memory']) {
      const values=points.map(point=>point[name.toLowerCase()]);
      const valid=values.filter(Number.isFinite);
      $('trend'+name+'Peak').textContent=valid.length ? Math.max(...valid)+'%' : '—';
      const samples=!solo||solo===name.toLowerCase()?values:[];
      if (name==='Cpu') drawSeries('hwTrendPath','hwAreaPath',samples,bounds);
      else drawSeries('hwMemoryTrendPath',null,samples,bounds);
    }
    drawSeries('hwTempTrendPath',null,thermal ? points.map(point=>point.temp) : [],bounds);
    const low=Math.round(Math.min(...temps)), high=Math.round(Math.max(...temps));
    $('trendTempRange').textContent=temps.length ? (low===high ? low : low+'–'+high)+' °C' : '—';
    this.selectTrend(this.trendSelection);
  }

  selectTrend(selection) {
    const points=this.trendPoints(), last=points.length-1;
    if (last<0) return;
    // Retain the selected object when the sliding window drops an older sample.
    const selected=points.indexOf(selection);
    const index=selected>=0 ? selected : last;
    const point=points[index], live=index===last;
    this.trendSelection=live ? null : point;
    const clock=p=>new Date(p.at).toLocaleTimeString('zh-CN',{hour12:false});
    const percent=n=>n===null?'—':n+'%';
    const cpu=percent(point.cpu), memory=percent(point.memory);
    const temp=point.temp===null?'—':Math.round(point.temp)+' °C';
    const position=last ? index/last*100 : 100;
    const cursor=$('trendCursor'), guide=$('trendGuide');
    cursor.max=String(Math.max(1,last));
    cursor.value=String(last ? index : 1);
    cursor.disabled=last<1;
    cursor.setAttribute('aria-valuetext',clock(point)+'，CPU '+cpu+'，内存 '+memory+'，温度 '+temp);
    guide.hidden=last<1;
    guide.style.left=position+'%';
    const {min,max,top,bottom}=this.trendBounds;
    for (const name of ['Cpu','Memory','Temp']) {
      const key=name.toLowerCase(), value=point[key], dot=$('trend'+name+'Dot');
      dot.hidden=!Number.isFinite(value)||(this.trendMetric ? this.trendMetric!==key : key==='temp');
      if (!dot.hidden) dot.style.top=(bottom-(value-min)/(max-min)*(bottom-top))/160*100+'%';
    }
    $('trendCpu').textContent=cpu;
    $('trendMemory').textContent=memory;
    $('trendTemp').textContent=temp;
    $('trendStart').textContent=last?clock(points[0]):'';
    $('trendEnd').textContent=clock(points[last]);
    $('trendTime').textContent=(live?'最新 · ':'历史 · ')+clock(point);
    $('trendLive').hidden=live;
    $('trendHint').hidden=!live || last<1;
    $('trendHint').textContent=this.trendMetric?'再次点击所选项返回对比':'拖动查看历史 · 点击指标单独查看';
    const missing=this.trendMetric ? point[this.trendMetric]===null : point.cpu===null && point.memory===null;
    $('hwTrendState').textContent=missing?'该次读数缺失':
      last<1?'等待更多样本':live?'最近 '+points.length+' 次采样':'第 '+(index+1)+' / '+points.length+' 次';
  }

  communicationHold() {
    const state=this.line?.status;
    return state && state!=='ready' && Object.hasOwn(LINE,state) ? LINE[state] : '';
  }

  renderLine(line) {
    const previous=this.communicationHold(), oldLine=this.line;
    this.line = line;
    this.renderDeviceLine(line);
    if (this.activePage === 'sim') {
      if (oldLine && (line.status !== oldLine.status || line.line !== oldLine.line || this.currentLineCacheKey(line) !== this.currentLineCacheKey(oldLine))) {
        this.clearSimPin();
        void this.readSimPin();
      } else if (this.simPinStatus) this.paintSimPin();
    }
    if (line.status !== oldLine?.status || line.line !== oldLine?.line ||
        this.currentLineCacheKey(line) !== this.currentLineCacheKey(oldLine)) {
      this.idleCallBadge = null;
      this.closeSimRecords();
      this.renderSimCapacity();
      if (oldLine) this.smsSearch?.invalidate('SIM 状态已变化，请重新搜索。');
      this.showRinging(null);
      this.lastCallHealth = null;
      this.roaming?.syncLine?.();
      if (oldLine && this.currentLineCacheKey(line) !== this.currentLineCacheKey(oldLine)) {
        this.resetForwardingHealth();
        // Retire stale reads and never display one card's deadline on another.
        this.prepaidGeneration = (this.prepaidGeneration || 0) + 1;
        this.prepaidReading = false;
        this.prepaidData = null;
        this.closePrepaidStrip();
        $('prepaidReadWarning').hidden = true;
        this.renderPrepaidReceipt(null);
        for (const id of ['prepaidBillingOverview','prepaidBillingPending']) {
          $(id).hidden = true;
          $(id).textContent = '';
        }
        this.syncPrepaidButtons();
        if (line.status === 'ready' && ['overview','settings'].includes(this.activePage)) void this.readPrepaid();
      }
      this.renderDeviceNetwork();
      // Clear the previous SIM before the asynchronous network read returns.
      this.renderCellular();
      if (oldLine) {
        // A failed poll must not erase the boundary between SIMs.
        if (this.lastRadioSample) this.priorLineSample = this.lastRadioSample;
        this.network = null;
        this.resetCellularTraffic(null);
        const lineSwapped = line.line !== oldLine.line ||
          this.currentLineCacheKey(line) !== this.currentLineCacheKey(oldLine);
        if (lineSwapped || line.status !== oldLine.status) {
          this.resetCallNumberState({ clearCache: lineSwapped });
          if (this.callDetailId) this.closeCallDetail();
        }
        if (line.line !== oldLine.line) {
          this.renderPendingOperation();
          if (this.real) void this.phone.refresh();
        }
      }
    } else if (line.status === 'ready') {
      // The previous network reply can still describe the serving band, but
      // must not turn an old monitor reading into a fresh signal sample.
      const sample = this.networkForLine(this.network, oldLine?.radio);
      if (sample !== this.network && this.network?.available === true) {
        // The current line no longer agrees with the last serving network.
        // Keep Wi-Fi but retire the cellular snapshot even if Core later omits radio.
        if (this.lastRadioSample) this.priorLineSample = this.lastRadioSample;
        this.renderDeviceNetwork(sample);
        // This is the old Wi-Fi sample, so do not append a second point to its chart.
        this.network = sample;
        this.renderCellular(sample);
        this.resetCellularTraffic(sample);
        renderNetworkLinks(sample);
        void this.networkPolicy.observe(sample);
      } else {
        this.renderRadioSummary(sample, this.cellularDataState, true);
      }
    }
    if (previous!==this.communicationHold()) {
      this.onSmsChange?.();
      this.phone.render();
      this.updateTestButtons();
    } else if (oldLine?.radio?.registration !== line.radio?.registration) this.updateTestButtons();
    const label = LINE[line.status] || 'SIM 状态未知';
    $('simLineState').textContent = label;
    $('.connection-flow .flow-node:last-child small').textContent = label;
    $('simEpoch').textContent = Number.isSafeInteger(line.line) ? String(line.line) : '—';
    this.linkCheck?.render();
    if (this.real && this.activePage === 'phone' && line.status === 'ready' &&
        (line.line !== oldLine?.line || this.currentLineCacheKey(line) !== this.currentLineCacheKey(oldLine)) &&
        this.getCalls().some(row => row.number === '号码未知' && (row.line === null || row.line === line.line))) {
      this.hydrateCallNumbers();
    }
  }

  renderDeviceAddress(host,wifi) {
    const hostIsIp = /^\d{1,3}(?:\.\d{1,3}){3}$/.test(host) || host.startsWith('[');
    const wifiIpv4 = typeof wifi?.ipv4 === 'string' ? wifi.ipv4 : '';
    const octets = wifiIpv4.split('.');
    const wifiHasIpv4 = wifi?.connected === true && octets.length === 4 &&
      octets.every(value => /^\d{1,3}$/.test(value) && Number(value) <= 255) &&
      Number(octets[0]) > 0 && Number(octets[0]) < 224 && Number(octets[0]) !== 127;
    const address = !hostIsIp && wifiHasIpv4 ? wifiIpv4 : host;
    $('topbarAddressLabel').textContent = host && !hostIsIp && !wifiHasIpv4 ? '访问地址' : '设备 IP';
    $('topbarAddress').textContent = address || '—';
    $('topbarAddress').title = address === host ? host : `${address} · 通过 ${host} 访问`;
  }

  renderVoiceStatus(sample) {
    const node = $('voiceReadiness');
    if (!node) return;
    clearTimeout(this.imsExpiry);
    const status = this.line?.status;
    const reg = this.registration;
    const cell = sample?.cellular;
    const ims = cell?.ims;
    const paint = (message, tone = 'neutral') => {
      node.hidden = !message;
      node.textContent = message;
      node.dataset.tone = tone;
      $('dayVoice').textContent=message||'语音待确认';
      $('dayVoice').dataset.tone=tone;
    };
    if (!this.real || status !== 'ready') return paint('');
    if (['home-sms-only','roaming-sms-only'].includes(reg)) return paint('当前仅支持短信，普通语音呼叫不可用。','limited');
    if (!isRegistered(reg)) return paint((registrationLabels.get(reg) || '驻网待确认')+' · 暂时无法核实语音服务');
    const unknown = () => paint('IMS 状态暂不可读');
    if (sample?.available !== true || cell?.available !== true || !sample.boot_id ||
        cell.registration !== reg || !Number.isSafeInteger(ims?.sampled_at) || ims.sampled_at <= 0 ||
        !Number.isSafeInteger(sample.sample_unix_seconds) || sample.sample_unix_seconds < ims.sampled_at ||
        !Number.isSafeInteger(sample.sample_age_seconds) || sample.sample_age_seconds < 0) return unknown();
    // A new network envelope may still contain the previous SIM's IMS reading.
    const prior = this.priorLineSample;
    if (prior?.boot === sample.boot_id && ims.sampled_at <= prior.time) return unknown();
    const age = sample.sample_unix_seconds - ims.sampled_at + sample.sample_age_seconds;
    if (age >= 25) return unknown();
    const labels = new Map([['unregistered','IMS 未注册'],['registering','IMS 注册中'],['limited','IMS 注册受限'],['registered','IMS 已注册']]);
    const label = labels.get(ims.registration);
    if (!label) return unknown();
    const ready = ims.registration === 'registered' && ims.voice === 'available';
    const lte = ims.bearer === 'wwan' && radioGeneration(cell.access_technologies) === '4G';
    const voice = ready ? (lte ? 'VoLTE 可用' : 'IMS 语音可用') : ims.voice === 'limited'
      ? 'IMS 语音受限' : ims.voice === 'unavailable' ? 'IMS 语音不可用' : 'IMS 语音待确认';
    paint(label+' · '+voice,ready?'ready':'limited');
    this.imsExpiry = setTimeout(unknown,(25-age)*1000);
  }

  renderRegistration(radio) {
    const roaming = roamingStates.has(radio.registration);
    $('topbarOperatorLabel').textContent = roaming ? '漫游网络' : '运营商';
    this.registration = radio.registration;
    // The network read often follows the call read. Update only the idle badge.
    if (this.idleCallBadge) this.idleCallBadge.textContent = registrationLabels.get(this.registration) || '驻网待确认';
    const ready = this.line?.status === 'ready';
    const registered = ready && isRegistered(radio.registration);
    const label = ready ? registrationLabels.get(radio.registration) || '驻网待确认' :
      LINE[this.line?.status] || 'SIM 状态未知';
    for (const id of ['overviewRegistration','healthSim','simRegistration']) {
      const el = $(id);
      el.textContent = id === 'simRegistration' && !registrationLabels.has(radio.registration) ? '—' : label;
      el.classList.toggle('success',registered);
      el.classList.toggle('neutral',!registered);
    }
    const ims = ready && registered && this.line?.ims;
    const labelIMS = {volte:'VoLTE',vowifi:'VoWiFi',registering:'注册中',unregistered:'未注册',
      no_imsa:'设备未提供 IMS 接口',error:'检测异常',unavailable:'已注册，语音待确认',checking:'检测中'};
    const imsEl = $('simIms');
    if (imsEl) {
      const stamp = ims && ims.result !== 'checking' && Number.isFinite(ims.age_secs)
        ? ' · ' + new Date(Date.now()-ims.age_secs*1000).toLocaleTimeString() : '';
      imsEl.textContent = 'IMS · ' + (ims && labelIMS[ims.result] || (registered?'等待检测':'未驻网')) + stamp;
    }
    const note = $('simImsNote');
    if (note) {
      const hints = {
        volte:'已观察到 LTE 上的 IMS 语音服务，实际承载以通话记录为准。',
        vowifi:'已观察到无线局域网语音服务，实际承载以通话记录为准。',
        no_imsa:'未发现本次查询需要的 IMS 接口，无法由此判定运营商是否支持 VoLTE。',
        unregistered:roaming?'漫游中，IMS 尚未注册。请核对两地运营商的 VoLTE 漫游协议。':'IMS 尚未注册。请核对高清通话业务、网络覆盖及运营商支持。',
        unavailable:'IMS 已注册，尚未确认语音服务及承载。',
        error:'本次只读查询未完成，稍后刷新。'
      };
      const stages = ready && this.line?.boot_stages;
      const marks = [['sim','SIM 就绪'],['registered','驻网'],['ims','IMS 注册']].flatMap(([k,label]) =>
        stages && Number.isSafeInteger(stages[k]) && stages[k]>=0 ? [label+' +'+stages[k]+' 秒'] : []);
      note.textContent = [ims && Object.hasOwn(hints,ims.result) ? hints[ims.result] : '',
        marks.length ? '启动后首次观测 · '+marks.join(' / ') : ''].filter(Boolean).join(' ');
    }
    const smsOnly = ['home-sms-only','roaming-sms-only'].includes(radio.registration);
    $('phoneLineState').textContent = roaming && !smsOnly ? '漫游中 · 通话可能收费' :
      registered && !smsOnly ? 'SIM 已注册' : label;
  }

  renderDeviceLine(line) {
    $('topbarLineNumber').textContent = displayOwnNumber(line) || '号码未提供';
  }

  networkForLine(sample, previousRadio) {
    // Unlike Core radio readings, network-agent observations have no line
    // epoch. Never reuse the same snapshot after a swap, even on one carrier.
    if (sample?.available !== true) return sample;
    const {operator_code:operator,registration} = this.line?.radio || {};
    const prior = this.priorLineSample;
    const last = this.lastRadioSample, boot = sample.boot_id ?? '', time = sample.sample_unix_seconds;
    const stale = (prior && boot === prior.boot && (!Number.isSafeInteger(time) || time <= prior.time)) ||
      (last && boot === last.boot && Number.isSafeInteger(time) && time < last.time);
    // A cached snapshot may omit cellular fields. During a line refresh
    // also compare against the preceding line's registration and operator.
    const changed = radio => (operator && radio?.operator_code && operator !== radio.operator_code) ||
      (registration && radio?.registration && registration !== radio.registration);
    const mismatch = changed(sample.cellular) || changed(previousRadio);
    if (this.line?.status === 'ready' && !stale && !mismatch) return sample;
    if (!sample.sms_storage && !sample.cellular && !sample.mobile_data && !sample.usage && !sample.policy &&
        sample.rx_bytes_per_second == null && sample.tx_bytes_per_second == null &&
        Array.isArray(sample.devices) && !sample.devices.some(d=>d?.kind === 'cellular')) return sample;
    return {...sample,sms_storage:null,cellular:null,mobile_data:null,usage:null,policy:null,
      rx_bytes_per_second:null,tx_bytes_per_second:null,
      devices:Array.isArray(sample.devices) ? sample.devices.filter(d=>d?.kind !== 'cellular') : []};
  }

  renderDeviceNetwork(sample,basic) {
    sample = this.networkForLine(sample);
    const radio = currentRadio(this.line,sample);
    $('topbarOperator').textContent = radio.operator || '未知';
    this.renderRegistration(radio);
    this.renderVoiceStatus(sample);
    this.showSignalHistory(sample);
    const data = this.line?.status === 'ready' && sample?.available === true ? sample.mobile_data : null;
    const state = ordinaryDataStatus(this.line,sample,basic);
    this.updateMobileData?.(data,state,radio.registration);
    const generation = radioGeneration(radio.access_technologies);
    $('deviceTopbar').dataset.dataState = state;
    $('topbarDataLabel').textContent = generation ? `${generation} 数据` : '蜂窝数据';
    const [rx,tx] = state === 'on' ? [networkRate(sample.rx_bytes_per_second),networkRate(sample.tx_bytes_per_second)] : [null,null];
    const showRates = state === 'on' && (rx !== null || tx !== null);
    $('topbarDataState').textContent = state === 'off' ? '数据关闭' : state === 'on' ? '等待速率采样' : '状态未知';
    $('topbarDataState').hidden = showRates;
    $('topbarDataRates').hidden = !showRates;
    $('topbarDataRx').textContent = rate(rx);
    $('topbarDataTx').textContent = rate(tx);
  }

  applySignal(percent, stale = false) {
    const rounded = Number.isFinite(percent) && percent >= 0 && percent <= 100 ? Math.round(percent) : null;
    const gauge = $('.gauge-number strong'); if (gauge) gauge.textContent = rounded === null ? '—' : String(rounded);
    const unit = $('.gauge-number span'); if (unit) unit.hidden = rounded === null;
    const arc = $('.signal-card .gauge-value'); if (arc) {
      arc.style.strokeDasharray = rounded === null || stale ? '0 100' : `${rounded} 100`;
      arc.style.opacity = rounded && !stale ? '1' : '0';
    }
    const bars = $$('.signal-bars i');
    const active = rounded === null || rounded === 0 || stale ? 0 : Math.max(1, Math.round(rounded / 100 * bars.length));
    bars.forEach((bar, i) => bar.classList.toggle('on', i < active));
    const quality = stale ? (rounded === null ? '待更新' : '上次读数') :
      rounded === null ? '未知' : rounded >= 75 ? '优秀' : rounded >= 50 ? '良好' : rounded >= 25 ? '一般' : '较弱';
    const good = !stale && rounded !== null && rounded >= 50;
    for (const id of ['overviewQuality','simQuality']) {
      const pill = $(id);
      pill.textContent = quality;
      pill.classList.toggle('success',good);
      pill.classList.toggle('neutral',!good);
    }
  }

  renderWifiLink(link) {
    const connected = link?.connected === true, known = typeof link?.connected === 'boolean';
    $('overviewWifi').dataset.state = connected ? 'online' : known ? 'offline' : 'unknown';
    $('heroWifi').textContent = connected ? '已连接' : known ? '未连接' : '状态未确认';
    $('overviewWifiDetail').textContent = connected ?
      [text(link.interface,''),text(link.ipv4,'IPv4 未报告')].filter(Boolean).join(' · ') :
      known ? text(link?.interface,'当前无 Wi-Fi 链路') : '暂未读取到 Wi-Fi 状态';
    $('.network-primary h2').textContent = text(link?.interface, 'Wi-Fi');
    $('.network-primary p').textContent = connected ? `局域网 · ${text(link.ipv4, '地址未提供')}` : known ? '当前 Wi-Fi 未连接' : '等待设备报告 Wi-Fi 状态';
    const badge=$('.network-primary .pill');
    badge.textContent=connected?'已连接':known?'未连接':'状态未确认';
    badge.classList.toggle('success',connected);
    badge.classList.toggle('neutral',!connected);
    $('.connection-flow .flow-node:nth-child(3) small').textContent = connected ? text(link.ipv4, location.hostname) : location.hostname;
  }

  renderTraffic() {
    const {source,dual,available,previous} = this.traffic;
    const samples = this.traffic[source];
    const [rx,tx] = samples.at(-1);
    // Skip only leading gaps. A gap after the first reading separates runs.
    const measuredPair = pair => pair.some(n => n !== null);
    const first = samples.findIndex(measuredPair);
    const history = first === -1 ? [] : samples.slice(first);
    const link = source === 'wifi' ? 'Wi-Fi' : available ? '蜂窝' : '';
    $('trafficSources').hidden = !dual;
    for (const tab of $$('[data-traffic-source]')) {
      const active = tab.dataset.trafficSource === source;
      tab.setAttribute('aria-pressed',String(active));
      tab.classList.toggle('active',active);
    }
    $('trafficSource').hidden = dual || !link;
    $('trafficSource').textContent = link;
    const waiting = rx === null && tx === null;
    $('.chart-total strong').textContent = !waiting ? '' : previous ? '等待下一次 Wi-Fi 采样' :
      available ? '等待蜂窝采样' : '设备暂未提供网络监测';
    $('trafficReceive').textContent = $('networkReceiveRate').textContent = rate(rx);
    $('trafficSend').textContent = $('networkSendRate').textContent = rate(tx);
    $('networkReceiveLabel').textContent = source === 'wifi' ? 'Wi-Fi 接收' : link+'下载';
    $('networkSendLabel').textContent = source === 'wifi' ? 'Wi-Fi 发送' : link+'上传';
    $('#trafficChart svg').setAttribute('aria-label',(link || '网络')+'收发速率趋势，接收 '+rate(rx)+'，发送 '+rate(tx));
    const measured = history.flat().filter(value => value !== null);
    const max = Math.max(1,...measured);
    const count = history.filter(measuredPair).length;
    $('trafficCount').textContent = link && count ? link+' · '+count+' 次读数' : '本次会话收发速率';
    const bounds={width:700,top:10,bottom:158,min:0,max};
    let trend = false;
    $$('.traffic-chart .chart-y span').forEach((axis,index)=>{
      axis.textContent=index===4?'0':measured.length?rate(max*(4-index)/4):'—';
    });
    for (const [index,line,area,barSeries] of [[0,'lineCell','areaCell','networkReceiveBars'],[1,'lineWifi','areaWifi','networkSendBars']]) {
      const series=history.map(pair=>pair[index]);
      if (drawSeries(line,area,series,bounds)) trend = true;
      const recent=series.slice(-8);
      const values=[...Array(8-recent.length).fill(null),...recent];
      [...$(barSeries).children].forEach((bar,i)=>{
        const value=values[i];
        bar.style.setProperty('--sample-height',value>0?Math.max(4,100*value/max)+'%':'0%');
      });
    }
    $('trafficChart').hidden = waiting || !trend;
    if (!trend && !waiting) $('.chart-total strong').textContent = '正在采样，稍后显示趋势';
  }

  renderNetwork(sample,radioBasic) {
    sample = this.networkForLine(sample);
    this.network = sample;
    const basic = this.activePage === 'network' ? radioBasic : null;
    renderNetworkLinks(sample,basic);
    this.renderNetworkTestLinks(sample);
    void this.networkPolicy.observe(sample);
    const state = this.renderCellular(sample,radioBasic);
    const showTraffic = this.line?.status === 'ready' && state !== 'off';
    this.traffic.append(showTraffic ? sample : {available:false,wifi_counters:sample.wifi_counters});
    this.renderTraffic();
    const detailed = sample.available===true;
    const devices = detailed ? sample.devices : basic?.schema === 1 ? basic.devices : null;
    const linksKnown = Array.isArray(devices);
    const links = linksKnown ? devices.filter(Boolean) : [];
    const online = d => d.state===100 || String(d.state).startsWith('100 ');
    const wifi = links.find(d => d.kind==='wifi' && online(d)) || links.find(d => d.kind==='wifi');
    const addresses = wifi?.ipv4 || wifi?.local_ipv4;
    this.renderWifiLink(wifi ? {connected:online(wifi),interface:wifi.interface,
      ipv4:Array.isArray(addresses) ? String(addresses[0] || '').split('/')[0] : ''} :
      linksKnown ? {connected:false} : this.systemPrev?.wifi);
    this.renderCellularUsage(sample);
  }

  resetCellularTraffic(sample) {
    this.renderCellularUsage(sample);
    this.traffic.cellular = [[null,null]];
    this.traffic.lastCellularAt = null;
    this.traffic.available = false;
    this.renderTraffic();
    $('networkTestCellular').checked = false;
    this.renderNetworkTestLinks(sample);
  }

  renderCellularUsage(sample) {
    const detailed = sample?.available === true;
    const usage = sample?.usage || {}, policy = sample?.policy || {};
    const total = detailed && finite(usage.total_bytes)!==null && usage.total_bytes>=0 ? usage.total_bytes : null;
    const limit = detailed && policy.enabled===true && finite(policy.limit_bytes)>0 ? policy.limit_bytes : null;
    const metric = $('#page-overview .metric-card:nth-child(3)');
    metric.querySelector('.metric-bottom strong').textContent = total===null ? '—' : bytes(total);
    metric.querySelector('.metric-bottom>span').textContent = limit ? '/ '+bytes(limit) : detailed && policy.enabled===false ? '未设限额' : '限额未知';
    metric.querySelector('.metric-change').textContent = !detailed ? '暂无监测' : usage.uncertain ? '计量不完整' : '本周期';
    metric.querySelector('.mini-progress').hidden = !limit || total===null;
    metric.querySelector('.mini-progress i').style.width = (limit && total!==null ? Math.min(100,total/limit*100) : 0)+'%';
    const summary = $('.usage-summary');
    summary.querySelector('strong').textContent = total === null ? '—' : bytes(total);
    summary.querySelector(':scope > span').textContent = limit === null ? '—' : `/ ${bytes(limit)}`;
    $('.network-side .progress-track i').style.width = `${limit && total !== null ? Math.min(100, total / limit * 100) : 0}%`;
  }

  bindSimPin() {
    const on = (id, fn) => $(id).addEventListener('click', fn);
    on('sim-pin-refresh', () => void this.readSimPin());
    on('sim-number-edit', () => this.openSimAction('number'));
    on('sim-pin-change', () => this.openSimAction('change'));
    on('sim-pin-protect', () => this.openSimAction(this.simPinStatus?.protection ? 'off' : 'on'));
    on('sim-pin-auto-toggle', () => this.openSimAction(this.simPinStatus?.auto === 'on' ? 'forget' : 'save'));
    on('sim-pin-forget', () => this.openSimAction('forget'));
    on('sim-pin-cancel', () => this.closeSimAction());
    $('sim-pin-form').addEventListener('submit', event => {
      event.preventDefault();
      void this.submitSimPin();
    });
  }

  closeSimAction() {
    this.simAction = null;
    $('sim-pin-form').hidden = true;
    for (const id of ['sim-number','sim-pin-input','sim-pin-new','sim-pin-repeat']) $(id).value = '';
  }

  clearSimPin() {
    this.simPinRead = (this.simPinRead || 0) + 1;
    this.simPinStatus = null;
    this.closeSimAction();
    $('sim-number-text').textContent = '';
    $('sim-pin-feedback').textContent = '';
    $('sim-pin-card').hidden = true;
  }

  paintSimPin() {
    const data = this.simPinStatus || {};
    const ready = data.state === 'unlocked';
    const busy = Boolean(this.simPinBusy);
    const pin = data.state === 'pin', puk = data.state === 'puk';
    const tries = puk ? data.puk_retries : data.retries;
    const attempts = Number.isInteger(tries) ? '剩余 ' + tries + ' 次' : '次数未知';
    const canTry = Number.isInteger(tries) && tries > 0 && !!data.ticket;
    const lock = data.protection;
    $('sim-pin-card').hidden = false;
    $('sim-pin-refresh').disabled = busy;
    $('sim-pin-state').textContent = ({unlocked:'已解锁',pin:'需要 PIN',puk:'需要 PUK',absent:'未插卡'})[data.state] || '状态待确认';
    $('sim-number-text').textContent = (displayOwnNumber(this.line) || '未提供') + (this.line?.own_number_manual ? ' · 手动' : '');
    $('sim-number-edit').hidden = !this.line?.own_number_editable;
    $('sim-number-edit').textContent = this.line?.own_number_manual ? '编辑' : '填写';
    $('sim-number-edit').disabled = busy;
    $('sim-pin-lock').textContent = pin || puk ? attempts : lock === true ? '已开启 · ' + attempts : lock === false ? '已关闭' : '暂不可用';
    $('sim-pin-auto').textContent = ({paused:'已暂停，请清除旧记录',damaged:'保存的记录已损坏，请清除',other_sim:'已为其他卡保存',on:'已开启 · 每次开机最多一次',
      off:data.can_save ? '已关闭' : '需开启 PIN 保护并识别卡片'})[data.auto] || '暂不可用';
    $('sim-pin-change').hidden = !ready || lock !== true;
    $('sim-pin-change').disabled = busy || !canTry;
    const toggle = (id, on, available) => {
      const el = $(id);
      el.classList.toggle('on',on);
      el.setAttribute('aria-checked',String(on));
      el.disabled = busy || !available;
    };
    toggle('sim-pin-protect', lock === true || pin || puk, ready && canTry && typeof lock === 'boolean');
    toggle('sim-pin-auto-toggle',data.auto === 'on',data.ticket && (data.auto === 'on' || (data.auto === 'off' && data.can_save)));
    $('sim-pin-forget').hidden = !['paused','other_sim','damaged'].includes(data.auto);
    $('sim-pin-auto-toggle').hidden = !$('sim-pin-forget').hidden;
    $('sim-pin-forget').disabled = busy || !data.ticket;
    $('sim-pin-submit').disabled = busy;
    if ((pin || puk) && !canTry) $('sim-pin-feedback').textContent = tries === 0 ? '可用次数已耗尽，请联系运营商。' : '无法确认剩余次数，请刷新状态后再试。';
  }

  openSimAction(action) {
    if (this.simPinBusy || !this.real) return;
    this.closeSimAction();
    const data = this.simPinStatus || {};
    const warn = '输入错误会扣减次数。更改保护或密码前会先清除本卡的自动解锁记录。';
    const [title, hint, fields] = {
      number:['保存号码','仅作本机显示，换卡后不会沿用。留空保存可清除。',['sim-number']],
      unlock:['解锁 SIM','输入 4–8 位 PIN，输入错误会扣减次数。',['sim-pin-input']],
      puk:['用 PUK 解锁','输入运营商提供的 8 位 PUK，设置 4–8 位新 PIN。次数耗尽将永久锁卡。旧自动解锁记录将清除。',['sim-pin-input','sim-pin-new','sim-pin-repeat']],
      change:['修改 PIN','新 PIN 需为 4–8 位数字。'+warn,['sim-pin-input','sim-pin-new','sim-pin-repeat']],
      on:['开启 PIN 保护', '以后每次开机都需要 PIN。'+warn,['sim-pin-input']],
      off:['关闭 PIN 保护', '关闭后，换到其他设备也不需要 PIN。'+warn,['sim-pin-input']],
      save:['开启自动解锁','仅保存在这台设备，保存时不验证 PIN。开机时只对匹配的卡尝试一次，错误会扣减次数。',['sim-pin-input','sim-pin-repeat']],
      forget:['清除自动解锁记录','清除本机保存的 PIN，SIM 卡的 PIN 保护不变。',[]]
    }[action];
    this.simAction = {action, line:this.line?.line, ticket:data.ticket, title};
    $('sim-pin-feedback').textContent = '';
    $('sim-code-label').textContent = action === 'puk' ? 'PUK' : '当前 PIN';
    $('sim-confirm-label').textContent = action === 'save' ? '再次输入 PIN' : '再次输入新 PIN';
    $('sim-action-title').textContent = title;
    $('sim-action-hint').textContent = hint;
    $('sim-pin-submit').textContent = title;
    for (const id of ['sim-number','sim-pin-input','sim-pin-new','sim-pin-repeat']) {
      const input = $(id);
      input.disabled = !fields.includes(id);
      input.parentElement.hidden = input.disabled;
    }
    if (action === 'number') $('sim-number').value = this.line?.own_number_manual ? this.line.own_number : '';
    $('sim-pin-form').hidden = false;
    $('sim-pin-cancel').hidden = ['unlock','puk'].includes(action);
    $(fields[0] || 'sim-pin-submit').focus();
  }

  async readSimPin(keepFeedback = false) {
    if (!this.real || this.simPinBusy) return;
    this.closeSimAction();
    if (!keepFeedback) $('sim-pin-feedback').textContent = '';
    const epoch = this.viewEpoch;
    const read = this.simPinRead = (this.simPinRead || 0) + 1;
    this.simPinStatus = null;
    this.paintSimPin();
    let result;
    try { result = await this.api.auth({op:'sim_pin_status'},14000); } catch {}
    if (!this.current(epoch) || read !== this.simPinRead) return;
    this.simPinStatus = result?.state ? result : null;
    this.paintSimPin();
    const action = result?.state === 'pin' ? 'unlock' : result?.state === 'puk' ? 'puk' : null;
    if (action && result.ticket && (action === 'puk' ? result.puk_retries : result.retries) > 0) {
      const previous = $('sim-pin-feedback').textContent;
      this.openSimAction(action);
      $('sim-pin-feedback').textContent = previous;
    }
  }

  async submitSimPin() {
    if (!this.real || this.simPinBusy || !this.simAction) return;
    const {action,line,ticket,title} = this.simAction;
    const data = this.simPinStatus || {};
    const feedback = text => { $('sim-pin-feedback').textContent = text; };
    const pin = $('sim-pin-input').value, next = $('sim-pin-new').value;
    const valid = s => /^[0-9]{4,8}$/.test(s);
    let request;
    if (action === 'number') {
      const number = $('sim-number').value.replace(/\s/g,'');
      if (!this.line?.own_number_editable || line !== this.line.line) return feedback('请刷新后再填写');
      if (number && !/^\+?[0-9]{3,15}$/.test(number)) return feedback('请输入 3–15 位数字，可带国际区号和空格');
      request = {op:'set_own_number',line,number:number || null};
    } else {
      if (!ticket || ticket !== data.ticket) return feedback('请先刷新 SIM 状态');
      if (action === 'puk' && !/^[0-9]{8}$/.test(pin)) return feedback('请输入 8 位数字 PUK');
      if (!['forget','puk'].includes(action) && !valid(pin)) return feedback('请输入 4–8 位数字 PIN');
      if (['puk','change'].includes(action) && !valid(next)) return feedback('新 PIN 应为 4–8 位数字');
      if (action === 'change' && next === pin) return feedback('新旧 PIN 不能相同');
      if (['puk','change','save'].includes(action) && $('sim-pin-repeat').value !== (action === 'save' ? pin : next)) return feedback('两次 PIN 输入不一致');
      const tries = action === 'puk' ? data.puk_retries : data.retries;
      if (!['save','forget'].includes(action) && !(Number.isInteger(tries) && tries > 0)) return feedback('请先核对剩余次数');
      if (!['save','forget'].includes(action) && !window.confirm(tries===1
        ? title+'？这是最后 1 次机会。'+(action==='puk'?'再输错将永久锁卡，建议先向运营商核对 PUK。':'再输错将锁定 SIM，需要运营商提供的 PUK 才能解锁。')
        : title+'？剩余 '+tries+' 次机会。'+(action==='puk'?'PUK 耗尽会永久锁卡。':'输入错误将扣减次数。'))) return;
      if (action === 'puk') request = {op:'unblock_sim_pin',ticket,puk:pin,new_pin:next};
      else if (action === 'change') request = {op:'change_sim_pin',ticket,pin,new_pin:next};
      else if (action === 'unlock') request = {op:'unlock_sim_pin',ticket,pin};
      else if (['off','on'].includes(action)) request = {op:'set_sim_pin_protection',ticket,pin,enabled:action==='on'};
      else request = {op:'set_sim_pin_auto',ticket,pin:action==='save'?pin:null};
    }
    const epoch = this.viewEpoch, read = this.simPinRead;
    this.closeSimAction();
    feedback('正在提交…');
    this.simPinBusy = true;
    this.paintSimPin();
    let result, refused;
    try { result = await this.api.auth(request,14000); } catch (error) { refused = error?.coreCode; }
    this.simPinBusy = false;
    if (!this.current(epoch)) return;
    if (read !== this.simPinRead) {
      if (this.activePage === 'sim') void this.readSimPin();
      return;
    }
    const message = result?.ok ? '已完成 · '+title : ({
      code_refused:'SIM 卡拒绝了输入的密码，本次未生效。',
      sim_state_changed:'SIM 状态已变化，本次没有提交，请核对后重试。'
    })[refused] || '未确认成功，请核对状态和剩余次数，不会自动重试。';
    feedback(message);
    await this.readSimPin(true);
    if (refused === 'code_refused' && this.current(epoch) && $('sim-pin-feedback').textContent === message) {
      const {state,retries,puk_retries} = this.simPinStatus || {};
      const left = state === 'puk' ? puk_retries : retries;
      if (Number.isInteger(left)) feedback(message+(state === 'puk' && action !== 'puk' ? 'PIN 次数已用完，需要 PUK，' : '')+'剩余 '+left+' 次。');
    }
    if (result?.ok) void this.refreshStatus(true);
  }

  currentLineCacheKey(line = this.line) {
    if (line?.status !== 'ready' || !Number.isSafeInteger(line.line) || line.line <= 0) return null;
    return `${line.line ?? ''}|${line.line_epoch ?? ''}|${line.sim_tag ?? ''}`;
  }

  cachedSignal(radio) {
    const last = this.lastSignalCache;
    const registered = isRegistered(radio?.registration);
    if (!last) return null;
    const age = Date.now() - last.at;
    if (last.lineKey !== this.currentLineCacheKey() ||
        !last.operator || last.operator !== radio?.operator_code ||
        !registered || last.registration !== radio.registration || age < 0 || age > 60_000) {
      this.lastSignalCache = null;
      return null;
    }
    return last.percent;
  }

  renderRadioIndicators(radio, observedAt = Date.now()) {
    const lineKey = this.currentLineCacheKey();
    if (!lineKey || (this.lastSignalCache && this.lastSignalCache.lineKey !== lineKey)) {
      this.lastSignalCache = null;
    }
    const signal = validSignalPercent(radio.signal_percent);
    const stale = radio.signal_recent === false;
    // A modem-provided previous value supersedes an older local fallback,
    // but must never renew the fresh sample's lifetime.
    if (stale && signal !== null && this.lastSignalCache) {
      this.lastSignalCache.percent = signal;
    }
    const {registration: state, operator_code: operator} = radio;
    if (lineKey && operator && isRegistered(state) && signal !== null && !stale) {
      this.lastSignalCache = { lineKey, operator, registration: state, percent: signal, at: observedAt };
    }
    $('simReg').textContent = registrationLabels.get(radio.registration) || text(radio.registration);
    $('simPercent').textContent = signal === null ? (stale ? '待更新' : '—') :
      stale ? `上次读数 ${Math.round(signal)}%` : `${Math.round(signal)}%`;
    this.applySignal(signal, stale);
    return { signal, stale };
  }

  renderRadioSummary(sample,state,reused) {
    const radio = this.line?.radio;
    const registered = isRegistered(radio?.registration);
    const monitor = sample?.cellular;
    // Core may omit radio after 15s while a previously accepted monitor
    // snapshot is still available. Only carry a matching, bounded reading
    // across that gap. Keep this fallback out of mobile-data decisions.
    const fallback = !radio && reused && sample?.available === true && monitor?.available === true &&
      Number.isSafeInteger(sample.sample_unix_seconds);
    const cached = this.cachedSignal(radio || monitor);
    const age = Date.now() - this.lastRadioAt;
    const sameNetwork = registered && radio.operator_code && monitor?.operator_code === radio.operator_code &&
      radio.registration === monitor.registration;
    const sameStamp = !!this.lastRadioSample && this.lastRadioSample.boot === (sample?.boot_id ?? '') &&
      this.lastRadioSample.time === sample?.sample_unix_seconds;
    const recent = age >= 0 && age <= 15_000;
    const live = sameStamp && recent &&
      (!reused || (cached !== null && (fallback || sameNetwork)));
    const lte = (!radio || sameNetwork) ? servingLtePercent(sample) : null;
    const previousOnly = monitor && lte === null && monitor.signal_recent !== true &&
      validSignalPercent(monitor.signal_percent) !== null && age >= 0 && age <= 60_000 &&
      monitor.operator_code && isRegistered(monitor.registration);
    const keepLive = live && monitor?.signal_recent === true && cached === monitor.signal_percent;
    if (radio?.registration && !registered) sample = null;
    else if (!reused && sameStamp && !recent && monitor?.signal_recent === true) {
      sample = {...sample,cellular:{...monitor,signal_recent:false}};
    } else if (reused && previousOnly && (fallback || sameNetwork)) {
      sample = {...sample,cellular:{...monitor,signal_recent:false}};
    } else if (fallback && cached !== null && !keepLive) {
      sample = {...sample,cellular:{...monitor,signal_percent:cached,signal_recent:false}};
    } else if (reused && monitor && !keepLive) {
      sample = sameNetwork ? {...sample,cellular:{...monitor,signal_percent:null,signal_recent:null}} : null;
    }
    const c = currentRadio(this.line,sample,cached);
    const useCell = live && lte !== null && (!reused || cached === lte);
    if (useCell) {
      c.signal_percent = lte;
      c.signal_recent = true;
    }
    const fromMonitor = useCell || (validSignalPercent(radio?.signal_percent) === null && c.signal_recent === true);
    const observedAt = fromMonitor && sameStamp ? this.lastRadioAt : Date.now();
    const tech = networkTechnology(c);
    const { signal, stale } = this.renderRadioIndicators(c, observedAt);
    this.renderRegistration(c);
    if (!sample?.cellular?.ims || !isRegistered(c.registration)) this.renderVoiceStatus(null);
    $('topbarOperator').textContent = c.operator || '未知';
    this.renderOverviewCell(state,c,tech,signal,stale);
    $('flowRadio').textContent = tech.split(' / ')[0] || '—';
    $('.connection-flow .flow-node:last-child strong').textContent = text(c.operator,'运营商');
    $('.signal-meta>div:nth-child(2) span').textContent = roamingStates.has(c.registration) ? '漫游网络' : '运营商';
    $('.signal-meta>div:nth-child(2) strong').textContent = text(c.operator, '未知');
    $('.signal-meta>div:first-child strong').textContent = tech || '—';
    $('simOperator').textContent = text(c.operator);
    $('simTech').textContent = tech || '—';
    return c;
  }

  renderSimCapacity(sample) {
    const meter = $('simCapacityBar');
    if (!meter) return;
    const ready = this.real && this.line?.status === 'ready';
    const storage = ready && sample?.available === true ? sample.sms_storage : null;
    const used = storage?.used_slots, total = storage?.total_slots;
    const valid = Number.isInteger(used) && Number.isInteger(total) && used>=0 && used<=total && total>0 && total<=254;
    const level = !valid ? 'unknown' : used===total ? 'full' : used>45 || used/total>=.8 || total-used<=3 ? 'warning' : 'ok';
    $('simCapacity').dataset.level = level;
    $('simCapacityCount').textContent = valid ? used+' / '+total+' 个槽位' : '—';
    meter.hidden = !valid;
    if (valid) { meter.max=total; meter.value=used; } else meter.removeAttribute('value');
    const pending = ready && sample?.available === true && sample.sms_storage_pending === true;
    const hint = pending ? '正在更新容量…' : !valid ? (ready ? '等待容量采样' : 'SIM 卡未就绪') : used===total ? '卡内短信已满，请及时核对' :
      '剩余 '+(total-used)+' 个槽位'+(level==='warning'?' · 容量紧张':'');
    if ($('simCapacityHint').textContent!==hint) $('simCapacityHint').textContent=hint;
    const warn=$('simCapacityAlert');
    warn.hidden=!['warning','full'].includes(level);
    warn.textContent=warn.hidden?'':'SIM 卡短信 · '+hint+'。长短信可能占用多个槽位。';
    for (const id of ['openSimSms','openSimContacts','homeSimSms']) $(id).disabled=!ready || !this.line?.sim_records;
  }

  closeSimRecords() {
    this.simOp=(this.simOp||0)+1;
    const dialog=$('simRecords');
    if (dialog?.open) dialog.close();
    $('simRecordList')?.replaceChildren();
    $('simRecordNav')?.replaceChildren();
    if ($('simRecordNote')) $('simRecordNote').textContent='';
  }

  openSimRecords(contacts) {
    if (!this.real || this.line?.status!=='ready' || !this.line.sim_records) return;
    const line=this.line.line, epoch=this.viewEpoch;
    const modal=$('simRecords'), list=$('simRecordList'), nav=$('simRecordNav'), note=$('simRecordNote');
    const make=(tag,content,cls='')=>{
      const e=document.createElement(tag); e.textContent=content; e.className=cls; return e;
    };
    const button=(label,fn,kind='secondary')=>{
      const e=make('button',label,'button '+kind); e.type='button'; e.addEventListener('click',fn); return e;
    };
    this.closeSimRecords();
    const op=this.simOp;
    const live=()=>op===this.simOp && this.current(epoch) && this.line?.line===line && modal.open;
    const rpc=request=>this.api.auth({op:'sim_records',line,contacts,request},14000);
    $('simRecordsTitle').textContent=contacts?'SIM 卡通讯录':'SIM 卡短信';
    $('simRecordsHelp').textContent=contacts?'直接管理卡内基础联系人。扩展记录受保护。':'转发成功满 7 天后清理原件。SIM 占用达到 90% 或超过 45 个槽位时，可提前清理已核实转发成功的卡内短信，每批最多 20 条。本机收件箱不受影响。';
    modal.showModal();
    let offset=0, busy=false, slots=false;
    const previous=[];
    const normalHelp=$('simRecordsHelp').textContent;
    const load=async (message='')=>{
      if (!live() || busy) return;
      busy=true;
      list.replaceChildren(); nav.replaceChildren(); note.textContent='正在读取 SIM 卡…';
      let result;
      $('simRecordsHelp').textContent=slots?'每个槽位只放一段短信。常规列表里能找到的短信，请返回按整条删除。未读、草稿和格式未知的槽位受保护。':normalHelp;
      try { result=await rpc({action:slots?'slots':'list',offset}); } catch {}
      busy=false;
      if (!live()) return;
      if (!contacts) nav.append(button(slots?'返回短信列表':'按槽位查看',()=>{
        slots=!slots; offset=0; previous.length=0; void load();
      },'primary'));
      nav.append(button('刷新',()=>load()));
      if (previous.length) nav.append(button('上一页',()=>{offset=previous.pop();load();}));
      if (!Array.isArray(result?.rows)) {
        note.textContent=message+'暂时无法读取，请检查 SIM 卡状态、管理员权限和固件支持。';return;
      }
      const next=Number.isInteger(result.next) && result.next>offset ? result.next : null;
      if (next!==null) nav.append(button('下一页',()=>{previous.push(offset);offset=next;load();}));
      const source=slots?'槽位 '+result.first+'–'+result.last+' / '+result.total:contacts?'基础联系人 · '+result.total+' 个槽位':result.storage===2?'新短信优先存入棒子':result.storage===1?'当前新短信存入 SIM 卡':'新短信存储位置待确认';
      note.textContent=message+source+(slots?' · 本页占用 '+result.rows.length+' 个': ' · 本页 '+result.rows.length+' 条');
      if (!result.rows.length) list.append(make('p',slots?'本页槽位均空闲。':next!==null?'本页没有记录，可继续查看下一页。':offset?'本页没有记录。':contacts?'SIM 卡内暂无记录。':'系统未列出卡内短信。如首页仍有占用，请按槽位查看旧短信和分段。','sim-empty'));
      for (const row of result.rows) {
        const entry=make('article','','sim-entry');
        if (row.unsupported) { entry.append(make('strong','槽位 '+row.index+(slots?' · 已占用，受保护':' · 暂不支持此记录格式'))); list.append(entry);continue; }
        entry.append(make('strong',contacts?(row.text||'未命名'):(row.number||'未知号码')),
          make('small',slots?'槽位 '+row.index+' · '+(row.part||'单条')+' · '+row.timestamp:contacts?'槽位 '+row.index:(row.draft?'未发送草稿':row.sent?'已发送':'已接收')+' '+(row.timestamp||'')),
          make('p',contacts?row.number:row.binary?'二进制短信':row.text));
        if (slots && (row.indexed || row.protected || !row.revision)) {
          entry.append(make('small',row.indexed?'已在短信列表，请返回按整条删除。':'暂时无法核对，仅供查看。'));list.append(entry);continue;
        }
        const actions=make('div','','sim-actions');
        if (!slots && !row.binary) actions.append(button(contacts||row.draft?'编辑':'编辑为草稿',()=>review(row,false)));
        actions.append(button(slots?'删除此槽位':'删除',()=>review(row,true),'secondary sim-remove'));
        entry.append(actions);list.append(entry);
      }
    };
    const review=(row,remove)=>{
      if (!live() || busy) return;
      list.replaceChildren(); nav.replaceChildren();
      const copy=!contacts && !row.draft;
      note.textContent=slots?'只删除槽位 '+row.index+'。'+(row.part?row.part+'，删除后整条短信可能无法拼接。':'')+'操作不可恢复。':remove?'删除后无法从 SIM 卡恢复。本机历史不受影响。':contacts?'修改将写入当前 SIM 卡。姓名长度受卡片限制。':copy?'另存为卡内草稿，保留原短信。不会发送。':'先保存新草稿并校验，再移除旧草稿。不会发送。';
      const number=make('input',''), text=make(contacts?'input':'textarea','');
      number.value=row.number||''; number.type='tel'; number.maxLength=21;
      text.value=row.text||'';text.maxLength=contacts?60:1600;
      if (remove) list.append(make('strong',row.number),make('p',row.text));
      else {
        for (const [name,field] of [['号码',number],[contacts?'姓名':'草稿内容',text]]) {
          const label=make('label',name,'field-label');field.autocomplete='off';label.append(field);list.append(label);
        }
      }
      const submit=async()=>{
        if (!live() || busy) return;
        const request={action:slots?'delete_slot':remove?'delete':'edit',index:row.index,revision:row.revision};
        if (!remove) {
          if (!/^\+?\d{1,20}$/.test(number.value.trim()) || (!contacts && !text.value.trim()) || new TextEncoder().encode(text.value).length>(contacts?120:1600)) {
            note.textContent='请检查号码、内容和长度。号码可带 +，最多 20 位数字。';return;
          }
          request.number=number.value.trim();request.text=text.value;
        }
        busy=true;nav.replaceChildren();list.replaceChildren();note.textContent='正在核对卡片并写入…';
        let result;
        try { result=await rpc(request); } catch {}
        busy=false;if (!live()) return;
        if (!contacts) {
          this.renderSimCapacity({available:true,sms_storage_pending:true});
          void this.refreshStatus(true);
        }
        if (result?.ok===true || result?.saved_copy===true) {
          await load((remove?'已删除':result.saved_copy?'已另存为草稿':'已保存')+'。');return;
        }
        note.textContent='写入未确认。请先刷新核对，检查空间、记录长度或卡片是否变化。不会自动重试。';
        nav.append(button('刷新核对',()=>load()));
      };
      nav.append(button('取消',()=>load()),button(slots?'确认删除槽位 '+row.index:remove?'确认删除':contacts?'确认保存':'保存草稿',submit,remove?'secondary sim-remove':'primary'));
    };
    void load();
  }

  renderCellular(sample,basic) {
    this.renderSimCapacity(sample);
    const state = ordinaryDataStatus(this.line,sample,basic);
    this.cellularDataState = state;
    const time = sample?.sample_unix_seconds, boot = sample?.boot_id ?? '';
    const prior = this.lastRadioSample;
    const stamped = sample?.available === true && Number.isSafeInteger(time);
    const reused = stamped && prior?.boot === boot && prior.time === time;
    const age = sample?.sample_age_seconds;
    const observedAt = Date.now() - (Number.isSafeInteger(age) && age >= 0 ? age * 1000 : 0);
    if (reused) {
      // An older device-reported age can only shorten the local window.
      this.lastRadioAt = Math.min(this.lastRadioAt, observedAt);
    } else if (stamped && (!prior || prior.boot !== boot || time > prior.time)) {
      if (prior && prior.boot !== boot) this.lastSignalCache = null;
      this.lastRadioSample = {boot,time};
      this.lastRadioAt = observedAt;
    }
    const c = this.renderRadioSummary(sample,state,reused);
    const cell = c.serving_cell?.available === false ? {} : c.serving_cell || {};
    const frequencies=servingFrequencies(cell);
    const values = { simDownlink:frequencies.downlink??'—',simUplink:frequencies.uplink??'—',simBandwidth:frequencies.bandwidth??'—',simRsrp:finite(cell.rsrp) === null ? '—' : `${cell.rsrp} dBm`, simRsrq:finite(cell.rsrq) === null ? '—' : `${cell.rsrq} dB`, simSinr:finite(cell.sinr) === null ? '—' : `${cell.sinr} dB`, simBand:Number.isInteger(cell.channel_derived?.band) ? `Band ${cell.channel_derived.band}` : '—', simEarfcn:Number.isInteger(cell.earfcn) ? String(cell.earfcn) : '—', simPci:cell.physical_cell_id == null ? '—' : String(cell.physical_cell_id), simCell:/^[0-9a-f]+$/i.test(String(cell.cell_id ?? '')) ? `0x${cell.cell_id}` : '—', simTac:/^[0-9a-f]+$/i.test(String(cell.tracking_area_code ?? '')) ? `0x${cell.tracking_area_code}` : '—', simModem:text(c.state), simPlmn:text(c.operator_code), simBands:(Array.isArray(c.configured_bands) && c.configured_bands.join(', ')) || '—', simData:state === 'on' ? '已连接' : state === 'off' ? '未连接' : '状态未确认' };
    Object.entries(values).forEach(([id, value]) => { if ($(id)) $(id).textContent = value; });
    const modem = $('cellularStatus');
    modem.textContent = values.simData;
    modem.classList.toggle('success',state === 'on');
    modem.classList.toggle('neutral',state !== 'on');
    return state;
  }

  renderOverviewCell(state,cell,technology,signal,stale=false) {
    const link = state === 'on', linksKnown = state !== 'unknown';
    const simState = this.line?.status;
    const noSim = simState === 'absent', locked = simState === 'locked';
    $('overviewCell').dataset.state = noSim || locked ? 'offline' : link ? 'online' : linksKnown ? 'offline' : 'unknown';
    $('overviewCellState').textContent = noSim || locked ? LINE[simState] :
      link ? '已连接' : linksKnown ? '未连接' : '状态未确认';
    const registration = registrationLabels.get(cell.registration);
    const signalText = stale ? (signal === null ? '信号待更新' : '上次信号 '+Math.round(signal)+'%') :
      (signal === null ? '' : '信号 '+Math.round(signal)+'%');
    const operator = [text(cell.operator,''),technology,registration,signalText].filter(Boolean).join(' · ');
    $('overviewCellDetail').textContent = noSim || locked ? '查看 SIM 与调制解调器' :
      operator || (linksKnown ? '查看调制解调器' : '蜂窝链路尚未核对');
  }

  mapMessage(m) {
    const preview=text(m.display?.preview,m.binary===true?'二进制短信':'（正文为空）'), time=smsTime(m.display?.timestamp);
    return {id:m.id,from:text(m.display?.sender,'未知发件人'),preview,body:preview,time:time.short,date:time.full,
      code:otpOf(preview),read:this.smsRead.has(m.id)||m.read===true?true:m.read===false?false:null,color:'green',real:true};
  }
  callNumberKey(id, line = null) {
    const resolved = Number.isSafeInteger(line) ? line : (Number.isSafeInteger(this.line?.line) ? this.line.line : 'unknown');
    return `${resolved}:${id}`;
  }
  callNumberScope() {
    const line = this.line;
    const linePart = line
      ? `${line.status ?? ''}|${Number.isSafeInteger(line.line) ? line.line : ''}|${this.currentLineCacheKey(line) ?? ''}`
      : 'none';
    return {
      linePart,
      scope: `${this.viewEpoch ?? 0}|${this.callNumberAuthEpoch ?? 0}|${linePart}`,
    };
  }
  resetCallNumberState({ clearCache = false, bumpAuth = false } = {}) {
    this.callNumberGeneration = (this.callNumberGeneration || 0) + 1;
    if (bumpAuth) {
      this.callNumberAuthEpoch = (this.callNumberAuthEpoch || 0) + 1;
      if (this.callDetailId) this.closeCallDetail();
    }
    this.callNumberHydrating = false;
    this.callNumberHydrateAgain = false;
    this.callNumberDenied = false;
    this.callNumberDeniedScope = null;
    this.callNumberActiveScope = null;
    this.callNumberActiveLinePart = null;
    this.callNumberChecked?.clear();
    this.callNumberRetryAfter?.clear();
    if (clearCache) this.callNumbers?.clear();
  }
  mapCall(c) {
    const view=callView(c);
    const line=Number.isSafeInteger(c?.line) ? c.line : null;
    const cached=view.number==='号码未知'?this.callNumbers?.get(this.callNumberKey(view.id, line)):null;
    return {id:view.id,line,kind:view.kind,missed:c.missed===true,connected_at:c.connected_at,ended_at:c.ended_at,
      number:cached || view.number,label:c.missed===true?'未接来电 · '+(c.read?'已读':'未读'):view.label,ended:view.ended,live:view.live};
  }
  async lookupCallNumbers(batch, realm, active, scope) {
    const token=this.api.token;
    const records=batch.map(({id,line})=>({id,line}));
    const valid=()=>active() && this.activePage==='phone' && this.callNumberRealm===realm && !this.callNumberDenied;
    try {
      const result=await this.api.auth({op:'call_numbers',db_epoch:realm,records});
      if (!valid()) return;
      if (this.api.token!==token) { this.callNumberHydrateAgain=true; return; }
      const items=result?.records;
      // Validate every pair before touching any row, including the line and
      // the position. A partial or mixed reply must never assign a name.
      if (result?.db_epoch!==realm || !Array.isArray(items) || items.length!==records.length ||
          items.some((item,i)=>item?.id!==records[i].id || item.line!==records[i].line ||
            typeof item.number!=='string' || item.number.length>256)) throw Error('通话记录已变化');
      const live=new Map(this.getCalls().map(row=>[row.id,row]));
      this.callNumbers ??= new Map();
      let changed=false;
      for (const item of items) {
        const row=live.get(item.id);
        if (!row || row.line!==item.line || row.number!=='号码未知') continue;
        const key=this.callNumberKey(row.id,row.line);
        this.callNumberRetryAfter.delete(key);
        const number=item.number.trim();
        if (number || row.ended) {
          if (this.callNumberChecked.size>=512) this.callNumberChecked.delete(this.callNumberChecked.values().next().value);
          this.callNumberChecked.add(key);
        } else {
          // A ringing call can acquire its caller ID later.
          this.callNumberRetryAfter.set(key,Date.now()+5000);
        }
        if (!number) continue;
        if (this.callNumbers.size>=512) this.callNumbers.delete(this.callNumbers.keys().next().value);
        this.callNumbers.set(key,number);
        row.number=number;
        changed=true;
      }
      if (changed) this.renderCalls();
    } catch (error) {
      if (!valid()) return;
      if (token!==this.api.token) { this.callNumberHydrateAgain=true; return; }
      if (['denied','owner_reauthentication_required'].includes(error?.coreCode) || [401,403].includes(error?.httpStatus)) {
        this.callNumberDenied=true;
        this.callNumberDeniedScope=scope;
        this.callNumbers?.clear();
        this.callNumberChecked.clear();
        for (const row of this.getCalls()) row.number='号码未知';
        if (this.callDetailId) this.closeCallDetail();
        this.renderCalls();
        return;
      }
      for (const row of batch) {
        if (this.callNumberRetryAfter.size>=512) this.callNumberRetryAfter.delete(this.callNumberRetryAfter.keys().next().value);
        this.callNumberRetryAfter.set(this.callNumberKey(row.id,row.line),Date.now()+15_000);
      }
    }
  }
  hydrateCallNumbers() {
    const { linePart, scope } = this.callNumberScope();
    if ((this.callNumberActiveLinePart ?? null) !== null && this.callNumberActiveLinePart !== linePart) {
      this.resetCallNumberState({ clearCache: true });
    } else if ((this.callNumberActiveScope ?? null) !== null && this.callNumberActiveScope !== scope) {
      this.resetCallNumberState({ clearCache: false });
    }
    if (this.callNumberDenied && this.callNumberDeniedScope !== scope) {
      this.callNumberDenied = false;
      this.callNumberDeniedScope = null;
    }
    if (!this.real || this.activePage!=='phone' || this.callNumberDenied) return;
    if (this.callNumberHydrating) { this.callNumberHydrateAgain=true; return; }
    this.callNumberChecked=this.callNumberChecked || new Set();
    this.callNumberRetryAfter=this.callNumberRetryAfter || new Map();
    const now=Date.now();
    const pending=()=>this.getCalls().filter(row=>{
      const key=this.callNumberKey(row.id, row.line);
      return row.number==='号码未知' && !this.callNumberChecked.has(key) && (this.callNumberRetryAfter.get(key) || 0) <= now;
    });
    const batch=pending().slice(0, 16);
    if (!batch.length) return;
    const epoch=this.viewEpoch, gen=(this.callNumberGeneration || 0)+1;
    this.callNumberGeneration=gen;
    this.callNumberHydrateGen=gen;
    this.callNumberActiveScope=scope;
    this.callNumberActiveLinePart=linePart;
    this.callNumberHydrating=true;
    this.callNumberHydrateAgain=false;
    const active=()=>this.current(epoch) && gen===this.callNumberGeneration && this.callNumberScope().scope===scope;
    (async()=>{
      let updated=false;
      try {
        if (this.callNumberRealm) {
          if (batch.every(row=>smsId.test(row.id) && Number.isSafeInteger(row.line) && row.line>0)) {
            await this.lookupCallNumbers(batch,this.callNumberRealm,active,scope);
          }
          return;
        }
        for (const row of batch) {
          if (!active() || this.activePage!=='phone' || this.callNumberDenied) break;
          const key=this.callNumberKey(row.id, row.line);
          if (this.callNumberChecked.has(key)) continue;
          const requestToken=this.api?.token ?? '';
          try {
            const reply=await this.api.auth({op:'call_detail',call_id:row.id});
            if (!active()) break;
            if ((this.api?.token ?? '')!==requestToken) {
              this.callNumberHydrateAgain=true;
              continue;
            }
            const liveRow=this.getCalls().find(item=>item.id===row.id);
            if (!liveRow) continue;
            if (this.callNumberChecked.size>=512) this.callNumberChecked.delete(this.callNumberChecked.values().next().value);
            this.callNumberChecked.add(key);
            this.callNumberRetryAfter.delete(key);
            if (reply?.id!==row.id || (liveRow.line!==null && Number.isSafeInteger(reply?.line) && reply.line!==liveRow.line)) continue;
            const num=text(reply?.number,'');
            if (num) {
              const cacheKey=this.callNumberKey(liveRow.id, liveRow.line);
              this.callNumbers=this.callNumbers || new Map();
              if (this.callNumbers.size>=512) this.callNumbers.delete(this.callNumbers.keys().next().value);
              this.callNumbers.set(cacheKey,num);
              liveRow.number=num;
              updated=true;
            }
          } catch (error) {
            if (!active()) break;
            if ((this.api?.token ?? '')!==requestToken) {
              this.callNumberHydrateAgain=true;
              continue;
            }
            if (['denied','owner_reauthentication_required'].includes(error?.coreCode) || [401,403].includes(error?.httpStatus)) {
              this.callNumberDenied=true;
              this.callNumberDeniedScope=scope;
              break;
            }
            if (this.callNumberRetryAfter.size>=512) this.callNumberRetryAfter.delete(this.callNumberRetryAfter.keys().next().value);
            this.callNumberRetryAfter.set(key, Date.now() + 15_000);
          }
        }
        if (updated && active()) {
          this.renderCalls();
        }
      } finally {
        if (this.callNumberHydrateGen===gen) {
          this.callNumberHydrating=false;
          if (this.callNumberHydrateAgain && !this.callNumberDenied && active() && this.activePage==='phone') {
            this.callNumberHydrateAgain=false;
            this.hydrateCallNumbers();
          }
        }
      }
    })();
  }
  applyInbox(page,force = false) {
    const rows=this.getMessages(),list=Array.isArray(page.messages)?page.messages.map(message=>this.mapMessage(message)):[];
    // New arrivals may leave visibility_seq unchanged. A delete plus a
    // restore can leave the total and every row on the first page unchanged.
    const changedFolder=page.visibility_seq!==this.inboxVisibility ||
      page.cursor?.db_epoch!==this.inboxCursor?.db_epoch;
    const syncOtp=changedFolder || page.total!==this.inboxTotal || rows[0]?.id!==list[0]?.id;
    // Drop stale detail sources and fence pending pages before rendering.
    if (changedFolder) {
      if (this.inboxVisibility != null) this.smsSearch?.invalidate();
      this.resetSmsOtp();
    }
    const latestIds=new Set(list.map(message=>message.id));
    const preserve=!force && rows.length>16 && list.length===16 && typeof page.visibility_seq==='string' &&
      page.visibility_seq===this.inboxVisibility && typeof page.cursor?.db_epoch==='string' &&
      page.cursor.db_epoch===this.inboxCursor?.db_epoch &&
      rows.some(row=>latestIds.has(row.id));
    const combined=preserve?[...list,...rows.filter(row=>!latestIds.has(row.id))]:list;
    rows.splice(0,rows.length,...combined);
    this.inboxVisibility=page.visibility_seq;
    if (!preserve) { this.inboxCursor=page.cursor; this.olderPages.sms=[]; }
    this.inboxTotal=page.total;
    this.renderRecordActions();
    $('moreMessages').hidden=!this.inboxCursor || rows.length>=Number(this.inboxTotal);
    $('#page-overview .metric-card:first-child .metric-bottom strong').textContent=Number.isSafeInteger(page.total)?String(page.total):'—';
    return syncOtp;
  }
  markSmsRead(id) {
    if (this.smsRead.size>=1024) this.smsRead.delete(this.smsRead.values().next().value);
    this.smsRead.add(id);
    const message=this.getMessages().find(row=>row.id===id);
    if (message && message.read!==true) {
      message.read=true;
      if (this.records?.modes.sms) this.renderRecordActions();
      else this.renderMessages();
    }
  }
  appendInbox(page) {
    const ids = new Set(this.getMessages().map(m => m.id));
    this.getMessages().push(...(page.messages || []).filter(m => !ids.has(m.id)).map(m => this.mapMessage(m)));
    this.renderRecordActions();
  }
  isCallConfirmedRemoved(detailId, prevRows, prevCursor, page, rows) {
    const list = Array.isArray(page?.calls) ? page.calls : [];
    if (!list.length || !page?.cursor || !Number.isSafeInteger(page?.total) || rows.length >= page.total) {
      return true;
    }
    if (typeof prevCursor?.db_epoch === 'string' && typeof page.cursor?.db_epoch === 'string' &&
        page.cursor.db_epoch !== prevCursor.db_epoch) {
      return true;
    }
    const prevIndex = prevRows.findIndex(row => row.id === detailId);
    if (prevIndex === -1) return false;
    const newIndexById = new Map(list.map((call, index) => [call.id, index]));
    for (let m = prevIndex + 1; m < prevRows.length; m++) {
      if (newIndexById.has(prevRows[m].id)) return true;
    }
    for (let j = 0; j < prevIndex; j++) {
      const k = newIndexById.get(prevRows[j].id);
      if (k !== undefined && k + (prevIndex - j) < list.length) return true;
    }
    return false;
  }
  evictRemovedCallDetail(id, line = null) {
    const key = this.callNumberKey(id, line);
    this.callNumbers?.delete(key);
    this.callNumberChecked?.delete(key);
    this.callNumberRetryAfter?.delete(key);
    this.closeCallDetail();
  }
  applyCalls(page,force = false) {
    const list = Array.isArray(page.calls) ? page.calls : [];
    const rows = this.getCalls();
    const prevRows = rows.slice(), prevCursor = this.callsCursor;
    const realm=page.number_lookup_api===true && smsId.test(page.cursor?.db_epoch) ? page.cursor.db_epoch : null;
    if (prevCursor && prevCursor.db_epoch!==page.cursor?.db_epoch) {
      this.resetCallNumberState({clearCache:true});
      if (this.callDetailId) this.closeCallDetail();
      this.library?.reset();
    }
    this.callNumberRealm=realm;
    // A cursor only describes this snapshot. Keep earlier pages when the
    // first page is still the same set in the same order, updating live calls.
    const preserve = !force && rows.length>16 && list.length===16 && page.total===this.callsTotal &&
      typeof page.cursor?.db_epoch==='string' && page.cursor.db_epoch===this.callsCursor?.db_epoch &&
      list.every((call,index) => call.id===rows[index].id) && rows.slice(16).every(row => row.ended);
    rows.splice(0,preserve ? 16 : rows.length,...list.map(c => this.mapCall(c)));
    if (!preserve) { this.callsCursor = page.cursor; this.olderPages.call = []; }
    this.callsTotal = page.total;
    if (this.callDetailId && !rows.some(row => row.id === this.callDetailId) &&
        this.isCallConfirmedRemoved(this.callDetailId, prevRows, prevCursor, page, rows)) {
      const prevRow = prevRows.find(row => row.id === this.callDetailId);
      this.evictRemovedCallDetail(this.callDetailId, prevRow?.line ?? this.callDetailLine ?? null);
    }
    this.renderRecordActions();
    this.syncCallPaging();
    this.hydrateCallNumbers();
  }
  appendCalls(page) {
    const ids = new Set(this.getCalls().map(c => c.id));
    this.getCalls().push(...(page.calls || []).filter(c => !ids.has(c.id)).map(c => this.mapCall(c)));
    const exhausted = !page?.cursor || (Number.isSafeInteger(this.callsTotal) && this.getCalls().length >= this.callsTotal);
    if (this.callDetailId && exhausted && !this.getCalls().some(row => row.id === this.callDetailId)) {
      this.evictRemovedCallDetail(this.callDetailId, this.callDetailLine ?? null);
    }
    this.renderRecordActions();
    this.hydrateCallNumbers();
  }

  async openMessage(id) {
    const epoch = this.viewEpoch, generation = ++this.messageDetailGeneration;
    const panel = $('messageDetail');
    this.smsManager.select(null);
    $('smsSelectionActions').hidden = true;
    panel.innerHTML = '<div class="detail-top"><button class="button secondary message-back" data-message-back>返回列表</button></div><div class="empty-state" role="status">正在读取短信正文…</div>';
    let detail;
    try {
      detail = await this.api.auth({ op:'sms_detail', sms_id:id });
      if (detail?.summary?.id!==id) throw Error('短信详情与所选记录不匹配，请刷新收件箱');
    } catch (error) {
      const status=panel.querySelector('[role="status"]');
      if (status && this.current(epoch) && generation === this.messageDetailGeneration) status.textContent = error.message;
      return;
    }
    if (!this.current(epoch) || generation !== this.messageDetailGeneration) return;
    const message = this.getMessages().find(m => m.id === id) || this.smsOtp?.rows.find(m=>m.id===id);
    if (!message || this.activePage!=='messages') return;
    const body = smsBodyText(detail);
    const date = smsTime(detail.timestamp).full;
    const sender = text(detail.sender, message.from || '短信');
    Object.assign(message, { body, date, from:sender });
    const status = panel.querySelector('[role="status"]');
    const header = panel.querySelector('.detail-top');
    if (!status || !header) return;
    const canCopy = typeof detail.text === 'string' && detail.text.length > 0;
    header.insertAdjacentHTML('beforeend', `
      <div class="detail-person">
        <span class="avatar green" aria-hidden="true">${icon('message')}</span>
        <div><h2>${escapeHtml(this.book?.find(sender)?.name || sender)}</h2>${this.book?.find(sender)?`<p class="detail-number">${escapeHtml(sender)}</p>`:''}<p class="detail-date">${escapeHtml(date)}</p></div>
      </div>
      <div class="detail-actions">
        <button class="button secondary" type="button" id="message-copy-body" ${canCopy?'':'hidden'}>${icon('copy')}复制正文</button>
        <button class="button primary" type="button" data-detail-action="reply">${icon('message')}回复</button>
      </div>`);
    status.outerHTML = `<div class="message-body">${escapeHtml(body)}</div>`;
    if (canCopy) panel.querySelector('#message-copy-body')?.addEventListener('click', () => {
      void this.copyText(detail.text,'短信正文已复制');
    });
    if (this.book && header) {
      const extra = document.createElement('div');
      extra.className='desk-chips detail-people';
      header.after(extra);
      this.book.shortcuts(extra,sender,'sms');
    }
    this.smsManager.select(id,detail);
    $('smsSelectionActions').hidden = false;
    try {
      const ack=await this.api.auth({ op:'notification_read', entity:'sms', record_id:id });
      if (ack?.ok!==true) throw Error('设备未确认');
      if (this.current(epoch)) this.markSmsRead(id);
    } catch (error) {
      if (this.current(epoch) && generation === this.messageDetailGeneration) this.toast(`标记已读失败：${error.message}`, 'info');
    }
  }

  smsHold() {
    const state=this.smsCapability;
    const lineHold=this.communicationHold();
    if (lineHold) return lineHold;
    if (!state || state.epoch!==this.viewEpoch) return '';
    return state.pending?'正在确认短信发送能力':state.disabled?'设备未启用短信发送':'';
  }
  async readSmsCapability() {
    const epoch=this.viewEpoch, previous=this.smsCapability;
    if (!this.real || (previous?.epoch===epoch && previous?.pending)) return;
    // Read only when the composer or test center opens, never on a poll.
    const state=this.smsCapability={epoch,pending:true,disabled:previous?.epoch===epoch && previous?.disabled===true};
    this.updateTestButtons();
    try {
      const health=await this.api.auth({op:'health'});
      // Older firmware can omit this flag. Only an explicit false means read-only.
      state.disabled=health?.messaging_api===false;
    } catch {
      // A failed read cannot override an earlier explicit denial in this session.
    } finally {
      if (this.current(epoch) && this.smsCapability===state) {
        state.pending=false;
        this.onSmsChange?.();
        this.updateTestButtons();
      }
    }
  }
  requireSmsSending() {
    const hold=this.smsHold();
    if (hold) throw Error(hold);
  }
  canStartSms() {
    const op=this.pendingOperation;
    return !op || terminalSms(op) ||
      (op.type==='call' && ['submitted','cancelled','failed'].includes(op.state) && !op.prior_operation);
  }
  reviewableSms() {
    const op=this.pendingOperation,review=this.smsReview;
    return this.real && op?.type==='sms' && op.state==='prepared' && !op.submit_started &&
      review?.id===op.id ? review : null;
  }
  async withSmsTask(run,test=false) {
    this.requireLogin();
    if (this.smsBusy || this.phoneBusy() || (this.testRunning && !test)) throw Error('当前通信操作正在进行');
    this.smsBusy=true;
    this.renderPendingOperation();
    try { return await run(); }
    finally { this.smsBusy=false; this.renderPendingOperation(); }
  }
  async prepareSms(recipient,body,check) {
    this.requireSmsSending();
    const issue=smsDraftIssue(recipient,body);
    if (issue) throw Error(issue);
    const previous=this.pendingOperation,epoch=this.viewEpoch;
    if (!this.canStartSms()) throw Error('请先核对或关闭当前通信操作');
    if (previous?.type==='sms') await this.archiveSmsOperation(previous,epoch);
    if (previous?.type==='call') await this.archivePhoneOperation(previous,false);
    this.requireCurrent(epoch); check();
    const line=await this.api.auth({op:'line_status'});
    this.requireCurrent(epoch); check();
    if (line.status!=='ready' || !Number.isSafeInteger(line.line) || line.line<=0) throw Error('SIM 尚未就绪');
    this.requireSmsSending();
    const result=await this.api.auth({op:'prepare_sms',line_epoch:line.line,idempotency_key:crypto.randomUUID(),recipient,text:body});
    this.requireCurrent(epoch);
    const operation=smsOperation(result,null,line.line);
    if (operation.state!=='prepared') throw Error('设备未确认准备短信');
    const next={type:'sms',action:'send',id:operation.id,line:line.line,state:'prepared',submit_started:false,created_at:new Date().toISOString()};
    this.smsReview={id:operation.id,recipient,body};
    await this.saveSmsOperation(next,previous);
    return next;
  }
  async submitSms(op,check) {
    this.requireSmsSending();
    const epoch=this.viewEpoch;
    check();
    if (!op || this.pendingOperation!==op || op.state!=='prepared' || op.submit_started || !this.reviewableSms())
      throw Error('应先核对原操作，不能再次提交');
    const line=await this.api.auth({op:'line_status'});
    this.requireCurrent(epoch); check();
    if (line.status!=='ready'||line.line!==op.line) throw Error('SIM 线路已变化，尚未发送。请放弃后重新准备。');
    this.requireSmsSending();
    const started={...op,state:'submitting',submit_started:true};
    await this.saveSmsOperation(started,op,check);
    this.smsReview=null;
    this.requireCurrent(epoch); check();
    const result=await this.api.auth({op:'submit_sms',operation_id:started.id});
    this.requireCurrent(epoch);
    const receipt=smsOperation(result,started.id,started.line);
    await this.saveSmsOperation({...started,state:receipt.state},started);
    if (receipt.state!=='submitted') throw Error('短信提交尚未确认，请查询原操作');
    this.emit('短信操作 '+started.id.slice(0,8)+'… 已提交','g');
    this.toast('短信已提交，送达状态以运营商回执为准');
    return this.pendingOperation;
  }
  async sendSms(recipient,body,test=false,check=()=>{}) {
    return this.withSmsTask(async ()=>{
      const op=await this.prepareSms(recipient,body,check);
      return this.submitSms(op,check);
    },test);
  }
  async reviewSms(recipient,body,check) {
    return this.withSmsTask(async ()=>{
      await this.prepareSms(recipient,body,check);
    });
  }
  async sendReviewedSms(check) {
    return this.withSmsTask(async ()=>{
      return this.submitSms(this.pendingOperation,check);
    });
  }
  async verifySmsAction() {
    const epoch=this.viewEpoch, view=this.recordsViewEpoch;
    const current=()=>this.current(epoch) && this.recordsViewEpoch===view && this.activePage==='messages';
    const ready=await this.smsManager.permissions();
    if (!current() || ready) return current() && ready;
    if (!confirm('此操作需要重新验证所有者身份。是否继续？')) return false;
    if (!current()) return false;
    await this.reauthenticateAccount();
    return current() && await this.smsManager.permissions() && current();
  }
  async openTrash() {
    this.requireLogin();
    if (this.records.job) return;
    this.recordsViewEpoch++;
    this.records.reset();
    this.resetSmsOtp();
    this.messageDetailGeneration++;
    this.smsManager.select(null);
    this.clearMessage();
    $('messagesWorkspace').hidden = true;
    $('trashCard').hidden = false;
    $('sms-management-state').textContent = '正在核对短信管理权限…';
    try {
      if (await this.verifySmsAction() && !$('trashCard').hidden) await this.smsManager.loadTrash(true);
      else if (!$('trashCard').hidden) this.closeTrash();
    } finally {
      if ($('sms-management-state').textContent === '正在核对短信管理权限…')
        $('sms-management-state').textContent = '';
    }
  }
  closeTrash(returnFocus = true) {
    const wasVisible = !$('trashCard').hidden;
    $('trashCard').hidden = true;
    $('messagesWorkspace').hidden = false;
    this.smsManager.preview++;
    $('trash-detail').textContent = '';
    if (wasVisible) { this.recordsViewEpoch++; this.records.reset(); }
    if (wasVisible && returnFocus) {
      $('trashButton').focus();
      void this.refreshLists(false,true);
    }
  }

  visibleRecordIds(kind) {
    if (kind==='trash') return $$('#trash-list [data-sms-record]').map(row=>row.dataset.smsRecord);
    if (kind==='call') return this.getCalls().filter(row=>row.ended).map(row=>row.id);
    return $$('#messageList [data-sms-select]').map(input=>input.dataset.smsSelect);
  }
  renderRecordActions() {
    const state=this.records;
    if (!state) return;
    const update=(kind,records) => {
      state.restrict(kind,records);
      $(kind+'Select').textContent=state.modes[kind]?'取消选择':'选择多条';
      if (kind==='sms') $(kind+'Select').setAttribute('aria-pressed',String(state.modes.sms));
      const locked=!!state.job || state.needsReview(kind) || !!this.listNotice[kind] || (kind!=='call' && this.smsManager.uncertain);
      $(kind+'Select').disabled=locked || (!state.modes[kind] && !records.size);
      $(kind+'Batch').hidden=kind!=='sms' && !state.modes[kind];
      $(kind+'Batch').disabled=locked || !state.modes[kind] || !state.selected[kind].size;
      $(kind+'Clear').disabled=locked;
      $(kind+'Reconcile').hidden=!state.needsReview(kind);
      $(kind+'Reconcile').disabled=!!state.job;
      $(kind+'AllShown').hidden=!state.modes[kind];
    };
    const trashRows=$$('#trash-list [data-sms-record]').filter(row=>row.dataset.smsRecord);
    update('trash',new Set(trashRows.map(row=>row.dataset.smsRecord)));
    update('call',new Set(this.getCalls().filter(row=>row.ended).map(row=>row.id)));
    for (const row of trashRows) {
      row.querySelector('.record-select input')?.parentElement.remove();
      if (!state.modes.trash) continue;
      const label=document.createElement('label'), checkbox=document.createElement('input');
      label.className='record-select'; checkbox.type='checkbox'; checkbox.checked=state.selected.trash.has(row.dataset.smsRecord);
      checkbox.disabled=!!state.job || state.needsReview('trash'); checkbox.setAttribute('aria-label','选择回收站短信');
      checkbox.onchange=()=>{state.choose('trash',row.dataset.smsRecord,checkbox.checked);row.querySelector('.record-select input')?.focus();};
      label.append(checkbox); row.prepend(label);
    }
    $('otpClear').disabled=!!state.job || this.smsManager.uncertain || state.needsReview('sms') ||
      !!this.listNotice.sms || this.smsManager.otpFolderApi!==true;
    $('otpClear').title=this.smsManager.otpFolderApi!==true?'当前设备未提供全量验证码删除':'';
    this.renderMessages();
    this.renderCalls();
    for (const kind of ['sms','trash','call']) {
      const shown=this.visibleRecordIds(kind), button=$(kind+'AllShown');
      // Read receipts and polling can remove checked rows from a filter even
      // when the messages are still loaded in the inbox.
      if (kind==='sms') update('sms',new Set(state.modes.sms?shown:this.getMessages().map(row=>row.id)));
      button.disabled=!!state.job || state.needsReview(kind) || !shown.length;
      button.textContent=shown.length && shown.every(id=>state.selected[kind].has(id))?'取消全选':'选择当前列表';
    }
  }
  async refreshRecords(kind) {
    if (kind==='call') this.closeCallDetail();
    else {
      this.messageDetailGeneration++;
      this.smsManager.select(null);
      this.clearMessage();
    }
    if (kind === 'trash') {
      if (!await this.smsManager.permissions() || !await this.smsManager.loadTrash(true)) throw Error('未能重新读取回收站');
    }
    const result=await this.refreshLists(true);
    if (!result?.[kind==='call'?'call':'sms']) throw Error('未能重新读取设备记录');
  }
  async runRecordAction(kind,all,ids) {
    this.requireLogin();
    const panel=kind==='otp'?'sms':kind;
    if (this.listNotice[panel]) throw Error('请先刷新并核对记录');
    if ((kind!=='call' && (this.smsManager.active || this.smsManager.loading || this.smsManager.uncertain)) || this.phoneBusy() || this.callTest.running)
      throw Error('请先结束或核对正在进行的操作');
    const epoch=this.viewEpoch, view=this.recordsViewEpoch;
    $(panel+'RecordsState').textContent='正在核对操作范围…';
    try {
      const message=await this.records.execute(kind,all,ids);
      if (this.current(epoch) && view===this.recordsViewEpoch) $(panel+'RecordsState').textContent=message;
    } catch (error) {
      if (this.current(epoch) && view===this.recordsViewEpoch) $(panel+'RecordsState').textContent=error?.message || '操作失败，请刷新后重试。';
      throw error;
    }
  }
  closeCallDetail() {
    this.callDetailView=(this.callDetailView || 0)+1;
    this.callDetailId=null;
    this.callDetailLine=null;
    const card=$('callDetailCard');
    if (card) card.hidden=true;
    if (this.book) $('callPersonActions').replaceChildren();
    const out=$('callDetailOutput');
    if (out) out.textContent='';
    if (this.lastCallDetailTrigger?.isConnected) {
      this.lastCallDetailTrigger.focus();
      this.lastCallDetailTrigger=null;
    }
  }
  async openCallDetail(id) {
    this.requireLogin();
    const active=document.activeElement;
    this.lastCallDetailTrigger=active?.closest?.('#callHistory')?active:null;
    const initialMatch=this.getCalls().find(row=>row.id===id);
    this.callDetailId=id;
    this.callDetailLine=initialMatch?.line ?? null;
    const epoch=this.viewEpoch, generation=this.callDetailView=(this.callDetailView || 0)+1, detailScope=this.callNumberScope().scope;
    const current=()=>this.current(epoch) && generation===this.callDetailView && this.callDetailId===id &&
      this.activePage==='phone' && this.callNumberScope().scope===detailScope;
    $('callDetailCard').hidden=false;
    if (this.book) $('callPersonActions').replaceChildren();
    $('callDetailOutput').textContent='正在读取通话详情…';
    try {
      let reply;
      for (let attempt=0; attempt<2; attempt++) {
        const requestToken=this.api?.token ?? '';
        try {
          const candidate=await this.api.auth({op:'call_detail',call_id:id});
          if (!current()) return;
          if ((this.api?.token ?? '')!==requestToken) {
            if (attempt===0) continue;
            throw Error('会话已更新，请重新打开该通话记录重试');
          }
          reply=candidate;
          break;
        } catch (error) {
          if (!current()) return;
          if ((this.api?.token ?? '')!==requestToken && attempt===0) continue;
          throw error;
        }
      }
      if (!current()) return;
      if (reply?.id!==id) throw Error('通话详情与所选记录不匹配');
      const view=callView(reply);
      const match=this.getCalls().find(row=>row.id===id);
      const expectedLine=match?.line ?? this.callDetailLine;
      if (expectedLine!==null && Number.isSafeInteger(reply?.line) && reply.line!==expectedLine) throw Error('通话详情线路与所选记录不匹配');
      const num=text(reply.number,'');
      const line=Number.isSafeInteger(reply?.line) ? reply.line : expectedLine;
      if (num) {
        this.callNumbers=this.callNumbers || new Map();
        const key=this.callNumberKey(id, line);
        this.callNumbers.set(key,num);
        this.callNumberChecked=this.callNumberChecked || new Set();
        this.callNumberChecked.add(key);
        if (match && match.number!==num) { match.number=num; this.renderCalls(); }
      }
      if (this.callNumberDenied && (!this.callNumberDeniedScope || this.callNumberDeniedScope===detailScope)) {
        this.callNumberDenied=false;
        this.callNumberDeniedScope=null;
        this.hydrateCallNumbers();
      }
      $('callDetailOutput').textContent=[this.book?.find(num)?.name, num || '号码未知',view.label,...this.voiceDetails(reply)].filter(Boolean).join('\n');
      this.book?.shortcuts($('callPersonActions'),num,'call');
      if (!current()) return;
      if (!view.ended) return;
      try {
        await this.api.auth({op:'notification_read',entity:'calls',record_id:id});
        if (current() && match?.label==='未接来电 · 未读') {
          match.label='未接来电 · 已读';
          this.renderCalls();
        }
      }
      catch (error) { if (current()) this.toast('通话提示未能标为已读：'+error.message,'info'); }
    } catch (error) { if (current()) $('callDetailOutput').textContent=error.message; }
  }

  async scanWifi() {
    this.requireLogin();
    if (this.wifiScanBusy) return;
    if (this.wifiBusy) throw Error('Wi-Fi 正在切换，请稍后扫描。');
    if (this.wifiReceipt()) throw Error('请先在「配置 Wi-Fi」中查询上次试连进度。');
    const epoch=this.viewEpoch, button=$('scanWifi'), state=$('.wifi-card .pill');
    const networks=this.getWifiNetworks();
    this.wifiScanBusy=button.disabled=true;
    // Do not offer old candidates while their availability is being checked.
    networks.splice(0);
    this.renderWifi('正在查找附近的 Wi-Fi…');
    state.textContent='正在扫描';
    try {
      let result;
      try {
        const scan = await this.api.auth({op:'wifi_scan'});
        result = checkedWifiCatalogue(scan,scan?.scan_requested === true);
      } catch {
        this.requireCurrent(epoch);
        result = checkedWifiCatalogue(await this.api.auth({op:'wifi_networks'}),false);
      }
      this.requireCurrent(epoch);
      networks.push(...result.networks.map(n => ({
        name:n.ssid, detail:n.frequency_mhz+' MHz · 信号 '+n.strength+'% · '+
          ({wpa2_personal:'WPA2',open:'开放网络',unsupported:'不支持此加密'})[n.security],
        selectable:n.selectable && !n.connected, connected:n.connected, open:n.security === 'open'
      })));
      this.renderWifi(!result.wifi_enabled ? '开启设备 Wi-Fi 后再扫描。'
        : result.scan_requested ? '未发现附近网络，请重新扫描或手动配置。'
        : '没有可用的扫描记录，可重新扫描或手动配置。');
      if (!result.wifi_enabled) state.textContent='Wi-Fi 已关闭';
      else if (result.source === 'before_setup_ap' || result.source === 'before_setup_ap_scan') {
        const age=result.snapshot_age_seconds;
        state.textContent='热点前缓存 · '+(age < 60 ? age+' 秒前' : Math.floor(age/60)+' 分钟前');
      }
      else if (result.scan_requested) state.textContent='本次发现 '+networks.length+' 个';
      else state.textContent=result.scan_cache_known?'缓存 '+networks.length+' 个':'暂无扫描缓存';
    } catch (error) {
      if (!this.current(epoch)) return;
      const unavailable=error?.coreCode==='unsupported';
      state.textContent=unavailable?'扫描不可用':'读取失败';
      const message = unavailable ? '当前固件未提供 Wi-Fi 列表，可手动输入网络名称。' : '无法读取 Wi-Fi 列表，请重新扫描或手动输入网络名称。';
      // Keep feedback in the list so the next scan replaces it immediately.
      this.renderWifi(message);
    } finally {
      this.wifiScanBusy=button.disabled=false;
    }
  }
  showApWifiNetworks(networks, fresh = false) {
    const list = $('ap-wifi-networks'), chosen = list.value, names = new Set();
    const manual = list.options[0];
    list.replaceChildren(manual);
    for (const network of networks) {
      if (!network.selectable || names.has(network.ssid) || names.size === 64) continue;
      names.add(network.ssid);
      const option = document.createElement('option');
      option.value = network.ssid;
      option.textContent = network.ssid + '（信号 ' + network.strength + '%）';
      list.append(option);
    }
    list.value = names.has(chosen) ? chosen : '';
    if (fresh) this.apWifiFresh = true;
  }
  async openApWifi() {
    this.apWifiFresh = false;
    this.showApWifiNetworks([]);
    $('ap-wifi-scan-note').textContent = '';
    const epoch = this.viewEpoch;
    await this.apWifi.open();
    const usable = () => this.current(epoch) && this.activePage === 'wifi-setup' && !this.apWifiFresh && !this.apWifi.scanRecord;
    if (!this.real || !this.api.token || !usable()) return;
    try {
      const result = checkedWifiCatalogue(await this.api.auth({op:'wifi_networks'}),false);
      if (usable()) this.showApWifiNetworks(result.networks);
    } catch { /* The name can always be typed; a missing cache is not an error here. */ }
  }
  wifiReceipt() {
    try {
      const entry = JSON.parse(sessionStorage.getItem('rsh-station-wifi'));
      return entry?.pin === this.api.pin && /^[a-f0-9-]{36}$/.test(entry.key) &&
        Number.isSafeInteger(entry.started) && entry.started <= Date.now() && Date.now() - entry.started < 300000 ? entry : null;
    } catch { return null; }
  }
  resetWifiEntry() {
    this.wifiBook?.reset();
    this.wifiCapabilityRead = this.wifiProvisioning = null;
    this.savedWifiAvailable = false;
    this.closeModal('wifiModal');
    $('wifiCapability').textContent = this.wifiEntryNotice();
    $('savedWifiTest').hidden = $('savedWifiStart').disabled = true;
    this.prepareWifiEntry('', null);
  }
  openWifi(ssid = '') {
    this.requireLogin();
    this.prepareWifiEntry(ssid, this.wifiReceipt());
    this.openModal('wifiModal');
  }
  prepareWifiEntry(ssid, receipt) {
    $('wifiSsid').value = ssid;
    $('wifiPassphrase').value = '';
    $('wifiSaveWhenReady').checked = false;
    clearTimeout(this.wifiTrialTimer);
    this.wifiTrial = null;
    this.drawWifiEntry(receipt);
    $('wifiTrialState').textContent = receipt ? '发现上次试连回执，可查询原进度。' : this.wifiEntryNotice();
    $('wifiTrialQuery').disabled = !receipt;
    $('wifiConfirm').hidden = $('wifiCancelTrial').hidden = true;
  }
  wifiEntryNotice() {
    return this.wifiProvisioning === true ? '切换网络可能使当前页面暂时断开，请准备备用维护连接。' :
      this.wifiProvisioning === false ? '当前设备未启用 Wi-Fi 试连。可继续扫描网络或查询已有回执。' :
      '尚未确认 Wi-Fi 试连能力。请在网络接口中刷新状态。';
  }

  drawWifiEntry(receipt) {
    const disabled = this.wifiProvisioning !== true || !!receipt;
    for (const id of ['wifiBegin','wifiSsid','wifiPassphrase','wifiSaveWhenReady']) $(id).disabled = disabled;
  }

  async beginWifi() {
    this.requireLogin();
    if (this.wifiProvisioning !== true) {
      $('wifiTrialState').textContent = this.wifiEntryNotice();
      return;
    }
    if (this.wifiBusy || this.wifiScanBusy || this.wifiReceipt() || this.phoneBusy() || this.callTest.running) return;
    const epoch = this.viewEpoch, ssid = $('wifiSsid').value, passphrase = $('wifiPassphrase').value;
    const autoSave = $('wifiSaveWhenReady').checked;
    if (!ssid || new TextEncoder().encode(ssid).length > 32 || /[\u0000-\u001f\u007f-\u009f]/u.test(ssid)) throw Error('网络名称须为 1–32 字节');
    if (!/^[\x20-\x7e]{8,63}$/.test(passphrase) && !/^[a-f0-9]{64}$/i.test(passphrase)) throw Error('请填写有效的 WPA2 密码');
    if (autoSave && !confirm('试连成功后直接保存本次 Wi-Fi 配置？')) return;
    const receipt = {key:crypto.randomUUID(),pin:this.api.pin,started:Date.now(),autoSave};
    sessionStorage.setItem('rsh-station-wifi',JSON.stringify(receipt));
    this.wifiBusy = true;
    $('wifiPassphrase').value = '';
    this.drawWifiEntry(receipt);
    $('wifiTrialQuery').disabled = false;
    try {
      const result = await this.api.auth({op:'wifi_begin',idempotency_key:receipt.key,ssid,passphrase,save_when_ready:autoSave});
      this.requireCurrent(epoch);
      this.renderWifiTrial(result,receipt);
    } catch (error) {
      if (this.current(epoch) && this.wifiReceipt()?.key === receipt.key) {
        if (['invalid','unsupported','busy'].includes(error?.coreCode)) {
          sessionStorage.removeItem('rsh-station-wifi');
          this.wifiTrial = null;
          this.drawWifiEntry(null);
          $('wifiTrialQuery').disabled = true;
          $('wifiTrialState').textContent = error?.message || '试连未启动，请稍后重试。';
        } else {
          this.requireWifiTrialStatus();
        }
      }
      throw error;
    } finally { this.wifiBusy = false; }
  }
  async wifiAction(op) {
    this.requireLogin();
    if (this.wifiBusy || this.phoneBusy() || this.callTest.running) return;
    const receipt = this.wifiReceipt(), epoch = this.viewEpoch;
    if (!receipt) throw Error('试连回执已到期，请重新打开配网窗口');
    const reads = op === 'wifi_status', trial = this.wifiTrial;
    if (!reads) {
      if (!trial || !['starting','connecting','ready'].includes(trial.state) ||
          (op === 'wifi_confirm' && (trial.state !== 'ready' || receipt.autoSave))) return;
      if (performance.now() >= trial.deadline) {
        this.requireWifiTrialStatus('试连确认窗口已到期，请查询原进度。');
        return;
      }
    }
    const command = reads ? {op:'wifi_connect_status',idempotency_key:receipt.key} : {op,trial_id:trial.trial_id};
    if (!reads) this.requireWifiTrialStatus('正在核对试连操作…');
    this.wifiBusy = true;
    try {
      const result = await this.api.auth(command);
      this.requireCurrent(epoch);
      this.renderWifiTrial(result,receipt);
    } catch (error) {
      if (this.current(epoch) && this.wifiReceipt()?.key === receipt.key) this.requireWifiTrialStatus();
      throw error;
    } finally { this.wifiBusy = false; }
  }
  requireWifiTrialStatus(message = '试连结果未确认，请查询原进度。') {
    clearTimeout(this.wifiTrialTimer);
    if (this.wifiTrial) this.wifiTrial = {trial_id:this.wifiTrial.trial_id,state:'unknown'};
    $('wifiConfirm').hidden = $('wifiCancelTrial').hidden = true;
    $('wifiTrialState').textContent = message;
  }
  renderWifiTrial(result,receipt) {
    const names = {starting:'正在开始',connecting:'正在连接',ready:'已连接，等待确认',saving:'正在保存',saved:'已保存',rolled_back:'已恢复原连接',unknown:'结果待确认'};
    if (!/^[a-f0-9]{64}$/.test(result?.trial_id) || !Object.hasOwn(names,result.state) ||
        (this.wifiTrial && this.wifiTrial.trial_id !== result.trial_id)) throw Error('试连回执不匹配，请查询原进度');
    if (this.wifiReceipt()?.key !== receipt.key) return;
    clearTimeout(this.wifiTrialTimer);
    const label = receipt.autoSave && result.state === 'ready' ? '连接成功，正在保存' : names[result.state];
    $('wifiTrialState').textContent = label;
    const actionable = ['starting','connecting','ready'].includes(result.state);
    $('wifiConfirm').hidden = result.state !== 'ready' || receipt.autoSave === true;
    $('wifiCancelTrial').hidden = !actionable;
    if (['saved','rolled_back'].includes(result.state)) {
      sessionStorage.removeItem('rsh-station-wifi');
      this.wifiTrial = null;
      this.drawWifiEntry(null);
      $('wifiTrialQuery').disabled = true;
      if (result.state === 'saved') void this.wifiBook?.read();
      return;
    }
    const trial = {trial_id:result.trial_id,state:result.state};
    this.wifiTrial = trial;
    if (!actionable) return;
    const seconds = result.expires_in_seconds;
    trial.deadline = performance.now() + (Number.isSafeInteger(seconds) && seconds > 0 && seconds <= 300 ? seconds * 1000 : 0);
    const tick = () => {
      if (this.wifiTrial !== trial) return;
      const remaining = trial.deadline - performance.now();
      if (remaining <= 0) {
        this.requireWifiTrialStatus('试连确认窗口已到期，请查询原进度。');
        return;
      }
      $('wifiTrialState').textContent = `${label} · 剩余 ${Math.ceil(remaining / 1000)} 秒`;
      this.wifiTrialTimer = setTimeout(tick, Math.min(remaining, 1000));
    };
    tick();
  }

  openPolicy() {
    this.requireLogin();
    this.networkPolicy.show();
  }

  renderCallStatus(status) {
    this.callRevision = (this.callRevision || 0) + 1;
    const metric = $('#page-overview .metric-card:nth-child(2)');
    this.phone.observeCallStatus(status);
    this.updateTestButtons();
    const available = status?.available === true;
    const readOnly = available && status.control_api === false;
    // Core counts every non-ended call in active_calls, including calls still dialing.
    // Only a matching, observed modem state can establish the displayed phase.
    const catalogue = available && Array.isArray(status.live_calls) ? status.live_calls : null;
    const calls = catalogue?.filter(call => call?.modem_state !== 7) ?? [];
    const consistent = catalogue && (status.active_calls === undefined || status.active_calls === calls.length);
    const phases = [
      [3,'ringing_in','有来电',1], [6,'waiting','呼叫等待'], [4,'active','通话中'],
      [2,'ringing_out','对方振铃',2], [1,'dialing','拨号中',2],
      [0,'outgoing_pending','准备拨出',2], [5,'held','通话保持']
    ];
    const phase = consistent && phases.find(([code,state,,direction]) => calls.some(call =>
      call?.availability === 'observed' && call.modem_state === code && call.state === state &&
      (!direction || call.direction === direction) && call.line === this.line?.line));
    this.showRinging(phase?.[0]===3 && calls.length===1 && !readOnly && !this.callTest.running ? calls[0] : null);
    const idle = consistent && calls.length === 0 && this.line?.status === 'ready';
    const label = phase ? phase[2] : idle ? (readOnly ? '电话只读' : '当前空闲') :
      this.line?.status !== 'ready' ? LINE[this.line?.status] || '状态未知' : '状态未知';
    metric.querySelector('.metric-bottom strong').textContent = label;
    const badge = metric.querySelector('.pill');
    this.idleCallBadge = idle && !readOnly ? badge : null;
    badge.textContent = readOnly ? '控制未启用' :
      phase ? (calls.length > 1 ? calls.length + ' 路呼叫' : '实时状态') :
      idle ? registrationLabels.get(this.registration) || '驻网待确认' : available ? '待核对' : '暂不可用';
    $('phoneActivity').hidden = !phase || this.callTest.running;
    $('phoneActivity').textContent = label+' · 打开电话';
    const phoneLayout = $('#page-phone .phone-layout');
    const wasActive = phoneLayout?.dataset?.activeCall === 'true';
    const isActive = !!phase;
    const phaseCode = phase ? phase[0] : null;
    const enteredLiveControl = isActive && (!wasActive || (this.lastCallPhaseCode !== phaseCode && (phaseCode === 4 || phaseCode === 1 || phaseCode === 2)));
    this.lastCallPhaseCode = phaseCode;
    if (phoneLayout?.dataset) phoneLayout.dataset.activeCall = isActive ? 'true' : 'false';
    this.lastCallMetaArgs = [calls, phase];
    this.renderCallMeta(calls, phase);
    const returnedToIdle = wasActive && idle;
    if (!isActive) this.pendingCallReveal = false;
    if (returnedToIdle) this.revealCallControls(true);
    if (enteredLiveControl) this.revealCallControls();
  }

  // Status arrives before DailyPhone renders the current call's buttons.
  // Retry only that transition, so later polls never pull users off the keypad.
  revealCallControls(idle = false, afterRender = true) {
    this.pendingCallReveal = false;
    if (this.activePage !== 'phone' || typeof window === 'undefined' || !window.scrollTo) return;
    const incoming = this.lastCallPhaseCode === 3;
    const action = incoming ? $('#phone-live .phone-call button') : $('phone-hangup');
    const meta = $('phoneCallMeta');
    let target = idle ? $('#page-phone .page-heading') : action;
    if (!idle && !action?.getClientRects?.().length) {
      this.pendingCallReveal = afterRender;
      target = meta;
    }
    const rect = target?.getBoundingClientRect?.();
    if (!rect?.height) return;
    const viewport = window.visualViewport;
    const offset = viewport?.offsetTop || 0;
    const nav = $('.mobile-nav')?.getBoundingClientRect?.();
    const top = Math.max(offset, $('.topbar')?.getBoundingClientRect?.().bottom || 0) + 12;
    const bottom = Math.min(nav?.height ? nav.top : Infinity, offset + (viewport?.height || window.innerHeight)) - 12;
    const start = !idle && !meta?.hidden ? meta?.getBoundingClientRect?.().top : rect.top;
    const first = Math.max(start ?? rect.top, rect.bottom - Math.max(0, bottom - top));
    if (first < top || rect.bottom > bottom) {
      window.scrollTo({ top: Math.max(0, window.scrollY + first - top), behavior:'instant' });
    }
  }
  renderCallMeta(calls, phase) {
    const meta = $('phoneCallMeta');
    if (!meta) return;
    if (calls === undefined && this.lastCallMetaArgs) [calls, phase] = this.lastCallMetaArgs;
    const active = phase && Array.isArray(calls) ? calls.find(c => c?.availability === 'observed' && c.modem_state === phase[0] && c.line === this.line?.line) : null;
    meta.hidden = !active;
    if(!active||active.modem_state!==4||this.audio?.state!=='active') {
      $('audioQuality').hidden=true;
      $('audioQuality').textContent='';
    }
    if (!active) {
      $('phoneMetaNumber').textContent = '';
      if (this.callDurationTimer && typeof window !== 'undefined' && typeof window.clearInterval === 'function') { window.clearInterval(this.callDurationTimer); this.callDurationTimer = null; }
      this.callConnectedSince = null;
      this.callConnectedId = null;
      return;
    }
    const dir = active.direction === 1 ? '来电' : active.direction === 2 ? '去电' : '未知';
    const matchedPhoneNumber = this.phone?.number?.id === active.id && this.phone?.number?.line === active.line ? this.phone.number.value : '';
    const cachedNumber = this.callNumbers?.get(this.callNumberKey(active.id, active.line)) || '';
    const number = text(active.number, '') || text(matchedPhoneNumber, '') || text(cachedNumber, '');
    $('phoneMetaNumber').textContent = displayOwnNumber({status:'ready',own_number:number}) || number || '号码未知';
    // Collapse the repeated caller label only for the same single incoming call.
    const observed = this.phone?.calls;
    if (meta.dataset) meta.dataset.incoming = String(active.modem_state === 3 && calls.length === 1 &&
      observed?.length === 1 && observed[0].id === active.id && observed[0].line === active.line &&
      observed[0].modem_state === 3 && observed[0].direction === 1 && active.direction === 1);
    // Keep the full list when the call is ambiguous or managed elsewhere.
    const own = this.phone?.lease;
    if (meta.dataset) meta.dataset.single = String(calls.length === 1 && active.id === own?.call_id &&
      active.line === own?.line && this.phone?.calls?.length === 1 && this.phone.calls[0].id === active.id &&
      active.modem_state !== 3);
    $('phoneMetaDirection').textContent = dir;
    $('phoneMetaStage').textContent = phase[2];
    const audioState = this.audio?.state || 'closed';
    const tracks = (this.audio?.stream?.getAudioTracks?.() || this.phone?.stream?.getAudioTracks?.() || []).filter(t => t.readyState === 'live');
    const muted = this.audio?.muted === true || $('phone-muted')?.checked === true;
    const micOn = tracks.length > 0 && tracks.some(t => t.enabled);
    const audioEl = $('callAudio');
    let micLabel = '未开启';
    if (!this.mediaAvailable) micLabel = '设备未启用';
    else if (!tracks.length) micLabel = '未开启';
    else if (muted || !micOn) micLabel = '已静音';
    else micLabel = '已开启';
    let audioUp = '未建立';
    let audioDown = '未建立';
    if (!this.mediaAvailable) {
      audioUp = '音频未启用';
      audioDown = '不可用';
    } else if (audioState === 'active') {
      audioUp = (muted || !micOn) ? '已静音' : '已连接';
      audioDown = !audioEl?.srcObject ? '等待声音' : audioEl.paused ? '待播放' : audioEl.muted ? '已静音' : '播放中';
    } else if (['ready', 'primed', 'connecting', 'handshaking', 'opening', 'priming'].includes(audioState)) {
      audioUp = '准备中';
      audioDown = '待建立';
    }
    $('phoneMetaMic').textContent = micLabel;
    $('phoneAudioUp').textContent = '上行 ' + audioUp;
    $('phoneAudioDown').textContent = '下行 ' + audioDown;
    if (meta.dataset) meta.dataset.playing = String(audioDown === '播放中' && audioState === 'active');
    const isConnected = active.modem_state === 4 || (active.modem_state === 5 && this.callConnectedId === active.id);
    if (isConnected) {
      if (this.callConnectedId !== active.id) {
        this.callConnectedId = active.id;
        this.callConnectedSince = Date.now();
      }
      const updateDuration = () => {
        const secs = Math.max(0, Math.floor((Date.now() - (this.callConnectedSince || Date.now())) / 1000));
        if(secs%3===0)void this.measureAudio();
        const el = $('phoneMetaDuration');
        const fmt = `${String(Math.floor(secs / 60)).padStart(2, '0')}:${String(secs % 60).padStart(2, '0')}`;
        if (el) el.textContent = fmt;
      };
      updateDuration();
      if (!this.callDurationTimer && typeof window !== 'undefined' && typeof window.setInterval === 'function') this.callDurationTimer = window.setInterval(updateDuration, 1000);
    } else {
      if (this.callDurationTimer && typeof window !== 'undefined' && typeof window.clearInterval === 'function') { window.clearInterval(this.callDurationTimer); this.callDurationTimer = null; }
      this.callConnectedSince = null;
      this.callConnectedId = null;
      $('phoneMetaDuration').textContent = '未接通';
    }
  }

  renderNetworkTestLinks(sample) {
    const allowData = this.line?.status === 'ready' && ordinaryDataStatus(this.line,sample) !== 'off';
    const links = sample?.available === true && Array.isArray(sample.devices) ?
      sample.devices.slice(0,16).filter(device => isNetworkTestLink(device) &&
        (device.kind !== 'cellular' || (allowData && !serviceApn(device.apn)))) : [];
    const select = $('networkTestInterface'), previous = select.value;
    const optionsChanged = JSON.stringify(links.map(d => [d.interface,d.kind])) !==
      JSON.stringify(this.networkTestLinks?.map(d => [d.interface,d.kind]));
    this.networkTestLinks = links;
    if (optionsChanged) {
      select.replaceChildren(...links.map(({interface:name,kind}) =>
        new Option(name + (kind === 'cellular' ? ' · 蜂窝数据' : ''), name)));
      if (!links.length) select.append(new Option('暂无可测试链路', ''));
      if (links.some(link => link.interface === previous)) select.value = previous;
      else $('networkTestCellular').checked = false;
    }
    const state = $('networkTestState');
    if (!this.networkTestJob && !links.length) {
      state.textContent = '不可用';
      $('networkTestResult').textContent = '等待设备报告已连接且具备 IPv4 和 DNS 的接口。';
    } else if (links.length && state.textContent === '不可用') {
      state.textContent = '待命';
      $('networkTestResult').textContent = '选择链路后开始测试。';
    }
    this.updateNetworkTestControls();
  }

  selectedNetworkTestLink() {
    return this.networkTestLinks?.find(link => link.interface === $('networkTestInterface').value);
  }

  savedWifiStorageKey() {
    return 'rsh-wifi-check:'+this.api.pin+':'+this.browserKey();
  }
  async readSavedWifiCapability() {
    const epoch = this.viewEpoch, read = {};
    this.wifiCapabilityRead = read;
    const current = () => this.current(epoch) && this.activePage === 'network' && this.wifiCapabilityRead === read;
    const update = (health, loading = false) => {
      this.savedWifiAvailable = health?.saved_wifi_trial_api === true;
      this.wifiProvisioning = typeof health?.wifi_provisioning_api === 'boolean' ? health.wifi_provisioning_api : null;
      const notice = loading ? '正在读取试连能力…' : this.wifiEntryNotice();
      $('wifiCapability').textContent = this.wifiProvisioning ? '选择网络后可试连并保存。' : notice;
      // Existing trials remain queryable independently of new-trial capability.
      const receipt = this.wifiReceipt();
      this.drawWifiEntry(receipt);
      if (!receipt && !this.wifiBusy) $('wifiTrialState').textContent = notice;
      this.renderSavedWifiTest();
    };
    update(null,true);
    let health;
    try { health = await this.readSnapshot({op:'health'},current); }
    catch { /* A missing capability must never authorize a new trial. */ }
    if (current()) {
      update(health);
      this.wifiBook?.enter(health?.wifi_preferences_api === true);
    }
  }
  renderSavedWifiTest(message) {
    let key;
    try { key = sessionStorage.getItem(this.savedWifiStorageKey()); }
    catch { $('savedWifiTest').hidden = true; return; }
    const busy = !!this.savedWifiJob;
    $('savedWifiTest').hidden = !this.savedWifiAvailable && !key;
    $('savedWifiStart').disabled = !this.savedWifiAvailable || !!key || busy || !!this.networkTestJob;
    $('savedWifiAcknowledge').hidden = !key || busy;
    if (key) $('savedWifiTest').open = true;
    $('savedWifiState').textContent = message || (busy ? '正在核对连接恢复情况…' :
      key ? '上次自检的恢复结果尚未确认。请先核对网络，勿重复启动。操作编号 '+key : '');
  }
  async startSavedWifiTest() {
    this.requireLogin();
    if (this.activePage !== 'network' || !this.savedWifiAvailable || this.savedWifiJob ||
        this.networkTestJob || sessionStorage.getItem(this.savedWifiStorageKey())) return;
    if (this.wifiBusy || this.wifiScanBusy || this.wifiReceipt() || this.apWifi.working || this.apWifi.managing ||
        this.phoneBusy() || this.phone.calls.length || this.testRunning) throw Error('请先结束通话、配网或其他测试');
    if (!confirm('确认 USB 管理连接可用，并临时重新激活当前 Wi-Fi？网页可能断开，设备会尝试恢复原连接。')) return;
    const epoch = this.viewEpoch, key = crypto.randomUUID(), slot = this.savedWifiStorageKey();
    sessionStorage.setItem(slot,key);
    this.savedWifiJob = key;
    this.wifiBusy = true;
    this.updateNetworkTestControls();
    this.renderSavedWifiTest();
    let message;
    try {
      const result = await this.api.auth({op:'wifi_trial',idempotency_key:key},18000);
      if (!this.current(epoch) || sessionStorage.getItem(slot) !== key) return;
      if (result?.schema === 1 && result.wifi_only === true && result.activation_requested === true &&
          result.rollback_verified === true && result.hardware_mutations === true && result.cellular_activation === false) {
        sessionStorage.removeItem(slot);
        message = '已执行 Wi-Fi 自检，设备确认已恢复原连接。';
      }
    } catch { /* An interrupted activation cannot be retried as a read. */ }
    finally {
      if (this.savedWifiJob === key) {
        this.savedWifiJob = null;
        this.wifiBusy = false;
        if (this.current(epoch)) {
          this.renderSavedWifiTest(message);
          this.updateNetworkTestControls();
        }
      }
    }
  }
  updateNetworkTestControls() {
    const link = this.selectedNetworkTestLink(), busy = !!this.networkTestJob || !!this.savedWifiJob;
    $('savedWifiStart').disabled = busy || !this.savedWifiAvailable || !$('savedWifiAcknowledge').hidden;
    const consent = $('networkTestCellular'), cellular = link?.kind === 'cellular';
    $('networkTestInterface').disabled = busy || !link;
    consent.closest('label').hidden = !cellular;
    consent.disabled = busy || !cellular;
    const canStart = !busy && !!link && (!cellular || consent.checked);
    $('networkConnectivity').disabled = $('networkDownload').disabled = !canStart;
  }

  cancelNetworkTest() {
    if (this.networkTestJob) {
      this.networkTestJob.obsolete = true;
      this.networkTestJob.controller.abort();
      $('networkTestState').textContent = '待命';
      $('networkTestResult').textContent = '已离开测试页，结果未显示。';
    }
    $('networkTestCellular').checked = false;
    this.updateNetworkTestControls();
  }

  async runNetworkTest(profile) {
    this.requireLogin();
    const link = this.selectedNetworkTestLink();
    if (this.networkTestJob || this.savedWifiJob || !link || this.activePage !== 'network') return;
    const cellular = link.kind === 'cellular';
    if (cellular && !$('networkTestCellular').checked) return;
    const epoch = this.viewEpoch, controller = new AbortController(), job = {controller,obsolete:false};
    this.networkTestJob = job;
    const current = () => this.current(epoch) && !job.obsolete;
    this.updateNetworkTestControls();
    $('networkTestState').textContent = '测试中';
    $('networkTestResult').textContent = '正在测试所选链路，最多 15 秒…';
    const timer = setTimeout(() => controller.abort(), 35000);
    try {
      const response = await fetch('/api/network/v1/test', {
        method:'POST', headers:{'Content-Type':'application/json','X-RustSimHub-Request':'2'},
        body:JSON.stringify({interface:link.interface,profile,allow_cellular:cellular,token:this.api.token}),
        credentials:'omit', cache:'no-store', redirect:'error', signal:controller.signal
      });
      if (!response.ok) throw Error(response.status === 429 ? '测试正在运行或需间隔 15 秒' : '网络测试请求未获确认');
      const result = await response.json();
      if (!current()) return;
      $('networkTestResult').textContent = result.ok ? `通过 · ${result.target}\nDNS ${result.dns_ms} ms / TCP ${result.tcp_ms} ms / TLS ${result.tls_ms} ms / 首字节 ${result.first_byte_ms} ms\n接收 ${bytes(result.received_bytes)} · 本次样本 ${Number(result.sample_download_mbps).toFixed(2)} Mbps` : `未通过：${result.reason || '请求失败'}；未自动重试或切换链路`;
      $('networkTestState').textContent = result.ok ? '通过' : '未通过';
    } catch (error) {
      if (current()) {
        $('networkTestState').textContent = '未完成';
        const reason = controller.signal.aborted ? '等待测试回执超时' : error.message;
        $('networkTestResult').textContent = `${reason}；未自动重试`;
      }
    } finally {
      clearTimeout(timer);
      this.networkTestJob = null;
      $('networkTestCellular').checked = false;
      this.updateNetworkTestControls();
    }
  }

  needsOwnerLogin(error) {
    return ['denied','owner_reauthentication_required'].includes(error?.coreCode) ||
      [401,403].includes(error?.httpStatus);
  }

  async loadSecurityPage() {
    // Avoid two authorization checks competing for the same Core lock.
    const epoch = this.viewEpoch;
    await this.clientsPanel.refresh();
    if (this.current(epoch) && this.activePage==='security') await this.readAirsim();
  }

  async copyClientKey() { await this.copyText($('clientPublicKey').textContent, '浏览器公钥已复制'); }

  resetAirsim() {
    this.airsimView++;
    this.airsimStatus = null;
    this.airsimStale = false;
    this.clearAirsimTicket();
    $('airsimPairs').replaceChildren();
    $('airsimState').textContent = '未读取';
    $('airsimFeedback').textContent = '';
    this.updateAirsimControls();
  }

  updateAirsimControls() {
    const status = this.airsimStatus, busy = !!this.airsimJob;
    const locked = busy || this.airsimStale;
    $('airsimRead').disabled = busy;
    $('airsimRate').disabled = locked || !status;
    $('airsimEnable').hidden = status?.enabled !== false;
    $('airsimEnable').disabled = locked;
    for (const id of ['airsimSaveRate','airsimPair','airsimDisable']) {
      $(id).hidden = status?.enabled !== true;
      $(id).disabled = locked;
    }
    $('airsimPair').disabled = locked || !!this.airsimPairing;
    $('airsimClosePairing').disabled = locked;
    $$('[data-airsim-revoke]').forEach(button => { button.disabled = locked || !status; });
  }

  renderAirsim(value, keepRate = false) {
    const status = checkedAirsimStatus(value), rate = $('airsimRate');
    if (!keepRate || !this.airsimStatus || rate.value === String(this.airsimStatus.pcm_rate)) {
      rate.value = String(status.pcm_rate);
    }
    this.airsimStatus = status;
    this.airsimStale = false;
    $('airsimState').textContent = status.enabled ? '已启用' : '未启用';
    if (!status.enabled || !(status.window_seconds > 0)) {
      this.clearAirsimTicket();
    } else if (!this.airsimPairing) {
      this.showAirsimOpenWindow(status.window_seconds);
    }
    $('airsimPairs').innerHTML = status.pairings.map(pair => {
      const hint = text(pair.device_hint, '').slice(0, 8);
      const seen = new Date(pair.last_seen_ms);
      const details = [text(pair.last_peer, '').slice(0, 45),
        typeof pair.last_seen_ms === 'number' && pair.last_seen_ms > 0 && Number.isFinite(seen.getTime()) ?
          '最近连接 ' + seen.toLocaleString('zh-CN') : ''].filter(Boolean).join(' · ');
      return `<div class="airsim-row"><div><strong>iPhone${hint ? ' …'+escapeHtml(hint) : ''}</strong><small>${escapeHtml(details || '已配对')}</small></div><button type="button" class="button secondary" data-airsim-revoke="${pair.id}">解除配对</button></div>`;
    }).join('') || '<div class="empty-note">没有已配对的 iPhone</div>';
    $$('[data-airsim-revoke]').forEach(button => {
      button.onclick = () => {
        if (confirm('解除这台 iPhone 的配对？')) {
          void this.changeAirsim({op:'airsim_revoke', pairing_id:button.dataset.airsimRevoke});
        }
      };
    });
    $('airsimFeedback').textContent = `已读取设备状态 · ${status.pairings.length} 台已配对`;
    this.updateAirsimControls();
  }

  async runAirsim(reading, action) {
    if (this.airsimJob || (!reading && this.airsimStale) || !this.real || this.activePage !== 'security') return;
    const view = this.airsimView, epoch = this.viewEpoch;
    const current = () => this.current(epoch) && this.airsimView === view && this.activePage === 'security';
    this.airsimJob = true;
    this.updateAirsimControls();
    $('airsimFeedback').textContent = reading ? '正在读取配对状态…' : '正在核对操作结果…';
    try {
      await action(current);
    } catch (error) {
      if (!current()) return;
      const denied = this.needsOwnerLogin(error);
      this.airsimStale = reading && !denied && !!this.airsimStatus;
      if (this.airsimStale) {
        $('airsimState').textContent = '等待刷新';
        $('airsimFeedback').textContent = '暂未读取到最新状态，显示上次的配对记录。刷新后可继续操作。';
        return;
      }
      this.airsimStatus = null;
      this.clearAirsimTicket();
      $('airsimPairs').replaceChildren();
      if (denied) $('clientsReauth').hidden = false;
      $('airsimState').textContent = '状态待确认';
      $('airsimFeedback').textContent = denied ?
        '操作未获授权，请在配对审批中重新验证所有者身份后核对状态。' :
        reading ? '暂时无法读取状态，请稍后刷新。' : '操作结果未确认，请先读取状态核对。';
    } finally {
      this.airsimJob = false;
      this.updateAirsimControls();
      if (!current() && this.real && this.activePage === 'security') void this.readAirsim();
    }
  }

  readAirsim() {
    return this.runAirsim(true, async current => {
      const status = await this.readSnapshot({op:'airsim_status'}, current);
      if (current()) this.renderAirsim(status, true);
    });
  }

  changeAirsim(command) {
    return this.runAirsim(false, async current => {
      const result = await this.api.auth(command);
      if (!current()) return;
      if (command.op === 'airsim_revoke') {
        if (typeof result?.revoked !== 'boolean') throw Error('解除配对回执无效');
        const status = await this.readSnapshot({op:'airsim_status'}, current);
        if (!current()) return;
        this.renderAirsim(status);
        if (!result.revoked) $('airsimFeedback').textContent = '设备未确认解除配对，已重新读取列表。';
      } else {
        this.renderAirsim(result);
      }
    });
  }

  configureAirsim(enabled) {
    if (!this.airsimStatus || (!enabled && !confirm('停用 AirSIM 直连？已连接的 iPhone 会立即断开。'))) return;
    return this.changeAirsim({op:'airsim_configure', enabled, pcm_rate:Number($('airsimRate').value)});
  }

  clearAirsimTicket() {
    clearInterval(this.airsimPairingTimer);
    this.airsimPairingTimer = null;
    this.airsimPairing = null;
    $('airsimPairingCode').hidden = false;
    $('airsimPairingCode').textContent = '—';
    $('airsimPairingMeta').textContent = '';
    $('airsimPairingTicket').hidden = true;
  }

  showAirsimOpenWindow(windowSeconds) {
    clearInterval(this.airsimPairingTimer);
    const secondsTotal = Math.max(1, Math.min(120, Math.round(windowSeconds)));
    const deadline = performance.now() + secondsTotal * 1000;
    const view = this.airsimView, epoch = this.viewEpoch;
    const current = () => this.current(epoch) && this.airsimView === view && this.activePage === 'security';
    $('airsimPairingTicket').hidden = false;
    $('airsimPairingCode').hidden = true;
    const tick = () => {
      if (!current() || this.airsimPairing) return;
      const left = Math.ceil((deadline - performance.now()) / 1000);
      if (left <= 0) {
        this.clearAirsimTicket();
        this.updateAirsimControls();
        void this.readAirsim();
        return;
      }
      $('airsimPairingMeta').textContent = `配对窗口已打开，剩余 ${left} 秒（配对码仅在开窗时显示一次，可直接关闭窗口）。`;
    };
    this.airsimPairingTimer = setInterval(tick, 1000);
    tick();
  }

  openAirsimPairing() {
    if (this.airsimStatus?.enabled !== true || this.airsimPairing) return;
    return this.runAirsim(false, async current => {
      const started = performance.now();
      const ticket = await this.api.auth({op:'airsim_open_pairing'});
      if (!current()) return;
      const duration = airsimPairingLifetime(ticket);
      const now = performance.now();
      const deadline = (ticket.expires_in_seconds === undefined ? now : started) + duration;
      if (deadline <= now) throw Error('配对窗口已到期，请读取设备状态。');
      clearInterval(this.airsimPairingTimer);
      this.airsimPairing = ticket;
      $('airsimPairingTicket').hidden = false;
      $('airsimPairingCode').hidden = false;
      $('airsimPairingCode').textContent = ticket.code;
      $('airsimFeedback').textContent = '配对窗口已打开。';
      let nextRead = now + 5000;
      const tick = () => {
        const now = performance.now();
        const seconds = Math.ceil((deadline - now) / 1000);
        if (!current() || seconds <= 0) {
          this.clearAirsimTicket();
          this.updateAirsimControls();
          if (current()) void this.readAirsim();
          return;
        }
        $('airsimPairingMeta').textContent = `在 AirSIM 中输入私网地址 ${location.hostname}、端口 ${ticket.pairing_port} 和配对码。剩余 ${seconds} 秒。`;
        if (now >= nextRead && !document.hidden) {
          nextRead = now + 5000;
          void this.readAirsim();
        }
      };
      this.airsimPairingTimer = setInterval(tick, 1000);
      tick();
    });
  }

  async readGnss() {
    if (!this.real || this.activePage !== 'gnss' || this.gnssJob) return;
    const epoch = this.viewEpoch, job = {};
    this.gnssJob = job;
    const current = () => this.current(epoch) && this.gnssJob === job && this.activePage === 'gnss';
    $('gnssRefresh').disabled = true;
    this.renderGnss(null);
    try {
      const value = await this.readSnapshot({op:'gnss_status'},current);
      if (!current()) return;
      const valid = value?.schema === 1 && value.available === true &&
        ['raw','nmea','unmanaged'].every(key => typeof value[key] === 'boolean' &&
          typeof value[key+'_enabled'] === 'boolean' && (!value[key+'_enabled'] || value[key]));
      this.renderGnss(valid ? value : null, '设备暂未返回有效的接收器状态，请稍后刷新。');
    } catch (error) {
      if (!current()) return;
      const denied = this.needsOwnerLogin(error);
      const unsupported = ['unsupported','invalid'].includes(error?.coreCode) || [400,404].includes(error?.httpStatus);
      this.renderGnss(null,denied ? '设备拒绝了读取请求，请使用所有者账户查看。' :
        unsupported ? '当前固件未提供接收器状态接口。' : '读取失败，请检查设备连接后刷新。');
    } finally {
      if (this.gnssJob === job) {
        this.gnssJob = null;
        $('gnssRefresh').disabled = false;
      }
    }
  }

  renderGnss(value,notice = '') {
    const supported = value && (value.raw || value.nmea || value.unmanaged);
    const enabled = value && (value.raw_enabled || value.nmea_enabled || value.unmanaged_enabled);
    $('gnssCard').dataset.state = !value ? 'unknown' : enabled ? 'enabled' : 'inactive';
    $('gnssTitle').textContent = !value ? (notice ? '状态未确认' : '正在读取') :
      enabled ? '定位来源已开启' : supported ? '支持定位，尚未开启' : '未报告卫星定位能力';
    $('gnssDescription').textContent = !value ? (notice || '正在读取接收器状态…') : enabled ?
      '接收器已启用。当前仅能查看数据来源，无法确认是否已取得卫星定位。' :
      supported ? '调制解调器支持卫星定位，当前没有启用定位来源。' :
      '调制解调器未报告可用的卫星定位来源。';
    for (const [key,id] of [['raw','gnssRaw'],['nmea','gnssNmea'],['unmanaged','gnssExternal']]) {
      const active = value?.[key+'_enabled'] === true;
      $(id).dataset.enabled = String(active);
      $(id).textContent = !value ? '—' : active ? '已开启' : value[key] ? '未开启' : '不支持';
    }
    $('gnssExternalRow').hidden = !value?.unmanaged;
    const seconds = value?.refresh_seconds;
    $('gnssInterval').textContent = (value?.raw || value?.nmea) && Number.isInteger(seconds) &&
      seconds >= 0 && seconds <= 0xffffffff ? (seconds === 0 ? '每次上报' : seconds+' 秒') : '—';
    $('gnssChecked').textContent = value ? '读取于 '+new Date().toLocaleTimeString('zh-CN',{hour12:false}) : '尚无有效读数';
  }

  resetProcesses() {
    this.processJob = null;
    this.processes = null;
    this.processSample = null;
    this.processTruncated = false;
    this.processSkipped = 0;
    this.processPage = 1;
    $('processPager').hidden = true;
    $('processRows').replaceChildren();
    $('processRows').closest('table').hidden = true;
    $('processState').textContent = '';
    $('processRefresh').disabled = false;
  }

  async readProcesses() {
    this.requireLogin();
    if (this.processJob || this.activePage !== 'processes') return;
    this.resetProcesses();
    const epoch = this.viewEpoch, job = {};
    const current = () => this.current(epoch) && this.processJob === job && this.activePage === 'processes';
    this.processJob = job;
    $('processRefresh').disabled = true;
    $('processState').textContent = '正在读取进程…';
    try {
      const value = await this.readSnapshot({op:'process_list'},current);
      if (!current()) return;
      if (!Array.isArray(value?.processes)) throw new Error('设备未提供进程列表');
      const sample = value.processes.slice(0, 240);
      this.processes = sample.filter(row => Number.isSafeInteger(row?.pid) && row.pid > 0 &&
        typeof row.name === 'string' && row.name.trim()).map(row => {
        const name = row.name.trim();
        return {
          pid:row.pid, name, state:typeof row.state === 'string' ? row.state : '',
          note:Object.hasOwn(PROCESS_NOTES,name) ? PROCESS_NOTES[name] : '',
          resident_bytes:Number.isSafeInteger(row.resident_bytes) && row.resident_bytes >= 0 ? row.resident_bytes : null
        };
      });
      this.processSkipped = sample.length - this.processes.length;
      this.processTruncated = value.truncated === true || value.processes.length > 240;
      this.processSample = new Date().toLocaleTimeString('zh-CN',{hour12:false});
      this.renderProcesses();
    } catch (error) {
      if (!current()) return;
      this.resetProcesses();
      $('processState').textContent = error?.coreCode === 'denied' || error?.httpStatus === 403 ?
        '仅所有者可以查看进程' : text(error?.message,'无法读取进程，请重试');
    } finally {
      if (this.processJob === job) {
        this.processJob = null;
        $('processRefresh').disabled = false;
      }
    }
  }

  renderProcesses(page = this.processPage) {
    if (!this.processes) return;
    const query = $('processFilter').value.trim().toLowerCase();
    const hideSleeping = $('processHideSleeping').checked;
    const matches = this.processes.filter(row => !query || String(row.pid).includes(query) ||
      row.name.toLowerCase().includes(query) || row.note.toLowerCase().includes(query));
    const rows = hideSleeping ? matches.filter(row => row.state !== 'S') : matches;
    const hidden = matches.length - rows.length;
    const sort = $('processSort').value;
    const names = sort === 'name' ? new Intl.Collator('zh-CN',{numeric:true,sensitivity:'base'}) : null;
    rows.sort((a,b) => (sort === 'memory' ? (b.resident_bytes ?? -1)-(a.resident_bytes ?? -1) :
      names ? names.compare(a.name,b.name) : 0) || a.pid-b.pid);
    const pageSize = 24;
    const pages = Math.max(1, Math.ceil(rows.length / pageSize));
    this.processPage = Math.min(Math.max(1, page), pages);
    const start = (this.processPage - 1) * pageSize;
    $('processPager').hidden = pages === 1;
    $('processPageLabel').textContent = `第 ${this.processPage} / ${pages} 页`;
    $('processPrevious').disabled = this.processPage === 1;
    $('processNext').disabled = this.processPage === pages;
    const found = pages === 1 ? `显示 ${rows.length} 个进程` :
      `显示第 ${start + 1}–${Math.min(start + pageSize, rows.length)} 项，共 ${rows.length} 个进程`;
    const count = !this.processes.length ? '当前没有可显示的进程' :
      rows.length ? found + (hidden ? ` · 已隐藏 ${hidden} 个休眠进程` : '') :
      hidden ? `已隐藏 ${hidden} 个休眠进程，取消勾选即可查看` :
      this.processTruncated ? `已返回的 ${this.processes.length} 个进程中无匹配` : '没有匹配的进程';
    $('processState').textContent = count + (this.processSkipped ? ` · 跳过 ${this.processSkipped} 条无效记录` : '') +
      (this.processTruncated ? ' · 设备列表已截断' : '') + ' · 采样于 ' + this.processSample;
    $('processRows').closest('table').hidden = !rows.length;
    $('processRows').replaceChildren(...rows.slice(start, start + pageSize).map(row => {
      const tr = document.createElement('tr');
      const state = Object.hasOwn(PROCESS_STATES,row.state) ? PROCESS_STATES[row.state] : '未知';
      for (const value of [row.pid, row.name, state, bytes(row.resident_bytes)]) {
        const td = document.createElement('td');
        if (tr.children.length===2 && row.state==='R') td.dataset.running='';
        td.textContent = String(value);
        if (tr.children.length===1 && row.note) {
          const note = document.createElement('div');
          note.className = 'muted';
          note.textContent = row.note;
          td.append(note);
        }
        tr.append(td);
      }
      return tr;
    }));
  }

  renderNotifications() {
    $('.notification-list').innerHTML = this.events.slice(0, 5).map(event => `<div><span class="notification-icon">${icon('bell')}</span><div><strong>${escapeHtml(event.message)}</strong><small>${event.at.toLocaleTimeString('zh-CN')}</small></div></div>`).join('') || '<div class="empty-note">本次会话没有新通知。</div>';
  }

  emit(message, tone = 'g') {
    this.events.unshift({ message, tone, at:new Date() }); this.events = this.events.slice(0, this.logLimit); this.renderEvents();
  }
  saveLogLimit() {
    const limit = $('sessionLogLimit').valueAsNumber;
    if (!Number.isInteger(limit) || limit < 1 || limit > 500) throw Error('请输入 1 至 500 之间的整数');
    if (limit < this.events.length && !confirm('降低上限会移除较早的会话日志，继续保存？')) {
      $('sessionLogLimit').value=String(this.logLimit);
      return;
    }
    try { localStorage.setItem('rustsimhub-log-limit', String(limit)); }
    catch {
      $('sessionLogLimit').value=String(this.logLimit);
      throw Error('无法保存会话日志上限，原日志已保留');
    }
    this.logLimit = limit; this.events = this.events.slice(0,limit); this.renderEvents();
    this.toast('会话日志上限已保存');
  }
  renderEvents() {
    const rows = this.events.map(entry => {
      const row = document.createElement('div');
      row.className = 'event-row ' + (entry.tone === 'b' ? 'info' : entry.tone === 'n' ? 'warn' : '');
      const dot = document.createElement('span'), label = document.createElement('strong');
      const time = document.createElement('time'), remove = document.createElement('button');
      dot.className = 'event-dot'; label.textContent = entry.message; time.textContent = entry.at.toLocaleTimeString('zh-CN');
      remove.type = 'button'; remove.className = 'button secondary'; remove.textContent = '删除';
      remove.onclick = () => { this.events = this.events.filter(item => item !== entry); this.renderEvents(); };
      row.append(dot,label,time,remove); return row;
    });
    $('eventsList').replaceChildren(...rows);
    if (!rows.length) $('eventsList').textContent = '本次会话还没有日志';
    $('sessionLogClear').disabled = !rows.length;
    this.renderNotifications();
  }
  appendDeviceEvents(stream, batch) {
    const names = {
      line_changed:'SIM 线路变更', line_status:'线路状态变化',
      sms_received:'收到短信', sms_deleted:'删除短信', sms_restored:'恢复短信',
      observed:'发现通话', changed:'通话状态变化', unavailable:'通话状态不可用'
    };
    const items = batch.map(event => {
      const {seq,kind}=event;
      if (typeof kind !== 'string' || !kind.trim() || kind.length > 128) throw Error('设备事件类型无效');
      return {seq,kind,label:Object.hasOwn(names,kind) ? names[kind] : kind};
    });
    // A cancelled render can be replayed from the last committed cursor.
    const previous=this.deviceEvents[stream];
    const seen=new Set(items.map(item=>item.seq));
    this.deviceEvents[stream] = items.reverse().concat(previous.filter(item=>!seen.has(item.seq))).slice(0,256);
    try { this.renderDeviceEvents(); }
    catch (error) { this.deviceEvents[stream]=previous; throw error; }
  }
  renderDeviceEvents() {
    const query=$('deviceEventFilter').value.trim().toLowerCase();
    const seq=/^#?([0-9]+)$/.exec(query)?.[1];
    for (const stream of ['sms','calls']) {
      const list = $(stream+'DeviceEvents'), empty = $(stream+'DeviceEventsEmpty');
      const entries=this.deviceEvents[stream].filter(entry=>seq!==undefined ? entry.seq===seq :
        entry.label.toLowerCase().includes(query) || entry.kind.toLowerCase().includes(query));
      list.replaceChildren(...entries.map(entry => {
        const row = document.createElement('li'), sequence = document.createElement('span');
        row.textContent = entry.label;
        sequence.textContent = '#'+entry.seq;row.append(sequence);return row;
      }));
      list.hidden = !list.children.length;
      const failed=this.deviceEventFailures[stream];
      empty.hidden = !list.hidden && !failed;
      empty.textContent = failed ? (list.hidden?'读取失败，本次未更新':'读取失败，以下为上次读取的记录') :
        query?'已读取的事件中无匹配':'暂无已读取的事件';
    }
  }
  async readDeviceEvents() {
    if (!this.real || this.eventSync.active) return;
    const epoch = this.viewEpoch, generation=this.eventSync.generation;
    const current=()=>this.current(epoch)&&generation===this.eventSync.generation;
    $('eventsRefresh').disabled = $('eventsRestart').disabled = true;
    $('eventSyncState').textContent = '正在读取设备事件…';
    try {
      const {sms,calls} = await this.eventSync.run({independent:true});
      if (!current()) return;
      this.deviceEventFailures={sms:'error' in sms,calls:'error' in calls};
      const counts=[], failures=[];
      if ('error' in sms) failures.push('短信与线路');
      else {
        const lines=this.deviceEvents.sms.slice(0,sms.count).filter(e=>e.kind==='line_changed'||e.kind==='line_status').length;
        counts.push(`${sms.count-lines} 条短信事件`);
        if (lines) counts.push(`${lines} 条线路事件`);
      }
      if ('error' in calls) failures.push('通话');
      else counts.push(`${calls.count} 条通话事件`);
      this.renderDeviceEvents();
      const progress=counts.length ? '本次读取 '+counts.join('、')+'。' : '';
      const more=sms.more||calls.more;
      let failure='';
      if (failures.length) {
        const denied=[sms.error,calls.error].some(e=>e?.coreCode==='denied'||e?.httpStatus===403);
        failure=failures.join('、')+'事件读取失败，'+(denied?'请核对权限后重试。':'请重试。')+
          '设备事件库变更后请从头读取。';
      }
      $('eventSyncState').textContent=progress+failure+(more?'可继续读取下一批。':failure?'':'已读到当前末尾。');
    } catch (error) {
      if (current()) $('eventSyncState').textContent = `读取未完成：${error.message}。请重试。`;
    } finally {
      if (current()) $('eventsRefresh').disabled = $('eventsRestart').disabled = false;
    }
  }

  async saveTestCall(value) {
    const epoch = this.testEpoch, old = this.pendingOperation;
    const next = value && {...value,created_at:old?.id === value.id ? old.created_at : new Date().toISOString()};
    this.requireCurrent(epoch);
    await this.writeOperation(next);
    this.pendingOperation = next;
    this.renderPendingOperation();
  }
  communicationTestHold(kind) {
    const phone = ['outgoing','incoming'].includes(kind);
    if (!phone && kind !== 'sms') return '';
    const hold = phone ? this.communicationHold() || this.phone.controlHold : this.smsHold();
    if (hold) return hold;
    // Older devices can omit registration. Only explicit restrictions block
    // the test here. Device-side checks still apply after confirmation.
    const registration = this.line?.radio?.registration;
    if (registrationLabels.has(registration) && !isRegistered(registration))
      return 'SIM '+registrationLabels.get(registration)+'，请等待注册';
    if (phone && ['home-sms-only','roaming-sms-only'].includes(registration))
      return '当前网络仅支持短信';
    return phone && !this.mediaAvailable ? '设备暂未提供浏览器通话音频' : '';
  }
  updateTestButtons() {
    for (const button of $$('[data-test]')) {
      const kind=button.dataset.test, phone=['outgoing','incoming'].includes(kind);
      const hold=this.communicationTestHold(kind);
      const hint=(phone || kind==='sms') && button.querySelector?.('small');
      if (hint) {
        button.dataset.testHint ??= hint.textContent;
        hint.textContent=hold || button.dataset.testHint;
      }
      button.disabled=this.testRunning || !!hold;
      if (phone||kind==='sms') button.title=hold;
    }
    $('testStop').disabled = !['outgoing','incoming'].includes(this.testTask);
  }
  async readTestCapabilities() {
    const epoch = this.viewEpoch, gen = (this.mediaCapGen = (this.mediaCapGen || 0) + 1);
    this.updateTestButtons();
    let available = false, known = false, relay = false;
    try {
      const response = await fetch('/api/media/capabilities',{credentials:'omit',cache:'no-store',redirect:'error'});
      const result = await response.json();
      known = response.ok && result.protocol === 1;
      available = known && result.enabled === true;
      relay = available && result.remote_relay === true;
    } catch {}
    if (!this.current(epoch) || gen !== this.mediaCapGen) return;
    this.mediaCapabilityKnown = known;
    this.mediaAvailable = available;
    this.audio.relayAvailable = relay;
    $('phoneRoute').hidden = !relay;
    if (!relay) { $('phoneRouteKind').value = 'auto'; this.audio.setRoute('auto'); }
    $('phone-media').textContent = available ? '拨号或接听前需允许麦克风。' : '设备暂未提供浏览器通话音频。';
    $('testMediaState').textContent = available ? '设备支持浏览器通话音频' : '设备暂未提供浏览器通话音频，拨出和来电测试不可用。';
    this.updateTestButtons();
    this.renderServiceHealth();
  }
  async runTest(kind) {
    this.requireLogin();
    if (this.testRunning) return;
    const phone = ['outgoing','incoming'].includes(kind);
    const blocked = this.communicationTestHold(kind) ||
      ((phone || kind === 'sms') && !this.canStartSms() && '请先在下方核对原操作，确认后再开始新测试') ||
      (kind !== 'check' && (this.phoneBusy() || this.phone.calls.length || this.smsBusy ||
        this.apWifi.working || this.apWifi.managing || this.wifiBusy || this.wifiReceipt()) && '请先结束正在进行的通话或配网操作');
    if (blocked) {
      $('testState').textContent = '未开始';
      $('testReport').textContent = blocked;
      throw Error(blocked);
    }
    if (kind === 'sms' && !confirm('向 10010 发送一次 CXYE 查询余额？')) return;
    if (kind === 'forwarding' && !confirm('向已配置的 Bark 目标发送一次合成测试通知？')) return;
    if (phone && !confirm(kind === 'incoming' ? '开始等候并接听本次新来电？' : '拨打 10010 并在约 30 秒后自动挂断？')) return;
    const epoch = this.viewEpoch;
    this.testEpoch = epoch;
    this.stopTestRequested = false;
    this.testTask = kind;
    this.testRunning = true;
    this.phone.render();
    this.updateTestButtons();
    $('testState').textContent = '进行中';
    $('testReport').textContent = '正在读取设备状态…';
    let outcome;
    try {
      if (kind === 'check') {
        const health = await this.api.auth({op:'health'});
        const line = await this.api.auth({op:'line_status'});
        const system = await this.api.auth({op:'system_status'});
        this.requireCurrent(epoch);
        this.smsCapability={epoch,pending:false,disabled:health.messaging_api===false};
        this.onSmsChange?.();
        $('testReport').textContent = [health.ok === true ? '设备健康检查通过' : '设备健康状态未确认',
          'SIM：'+(LINE[line.status] || '状态未知'),'固件版本：'+(firmwareVersion(system) || '未报告')].join('\n');
      } else if (kind === 'forwarding') {
        await this.quickTest.run();
      } else if (kind === 'sms' || phone) {
        await this.restorePendingOperation();
        this.requireCurrent(epoch);
        if (!this.canStartSms())
          throw Error('请先在下方核对原操作，确认后再开始新测试');
        // CallTest.start requests a microphone immediately. Recheck the device
        // after confirmation, before handing over to the audio controller.
        if (phone && !this.stopTestRequested) {
          const status = await this.api.auth({op:'call_status'}).catch(error => {
            if (this.current(epoch)) this.renderCallStatus({available:false});
            throw error;
          });
          this.requireCurrent(epoch);
          this.renderCallStatus(status);
          const hold = this.communicationTestHold(kind);
          if (hold) throw Error(hold);
        }
        if (phone && this.stopTestRequested) $('testReport').textContent = '已停止通话测试。';
        else if (phone) {
          await this.callTest.start(kind);
          outcome = this.callTest.outcome;
        }
        else {
          await this.sendSms('10010','CXYE',true);
          this.requireCurrent(epoch);
          $('testReport').textContent = '测试短信已提交一次。运营商回复可在短信页查看。';
          await this.refreshLists();
        }
      }
      if (this.current(epoch)) {
        $('testState').textContent = !phone ? '已结束' :
          !this.canStartSms() || outcome?.uncertain ? '待核对' :
          outcome?.failed ? '未通过' : this.stopTestRequested ? '已停止' : '已结束';
      }
    } catch (error) {
      if (this.current(epoch)) {
        $('testReport').textContent = error.message;
        $('testState').textContent = '待核对';
      }
    } finally {
      this.testRunning = false;
      this.testTask = null;
      this.phone.render();
      this.updateTestButtons();
    }
  }

  renderReceipt(receipt) {
    $('receiptResult').textContent = `操作 ID：${receipt.id}\n线路代次：${receipt.line}\n状态：${receiptLabels[receipt.state]}`;
  }

  async queryReceipt() {
    this.requireLogin();
    if (this.receiptQuerying || this.activePage !== 'tools') return;
    const idInput = $('receiptId'), typeInput = $('receiptType'), button = $('receiptQuery');
    const id = idInput.value.trim().toLowerCase(), type = typeInput.value;
    if (!smsId.test(id)) {
      $('receiptResult').textContent = '请填写有效的原操作 ID。';
      idInput.focus();
      return;
    }
    const check = {sms_operation:smsOperation,call_operation:checkedCallOperation}[type];
    if (!check) return;
    const epoch = this.viewEpoch, view = this.receiptView;
    const current = () => this.current(epoch) && this.receiptView === view &&
      this.activePage === 'tools' && idInput.value.trim().toLowerCase() === id && typeInput.value === type;
    this.receiptQuerying = true;
    idInput.disabled = typeInput.disabled = button.disabled = true;
    $('receiptResult').textContent = '正在核对设备上的原操作…';
    try {
      const result = await this.readSnapshot({op:type,operation_id:id}, current);
      if (current()) this.renderReceipt(check(result,id));
    } catch (error) {
      if (current()) $('receiptResult').textContent = `回执未确认：${error.message}`;
    } finally {
      this.receiptQuerying = false;
      idInput.disabled = typeInput.disabled = button.disabled = false;
    }
  }

  diagnosticsSnapshot() {
    this.requireLogin();
    return diagnosticText({
      origin:location.origin, device_pin:this.api.pin, session:'authenticated',
      business:this.systemPrev ? 'available' : 'unknown', operation:this.pendingOperation
    });
  }

  renderDiagnostics() {
    const report = this.diagnosticsSnapshot();
    $('diagnosticsPreview').textContent = report;
    return report;
  }

  downloadDiagnostics() {
    this.downloadJson($('diagnosticsReport').open ? this.renderDiagnostics() : this.diagnosticsSnapshot(),'rustsimhub-diagnostics.json');
  }
  downloadJson(report, name) {
    this.downloadText(report+'\n',name,'application/json');
  }
  downloadText(value, name, type) {
    const url = URL.createObjectURL(new Blob([value],{type}));
    const link = document.createElement('a');
    link.href = url;
    link.download = name;
    document.body.append(link);
    try { link.click(); }
    finally {
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url),1000);
    }
  }

  async requestUsageCounts(signal) {
    // The shared count panel owns the single active request and its cancellation.
    if (this.recentUsage?.expires > Date.now() && !this.recentUsage.signal.aborted) {
      return this.recentUsage.response.clone();
    }
    const response = await fetch('/api/usage-count/v1', {
      method:'POST', headers:{ 'Content-Type':'application/json', 'X-RustSimHub-Request':'2' },
      credentials:'omit', cache:'no-store', redirect:'error', body:'{}', signal
    });
    if (response.ok && !signal.aborted) this.recentUsage = {response:response.clone(), signal, expires:Date.now()+5000};
    return response;
  }

  async copyText(value, message) {
    const ticket = this.copyNotice = {};
    this.toast.dismiss?.('clipboard');
    let copied = false;
    try {
      await navigator.clipboard.writeText(value);
      copied = true;
    } catch { /* The browser may require manual selection. */ }
    if (ticket !== this.copyNotice) return;
    this.copyNotice = null;
    this.toast(copied ? message : '复制失败，请手动选择文本', copied ? 'success' : 'info', 'clipboard');
  }
}
