// SPDX-License-Identifier: AGPL-3.0-only
import { byId, element, glyph } from './desk-elements.js';

const sections = [
  ['access', '管理入口', 'shield', '访问路径', '.path-card'],
  ['wifi', '设备 Wi-Fi', 'wifi', '管理 Wi-Fi', '.wifi-card'],
  ['upstream', 'Wi-Fi 上游', 'globe', '网络接口', '.network-details-card'],
  ['sim', 'SIM 与信号', 'sim', '查看 SIM', '#sim'],
  ['data', '蜂窝数据', 'signal', '流量限额', '#cellularStatus']
];
const reading = (status, hint, tone = 'neutral') => ({status, hint, tone});
const stateOf = value => Number.isInteger(value) ? value :
  typeof value === 'string' ? Number(/^\d{2,3}(?= |$)/.exec(value)?.[0]) : NaN;

// Report only the presence of settings. Never echo addresses, APNs, IDs or raw errors.
function hasAddress(values) {
  return Array.isArray(values) && values.some(value => {
    if (typeof value !== 'string' || value.length > 48) return false;
    if (value.includes(':') && /^[\da-f:]+$/i.test(value)) {
      try { return new URL('http://['+value+']/').hostname !== '[::]'; }
      catch { return false; }
    }
    const parts = value.split('.');
    return parts.length === 4 && parts[0] !== '0' &&
      parts.every(part => /^(?:0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255);
  });
}

function wifiReadings(sample, basic, wifi) {
  const source = sample || (basic?.schema === 1 ? basic : null);
  const devices = Array.isArray(source?.devices) ? source.devices.filter(d => d?.kind === 'wifi') : [];
  const link = devices.find(d => stateOf(d.state) === 100) || devices[0];
  const state = stateOf(link?.state);
  let local = reading('未报告', '等待设备返回无线接口状态。');
  let upstream = reading('上游未知', '还没有可用的 Wi-Fi 网关和 DNS 信息。');
  if (!sample && (source?.wifi_enabled === false || source?.networking === false)) {
    local = reading('已关闭', '如需无线连接，请先核对设备的网络开关。');
  } else if (state === 100 || (!link && wifi?.connected === true)) {
    local = reading('已连接', '切换网络前，请保留当前管理入口。', 'ok');
    const gateway = hasAddress([link?.gateway_ipv4, link?.gateway_ipv6]);
    const dns = hasAddress(link?.dns_ipv4) || hasAddress(link?.dns_ipv6);
    if (gateway && dns) upstream = reading('有网关和 DNS', '外网可用性未知。解析异常时可核对路由器下发的 DNS。');
    else if (gateway) upstream = reading('未报告 DNS', '已报告网关。若域名无法访问，请核对 DNS 设置。');
    else if (dns) upstream = reading('未报告网关', '已报告 DNS。若无法上网，请核对路由器的网关设置。');
    else if (!sample) upstream = reading('上游未知', '基础状态未提供网关和 DNS。');
  } else if (state === 30 || (!link && wifi?.connected === false)) {
    local = reading('未连接', '如需 Wi-Fi，请检查路由器和已保存网络的优先级。', 'warn');
  } else if (state === 20 || state === 120) {
    local = reading(state === 20 ? '接口不可用' : '连接失败', '请核对无线开关、网络名称及密码。', 'warn');
  } else if ([40,50,60,70,80,90,110].includes(state)) {
    local = reading(state === 110 ? '正在断开' : '连接中', '请等待状态更新，避免重复提交配网操作。');
  }
  return {wifi:local, upstream};
}

function simReading(line, monitor, elapsed) {
  switch (line?.status) {
    case 'absent': return reading('未检测到卡', '检查 SIM 是否装好。无线管理不依赖 SIM。', 'warn');
    case 'locked': return reading('已锁定', '先核对 PIN 或 PUK 剩余次数，避免连续尝试。', 'warn');
    case 'unavailable': return reading('暂不可用', '请等待调制解调器恢复，再查看 SIM 状态。');
    case 'observing': return reading('正在识别', '请等待设备确认当前 SIM。');
    case 'ready': break;
    default: return reading('未报告', '等待设备返回 SIM 状态。');
  }
  const radio = elapsed <= 15 ? line.radio : null;
  const cellular = monitor?.available === true ? monitor : null;
  const reg = radio?.registration || cellular?.registration;
  if (reg === 'denied') return reading('注册被拒绝', '请向运营商核对卡状态和服务范围。', 'warn');
  if (reg === 'searching' || reg === 'idle') return reading(reg === 'idle' ? '未注册' : '搜索中', '检查覆盖范围，等待 SIM 注册。');
  if (['emergency-only','attached-rlos'].includes(reg)) return reading('服务受限', '请查看驻网状态并核对运营商覆盖。', 'warn');
  if (['home-sms-only','roaming-sms-only'].includes(reg)) return reading('仅短信', '当前注册仅支持短信，请核对语音服务。', 'warn');
  const roaming = reg === 'roaming' || reg === 'roaming-csfb-not-preferred';
  const registered = roaming || reg === 'home' || reg === 'home-csfb-not-preferred';
  const label = roaming ? '漫游中' : registered ? '已注册' : '卡已就绪';
  const signal = radio?.signal_percent ?? (cellular?.signal_recent === true ? cellular.signal_percent : null);
  const valid = Number.isFinite(signal) && signal >= 0 && signal <= 100 && radio?.signal_recent !== false;
  const weak = valid && Math.round(signal) < 25;
  const hint = weak ? '信号较弱，试着将设备移到遮挡较少的位置。' :
    roaming ? '设备正在漫游，请核对套餐和漫游策略。' :
    !registered ? '运营商注册状态待确认。' : !valid ? '暂未收到近期信号读数。' : '语音服务请另行查看 IMS 注册状态。';
  return reading(label + (valid ? ' · '+Math.round(signal)+'%' : ''), hint, weak ? 'warn' : 'ok');
}

function dataReading(line, sample, state) {
  if (line?.status === 'absent') return reading('无卡', '未检测到 SIM，普通蜂窝数据不可用。');
  if (line?.status === 'locked') return reading('卡已锁定', '请先核对 SIM 锁定状态。');
  if (line?.status !== 'ready') return reading('待确认', '等待 SIM 就绪后再核对数据连接。');
  const data = sample?.mobile_data;
  const enabled = data?.available === true ? data.enabled : null;
  const limited = sample?.policy?.enabled === true && sample.usage?.limit_reached === true;
  if (limited || sample?.usage?.uncertain === true) {
    const label = limited ? '已达限额' : '计量待核对';
    return reading(enabled === false ? '已关闭 · '+label : label, limited ?
      '请核对本周期用量和重置日期。' : '计量出现过中断，请核对运营商账单。', 'warn');
  }
  if (enabled === false) return reading('已关闭', '普通数据已关闭。电话与短信状态请查看 SIM。');
  if (enabled === true || state === 'on')
    return reading('已连接', '此连接可能产生流量，请留意本周期用量。', 'ok');
  if (state === 'off') return reading('未连接', '未发现普通数据连接。电话与短信状态请查看 SIM。');
  return reading('未报告', '普通数据开关未知，请单独核对。');
}

function sampleAge(network) {
  const seconds = network?.sample_age_seconds;
  if (seconds === undefined) return 0;
  return Number.isSafeInteger(seconds) && seconds >= 0 ? seconds : Infinity;
}

// Only consume the workspace's line-filtered observations. A successful local
// request says nothing about the Internet, USB forwarding or DNS resolution.
export function connectionReport({responded, offline, expired, protocol, network, basic, wifi, line, dataState,
  elapsed = 0, lineAge = elapsed, monitorAge = sampleAge(network) + elapsed}) {
  if (responded !== true || expired) {
    const access = offline ? reading('浏览器离线', '检查本机网络或 USB 连接，等待设备回应。', 'warn') :
      expired ? reading('状态已过期', '请检查管理连接，等待下一次设备回应。', 'warn') :
      responded === false ? reading('设备未响应', '核对设备供电、管理地址及本机连接。', 'warn') :
      reading('等待读取', '正在等待设备状态。');
    const unknown = reading('待确认', '等待设备返回新状态。');
    return {headline:access.status, access, wifi:unknown, upstream:unknown, sim:unknown, data:unknown};
  }
  const transport = protocol === 'https:' ? 'HTTPS' : protocol === 'http:' ? 'HTTP' : '';
  const access = reading('设备已响应', (transport ? transport+' ' : '')+'管理会话可达。外网可用性未知。', 'ok');
  const sample = network?.available === true && monitorAge >= 0 && monitorAge <= 30 ? network : null;
  const links = wifiReadings(sample, basic, wifi);
  const sim = simReading(line, monitorAge <= 15 ? sample?.cellular : null, lineAge);
  const data = dataReading(line, sample, (sample || basic?.schema === 1) ? dataState : null);
  const headline = links.wifi.tone === 'warn' ? 'Wi-Fi '+links.wifi.status :
    sim.tone === 'warn' ? 'SIM '+sim.status : data.tone === 'warn' ? '蜂窝数据'+data.status :
    'Wi-Fi '+links.wifi.status+' · '+sim.status+' · 数据'+(data.status === '未报告' ? '未知' : data.status);
  return {headline, access, ...links, sim, data};
}

function focusCard(selector) {
  const card = document.querySelector(selector)?.closest('.card');
  if (!card || !card.getClientRects().length) return;
  card.tabIndex = -1;
  card.focus({preventScroll:true});
  card.scrollIntoView({block:'center', behavior:'instant'});
}

export function bindLinkCheck(view) {
  const host = byId('linkCheck');
  const details = element('details', 'card link-check');
  const summary = element('summary');
  const headline = element('span', 'lc-headline');
  const mark = element('span', 'lc-mark');
  mark.append(glyph('tool'));
  summary.append(mark, element('strong', '', '连接体检'), headline, glyph('chevron'));
  const rows = element('ul', 'lc-rows');
  const cells = sections.map(([key, title, icon, label, target]) => {
    const row = element('li'), group = element('div', 'lc-group'), badge = element('span', 'lc-icon');
    const status = element('span', 'lc-status'), hint = element('span', 'lc-hint');
    const jump = element(target === '#sim' ? 'a' : 'button', 'lc-jump', label);
    if (target === '#sim') jump.href = target;
    else {
      jump.type = 'button';
      jump.addEventListener('click', () => focusCard(target));
    }
    jump.append(glyph('arrow'));
    badge.append(glyph(icon));
    group.append(badge, element('strong', '', title), status);
    row.append(group, hint, jump);
    rows.append(row);
    return {key, row, status, hint};
  });
  const footer = element('div', 'lc-footer');
  const usb = element('a', 'lc-jump', 'USB 供网设置');
  usb.href = '#settings';
  usb.append(glyph('arrow'));
  usb.addEventListener('click', event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey || event.defaultPrevented) return;
    window.addEventListener('hashchange', () => {
      if (view.real && location.hash === '#settings') focusCard('#usb-share-heading');
    }, {once:true});
  });
  footer.append(element('span', '', '未测试外网。USB 供网仅使用 Wi-Fi。'), usb);
  details.append(summary, rows, footer);
  host.replaceChildren(details);

  let poll, timer, line, lineAt;
  function render(update) {
    if (!view.real) return reset();
    const now = Date.now();
    if (line !== view.line || lineAt === undefined) {
      line = view.line;
      lineAt = now;
    }
    if (update) poll = {...update, at:now};
    clearTimeout(timer);
    const elapsed = poll ? (now - poll.at) / 1000 : 0;
    const lineAge = (now - lineAt) / 1000;
    // The workspace retains the first observation time of a repeated radio sample.
    const stamp = view.lastRadioSample;
    let monitorAge = sampleAge(view.network) + elapsed;
    if (Number.isSafeInteger(stamp?.time) && stamp.time === view.network?.sample_unix_seconds &&
        stamp.boot === (view.network.boot_id ?? '') && Number.isFinite(view.lastRadioAt)) {
      monitorAge = Math.max(monitorAge, (now - view.lastRadioAt) / 1000);
    }
    // Invalidate old samples even if the next read hangs. This is a local repaint.
    if (poll?.responded && elapsed >= 0 && elapsed <= 30) {
      const next = Math.min(...[15-monitorAge, 15-lineAge, 30-monitorAge, 30-elapsed].filter(t => t >= 0));
      timer = setTimeout(() => render(), next * 1000 + 1);
    }
    const report = connectionReport({...poll, elapsed, monitorAge, lineAge, expired:elapsed < 0 || elapsed > 30 || lineAge < 0,
      offline:navigator.onLine === false, protocol:location.protocol, network:view.network,
      wifi:view.systemPrev?.wifi, line:view.line, dataState:view.cellularDataState});
    headline.textContent = report.headline;
    for (const {key, row, status, hint} of cells) {
      row.dataset.tone = report[key].tone;
      status.textContent = report[key].status;
      hint.textContent = report[key].hint;
    }
    host.hidden = false;
  }
  function reset() {
    clearTimeout(timer);
    poll = line = lineAt = undefined;
    host.hidden = true;
    details.open = false;
    headline.textContent = '';
    for (const {row, status, hint} of cells) {
      delete row.dataset.tone;
      status.textContent = hint.textContent = '';
    }
  }
  window.addEventListener('offline', () => { poll = undefined; render(); });
  window.addEventListener('online', () => render());
  reset();
  return {render, reset};
}
