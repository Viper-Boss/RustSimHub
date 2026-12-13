// SPDX-License-Identifier: AGPL-3.0-only
import { bytes, policyInput } from '/network.js';

const $ = id => document.getElementById(id);
const policyMatches = (a,b) => a?.enabled === b.enabled && a?.limit_bytes === b.limit_bytes && a?.reset_day === b.reset_day;
const receiptKey = 'network-policy-receipt';
const maxWaitMs = 30000;
function timeLabel(value) { return typeof value === 'string' && value ? value : '—'; }
function addresses(value) { return Array.isArray(value) ? value.filter(v => typeof v === 'string' && v).join(' · ') || '—' : '—'; }
function rows(entries) {
  const list = document.createElement('dl');
  for (const [label,value] of entries) {
    const term = document.createElement('dt'), description = document.createElement('dd');
    term.textContent = label; description.textContent = value; list.append(term,description);
  }
  return list;
}

export function renderNetworkLinks(sample,basic) {
  const container = $('networkLinks'), modem = $('cellularStatus');
  const records = Array.isArray(sample?.devices) ? sample.devices.filter(item => item && typeof item === 'object').slice(0,16) : [];
  const known = sample?.available === true;
  const basicRecords = basic?.schema === 1 && Array.isArray(basic.devices) ? basic.devices.filter(item => item && typeof item === 'object').slice(0,16) : null;
  const connected = (known ? records : basicRecords || []).some(item => item.kind === 'cellular' && (item.state === 100 || String(item.state).startsWith('100 ')));
  modem.textContent = !known && !basicRecords ? '状态未确认' : connected ? '已连接' : '未连接';
  modem.classList.toggle('success',connected);
  container.replaceChildren();
  if (!known && basicRecords?.length) {
    const notice = document.createElement('p');
    notice.className = 'network-basic-note';
    notice.textContent = '当前显示基础网络状态。详细计量与流量限额暂不可用。';
    container.append(notice);
    for (const device of basicRecords) {
      const card = document.createElement('article'), title = document.createElement('h4');
      title.textContent = ({wifi:'Wi-Fi',cellular:'蜂窝数据',ethernet:'有线或 USB',loopback:'本机'})[device.kind] || '网络接口';
      card.append(title,rows([['状态',device.state === 100 ? '已连接' : '未连接'],['IPv4',addresses(device.local_ipv4)]]));
      container.append(card);
    }
    return;
  }
  if (!known || !records.length) {
    container.textContent = !known ? timeLabel(sample?.reason || '当前未取得设备网络明细。') : '没有可显示的网络接口。';
    return;
  }
  for (const device of records) {
    const card = document.createElement('article'), title = document.createElement('h4');
    title.textContent = ({wifi:'Wi-Fi',cellular:'蜂窝数据',ethernet:'有线或 USB',loopback:'本机'})[device.kind] ||
      timeLabel(device.interface || device.device);
    card.append(title,rows([
      ['接口',timeLabel(device.interface || device.device)],['状态',timeLabel(device.state)],
      ['IPv4',addresses(device.ipv4)],['IPv6',addresses(device.ipv6)],['IPv4 网关',timeLabel(device.gateway_ipv4)],
      ['IPv6 网关',timeLabel(device.gateway_ipv6)],['DNS',addresses([...(Array.isArray(device.dns_ipv4)?device.dns_ipv4:[]),...(Array.isArray(device.dns_ipv6)?device.dns_ipv6:[])])],
      ...(device.kind === 'cellular' ? [['APN',timeLabel(device.apn)]] : [['接收',bytes(device.rx_bytes)],['发送',bytes(device.tx_bytes)]])
    ]));
    container.append(card);
  }
}

export class NetworkPolicy {
  constructor({api,current,epoch,refresh,open,toast}) {
    Object.assign(this,{api,current,epoch,refresh,open,toast});
    this.reset();
  }
  reset() {
    this.saving = false;
    this.ready = false;
    this.pending = null;
    this.sample = null;
    this.message = '';
    this.render();
  }
  async restore() {
    const epoch = this.epoch();
    try {
      const record = await this.api.stored(receiptKey);
      if (!this.current(epoch)) return;
      if (record?.pin === this.api.pin && typeof record.id === 'string' && Number.isFinite(record.at)) this.pending = record;
      this.ready = true;
    } catch {
      if (this.current(epoch)) this.message = '无法读取浏览器回执。';
    }
    if (this.current(epoch)) this.render();
  }
  render() {
    const p = this.sample?.policy, u = this.sample?.usage;
    const available = this.sample?.available === true && typeof p?.enabled === 'boolean' && Number.isSafeInteger(p.limit_bytes) && p.limit_bytes > 0 && Number.isInteger(p.reset_day);
    const expired = this.pending && Date.now() - this.pending.at > maxWaitMs;
    $('limitButton').disabled = !available && !this.pending;
    $('policySave').disabled = !this.ready || !available || !!this.pending || this.saving;
    $('policyQuery').hidden = !this.pending;
    $('policyDismiss').hidden = !expired || !available;
    $('policyAckRow').hidden = u?.uncertain !== true;
    if ($('policyAckRow').hidden) $('policyAckGap').checked = false;
    $('policyAccounting').textContent = this.sample?.accounting_note || '';
    $('policyStatus').textContent = this.pending
      ? expired ? '设备尚未确认这笔设置。请核对当前设备状态后处理回执。' : '正在核对设备是否已应用这笔设置…'
      : this.message || (!available ? '当前无法读取设备流量政策。' : u?.uncertain === true ? '当前计量不确定。可核对已保存的统计值。' : '');
    $('policySummary').replaceChildren(...(available ? [rows([
      ['计量周期',u?.period_start && u?.period_end ? u.period_start+' 至 '+u.period_end+'（不含结束日，UTC+8）' : '—'],
      ['本期接收',bytes(u?.rx_bytes)],['本期发送',bytes(u?.tx_bytes)],
      ['剩余额度',u?.uncertain === false ? bytes(u.remaining_bytes) : u?.uncertain === true ? '计量不确定' : '—'],
      ['限额状态',p.enabled === false ? '已关闭' : p.enabled === true && u?.limit_reached === true ? '已阻断普通蜂窝数据' :
        p.enabled === true && u?.limit_reached === false ? '已开启' : '—'],
      ['计量状态',u?.uncertain === true ? '上次计量中断' : u?.uncertain === false ? '正常' : '—']
    ])] : []));
  }
  show() {
    const policy = this.sample?.policy;
    $('policyEnabled').checked = policy?.enabled === true;
    $('policyGb').value = policy?.limit_bytes ? String(policy.limit_bytes / 1e9) : '';
    $('policyResetDay').value = String(policy?.reset_day ?? 1);
    $('policyAckGap').checked = false;
    this.render();
    this.open();
  }
  async setRecord(next, expected, epoch) {
    await this.api.atomicStored(receiptKey, saved => {
      if (!this.current(epoch)) throw Error('设备会话已变化');
      const sameDevice = saved?.pin === this.api.pin ? saved : null;
      if ((sameDevice?.id ?? null) !== expected) throw Error('另一窗口有待核对的流量设置，请重新打开页面');
      return next;
    });
    if (!this.current(epoch)) throw Error('设备会话已变化');
    this.pending = next;
  }
  async observe(sample) {
    this.sample = sample; this.render();
    const pending = this.pending, epoch = this.epoch();
    if (!pending || this.saving || sample?.available !== true || sample.last_request_id !== pending.id ||
        !policyMatches(sample.policy,pending.policy) || sample.policy_applied !== true ||
        (pending.ack && sample.usage?.uncertain !== false)) return;
    this.saving = true;
    try {
      await this.setRecord(null,pending.id,epoch);
      this.message = '设备已应用流量限额。';
      this.toast(this.message);
    } catch (error) { if (this.current(epoch)) this.message = error.message; }
    finally { if (this.current(epoch)) { this.saving = false; this.render(); } }
  }
  async save() {
    if ($('policySave').disabled) return;
    const epoch = this.epoch(), snapshot = this.sample;
    const policy = policyInput($('policyEnabled').checked,$('policyGb').value,$('policyResetDay').value);
    const ack = snapshot.usage?.uncertain === true && $('policyAckGap').checked;
    const record = {id:crypto.randomUUID(),pin:this.api.pin,at:Date.now(),policy,ack};
    this.saving = true; this.message = ''; this.render();
    try {
      await this.setRecord(record,null,epoch);
      const result = await this.api.auth({op:'set_network_policy',request_id:record.id,...policy,acknowledge_meter_gap:ack});
      if (!this.current(epoch)) return;
      if (result?.state !== 'pending' || result.request_id !== record.id || result.apn_activated !== false)
        throw Error('设备回执格式有误，请查询原状态');
    } catch (error) {
      if (!this.current(epoch)) return;
      if (this.pending !== record || error?.coreCode !== 'owner_reauthentication_required') {
        this.toast(error.message,'info');
      } else {
        // Core checks the owner's recent authentication before publishing this request.
        try {
          await this.setRecord(null,record.id,epoch);
          if (this.current(epoch)) this.message = '设备未接收这笔设置。请回到网络页，点击「验证所有者身份」后再保存。';
        } catch (storageError) {
          if (this.current(epoch)) this.toast(storageError.message,'info');
        }
      }
    } finally { if (this.current(epoch)) { this.saving = false; this.render(); } }
    if (this.current(epoch) && this.pending === record) await this.refresh();
  }
  async dismiss() {
    const pending = this.pending, epoch = this.epoch();
    if (!pending || this.saving || $('policyDismiss').hidden || !confirm('保留设备当前政策，并关闭这笔未确认的浏览器回执？')) return;
    // Re-read the device before clearing the old journal; never send a write here.
    const previous = this.sample;
    await this.refresh();
    if (!this.current(epoch) || this.pending !== pending || this.sample === previous || this.sample?.available !== true) return;
    await this.setRecord(null,pending.id,epoch);
    this.message = '已按设备现有状态关闭浏览器回执。';
    this.render();
  }
}
