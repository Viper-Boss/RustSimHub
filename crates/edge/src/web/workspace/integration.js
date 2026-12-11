import { bindUsbShare } from '/usb-share.js';
import { clientsInput, pendingInput, scopeText } from '/clients.js';
// SPDX-License-Identifier: AGPL-3.0-only
import { UpdatePackage } from '/update-package.js';
import { diagnosticText } from '/diagnostics.js';
import { AudioLink } from '/media.js';

const $ = selector => selector.startsWith('.') || selector.startsWith('[') || selector.startsWith('#') ? document.querySelector(selector) : document.getElementById(selector);
const $$ = selector => [...document.querySelectorAll(selector)];
const text = (value, fallback = '—') => typeof value === 'string' && value.trim() ? value.trim() : fallback;
const finite = value => typeof value === 'number' && Number.isFinite(value) ? value : null;
const bytes = value => { let n = finite(value); if (n === null || n < 0) return '—'; const units = ['B','KB','MB','GB','TB']; let i = 0; while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; } return `${n.toFixed(i ? 2 : 0)} ${units[i]}`; };
const rate = value => { const n = finite(value); return n === null || n < 0 ? '—' : `${(n * 8 / 1e6).toFixed(2)} Mbps`; };
const uptime = value => { const n = finite(value); if (n === null || n < 0) return '—'; const p = x => String(x).padStart(2, '0'); return `${Math.floor(n / 86400)} 天 ${p(Math.floor(n / 3600) % 24)}:${p(Math.floor(n / 60) % 60)}:${p(Math.floor(n) % 60)}`; };
const escapeHtml = value => String(value).replace(/[&<>'"]/g, c => ({ '&':'&amp;','<':'&lt;','>':'&gt;',"'":'&#39;','"':'&quot;' }[c]));
const icon = name => `<svg class="i" aria-hidden="true"><use href="#i-${name}"/></svg>`;
const LINE = { ready:'SIM 就绪', locked:'SIM 已锁定', absent:'未插 SIM', unavailable:'SIM 不可用' };
const CALL_STATES = { outgoing_pending:'准备拨出', dialing:'正在拨号', ringing_out:'对方振铃', ringing_in:'来电振铃', active:'通话中', held:'保持中', waiting:'等待中', ended:'已结束', reconciling:'状态核对中' };

export class DeviceIntegration {
  constructor({ api, toast, openModal, closeModal, onAuthenticated, renderMessages, renderCalls, renderWifi, renderRules, renderSessions, getMessages, getCalls, getWifiNetworks, getRules }) {
    Object.assign(this, { api, toast, openModal, closeModal, onAuthenticated, renderMessages, renderCalls, renderWifi, renderRules, renderSessions, getMessages, getCalls, getWifiNetworks, getRules });
    this.real = false;
    this.events = [];
    this.systemPrev = null;
    this.temps = [];
    this.trend = [];
    this.network = null;
    this.line = null;
    this.call = null;
    this.callLease = null;
    this.callPending = null;
    this.callPoll = null;
    this.poll = null;
    this.listPoll = null;
    this.wifiTrial = null;
    this.forwarding = null;
    this.forwardingView = null;
    this.bluetoothTarget = null;
    this.testRunning = false;
    this.testToken = 0;
    this.viewEpoch = 0;
    this.statusGeneration = 0;
    this.listGeneration = 0;
    this.inboxCursor = null;
    this.callsCursor = null;
    this.inboxTotal = null;
    this.callsTotal = null;
    this.listsBusy = false;
    this.pendingOperation = null;
    this.messageDetailGeneration = 0;
    this.airsimPairing = null;
    this.airsimPairingTimer = null;
    this.audio = new AudioLink($('callAudio'), (message, state) => {
      if ($('callPreviewNote')) $('callPreviewNote').textContent = message;
      if (state === 'active') $('callPreviewNote').classList.add('call-audio-status');
      else $('callPreviewNote').classList.remove('call-audio-status');
    });
    this.usbShare = bindUsbShare({ $, auth:command=>this.api.auth(command), signedIn:()=>this.real, sessionEpoch:()=>this.viewEpoch });
    this.firmware = new UpdatePackage({
      document, requireStatus:true, getToken: () => this.api.token, request: command => this.api.auth(command),
      reconnect: () => {
        this.requireLogin();
        if (this.callLease) throw Error('当前有通话占用设备');
        return this.api.loginApproved();
      }
    });
    this.api.awaitingUpdate = () => this.firmware.waiting() && Date.now() < this.firmware.watchUntil;
    this.bind();
  }

  bind() {
    const click = (id, fn) => $(id).addEventListener('click', () => Promise.resolve().then(fn).catch(error => this.toast(error.message, 'info')));
    click('endSession', () => this.api.logout());
    click('connectDevice', () => this.real ? location.hash = 'security' : this.openLogin());
    click('checkUpdate', () => {
      this.requireLogin();
      this.openModal('firmwareModal');
      return this.firmware.query();
    });
    $('deviceLoginForm').addEventListener('submit', event => { event.preventDefault(); void this.loginPassword(); });
    click('browserLogin', () => this.loginApproved());
    click('setupOwner', () => this.setupOwner());
    click('sendTone', async () => {
      const call = this.call, tone = $('callTone').value;
      if (!call || call.state !== 'active' || call.modem_state !== 4 || this.callLease?.call_id !== call.id || !/^[0-9*#]$/.test(tone)) throw new Error('请等待当前通话接通并取得控制权');
      await this.submitCallAction('dtmf', call, tone);
      this.toast('通话按键已发送');
    });
    click('incomingAccept', () => this.acceptCall());
    click('incomingReject', () => this.rejectCall());
    click('moreMessages', () => this.loadMoreMessages());
    click('moreCalls', () => this.loadMoreCalls());
    click('pendingOperationQuery', () => this.queryPendingOperation());
    click('pendingOperationClear', () => this.clearPendingOperation());
    $('audioMuteButton').addEventListener('click', () => { this.audio.mute(!this.audio.muted); this.toast(this.audio.muted ? '麦克风已静音' : '麦克风已取消静音'); });
    $('audioPlayButton').addEventListener('click', () => this.audio.play().catch(() => this.toast('浏览器暂停了声音播放', 'info')));
    click('manualWifi', () => this.openWifi());
    click('wifiBegin', () => this.beginWifi());
    click('wifiTrialQuery', () => this.wifiAction('wifi_status'));
    click('wifiConfirm', () => this.wifiAction('wifi_confirm'));
    click('wifiCancelTrial', () => this.wifiAction('wifi_cancel'));
    click('policySave', () => this.savePolicy());
    click('trashButton', () => this.openTrash());
    click('trashRefresh', () => this.loadTrash());
    click('forwardingRead', () => this.readForwarding());
    click('forwardSave', () => this.saveForwardingEditor());
    click('networkConnectivity', () => this.runNetworkTest('connectivity'));
    click('networkDownload', () => this.runNetworkTest('download'));
    click('openPairing', () => this.openPairing());
    click('pairingRefresh', () => this.readPairing());
    click('requestPairing', () => this.requestPairing());
    click('copyClientKey', () => this.copyClientKey());
    click('airsimRead', () => this.readAirsim());
    click('airsimEnable', () => this.configureAirsim(true));
    click('airsimDisable', () => this.configureAirsim(false));
    click('airsimPair', () => this.openAirsimPairing());
    click('airsimSaveRate', () => this.configureAirsim(true));
    click('nasRead', () => this.readNas());
    click('nasBind', () => location.assign('/classic?view=security'));
    click('nasRevoke', () => location.assign('/classic?view=security'));
    click('bluetoothRead', () => this.readBluetooth());
    $$('[data-bt-mode]').forEach(button => button.addEventListener('click', () => { this.bluetoothTarget = button.dataset.btMode; this.renderBluetooth(); }));
    click('bluetoothApply', () => this.applyBluetooth());
    click('apWifiOpen', () => location.assign('/classic#ap-wifi-panel'));
    click('nasBluetoothRead', () => this.readNasBluetooth());
    click('nasBluetoothCode', () => this.nasBluetoothCode());
    click('nasBluetoothRevoke', () => this.nasBluetoothRevoke());
    click('eventsRefresh', () => this.refreshAll());
    click('processRefresh', () => this.readProcesses());
    $('processFilter').addEventListener('input', () => this.renderProcesses());
    $('processHideSleeping').addEventListener('change', () => this.renderProcesses());
    $$('[data-test]').forEach(button => button.addEventListener('click', () => this.runTest(button.dataset.test).catch(error => this.toast(error.message, 'info'))));
    click('testCopy', () => this.copyText($('testReport').textContent, '测试结果已复制'));
    $('testStop').addEventListener('click', () => { this.testToken++; this.testRunning = false; $$('[data-test]').forEach(b => b.disabled = false); $('testState').textContent = '已停止'; this.toast('已停止当前测试编排；不会撤销设备上已提交的操作', 'info'); });
    click('receiptQuery', () => this.queryReceipt());
    click('diagnosticsCopy', () => this.copyDiagnostics());
    click('nknRead', () => this.readNkn());
    click('nknToggle', () => location.assign('/classic?view=network'));
    click('usageQuery', () => this.readUsage());
    click('usageParticipation', () => this.readParticipation());
    click('historyRead', () => this.readHistory());
    $$('[data-refresh-page]').forEach(button => button.addEventListener('click', () => this.refreshAll().catch(error => this.toast(error.message, 'info'))));
    this.api.onSessionChange = active => {
      if (active || !this.real) return;
      this.viewEpoch++;
      this.real = false;
      document.documentElement.dataset.session = 'signed-out';
      $('.app-shell').hidden = $('.mobile-nav').hidden = true;
      $('loginPage').hidden = false;
      this.firmware.reset();
      this.stopPolling(); this.stopCallPolling(); this.audio.stop();
      window.location.reload();
    };
  }

  async init() {
    this.resetForwardingView();
    try {
      await this.api.init();
      $('clientPublicKey').textContent = Array.from(this.api.publicKey, b => b.toString(16).padStart(2, '0')).join('').match(/.{1,32}/g).join('\n');
      $('connectionLabel').textContent = '设备可连接 · 点击登录';
      $('loginStatus').textContent = '登录后即可读取设备状态。浏览器会本地验证设备签名。';
      $('setupOwner').closest('details').hidden = this.api.identity.owner_setup_available !== true;
      if (await this.api.restoreSession()) await this.afterLogin();
    } catch (error) {
      $('loginStatus').textContent = error.message;
      if (!this.api.identity) $('connectionLabel').textContent = '设备暂不可用';
    } finally {
      $('passwordLogin').disabled = $('browserLogin').disabled = !this.api.db;
    }
  }

  openLogin() { $('loginUsername').focus(); }
  requireLogin() { if (!this.real) { this.openLogin(); throw new Error('请先连接并登录设备'); } }

  async loginPassword() {
    const username = $('loginUsername').value.trim(), password = $('loginPassword').value;
    if ($('passwordLogin').disabled || !username || !password) return;
    $('passwordLogin').disabled = $('browserLogin').disabled = true; $('passwordLogin').textContent = '正在验证…';
    try {
      await this.api.loginPassword(username, password);
      $('loginPassword').value = '';
      await this.afterLogin();
    } catch (error) { $('loginStatus').textContent = error.message; }
    finally { $('passwordLogin').disabled = $('browserLogin').disabled = false; $('passwordLogin').textContent = '登录设备'; }
  }
  async loginApproved() {
    if ($('browserLogin').disabled) return;
    $('passwordLogin').disabled = $('browserLogin').disabled = true;
    try { await this.api.loginApproved(); await this.afterLogin(); }
    catch (error) { $('loginStatus').textContent = error.message; }
    finally { $('passwordLogin').disabled = $('browserLogin').disabled = false; }
  }
  async setupOwner() {
    try { await this.api.setupOwner($('setupCode').value.trim()); $('setupCode').value = ''; await this.afterLogin(); }
    catch (error) { this.toast(error.message, 'info'); }
  }
  current(epoch = this.viewEpoch) { return this.real && epoch === this.viewEpoch; }
  requireCurrent(epoch = this.viewEpoch) { if (!this.current(epoch)) throw new Error('设备会话已变化，请刷新后重试'); }

  async persistOperation() {
    if (!this.pendingOperation) return;
    await this.api.saveOperation('current', this.pendingOperation);
    this.renderPendingOperation();
  }
  renderPendingOperation() {
    const op = this.pendingOperation;
    $('pendingOperationCard').hidden = !op;
    if (!op) return;
    $('pendingOperationState').textContent = ['submitted', 'cancelled', 'failed', 'unknown'].includes(op.state) ? ({ submitted:'已提交', cancelled:'已取消', failed:'已失败', unknown:'状态未知' }[op.state]) : op.submit_started ? '结果待确认' : '已准备';
    $('pendingOperationDetail').textContent = `类型：${op.type === 'sms' ? '短信发送' : '通话操作'}\n操作 ID：${op.id}\n动作：${op.action}\n状态：${op.state}\n创建时间：${new Date(op.created_at).toLocaleString('zh-CN')}\n\n此记录只含操作编号，不含短信正文、密码或会话令牌。`;
    $('pendingOperationClear').disabled = !['submitted', 'cancelled', 'failed', 'unknown'].includes(op.state);
    $('receiptType').value = op.type === 'sms' ? 'sms_operation' : 'call_operation';
    $('receiptId').value = op.id;
  }
  async restorePendingOperation() {
    this.pendingOperation = await this.api.loadOperation('current');
    this.renderPendingOperation();
    if (this.pendingOperation?.submit_started) this.toast('发现上次未确认的操作，请在“工具与诊断”查询原操作，不要重复发送', 'info');
  }
  async queryPendingOperation() {
    this.requireLogin();
    const op = this.pendingOperation;
    if (!op) throw new Error('没有待查询操作');
    const result = await this.api.auth({ op:op.type === 'sms' ? 'sms_operation' : 'call_operation', operation_id:op.id });
    this.requireCurrent();
    op.state = (result.operation || result).state || op.state;
    await this.persistOperation();
    this.renderPendingOperation();
    $('receiptResult').textContent = JSON.stringify(result, null, 2);
    this.toast('已查询原操作；没有重新提交');
  }
  async clearPendingOperation() {
    const op = this.pendingOperation;
    if (!op || !['submitted', 'cancelled', 'failed', 'unknown'].includes(op.state)) throw new Error('当前操作结果尚未确认，暂不能清空');
    this.pendingOperation = null;
    await this.api.clearOperation('current');
    this.renderPendingOperation();
    this.toast('操作记录已清空');
  }

  async afterLogin() {
    this.viewEpoch++;
    this.real = true;
    this.firmware.reset();
    $('connectionLabel').textContent = '已连接设备';
    $('connectDevice').classList.add('connected');
    $('ownerAction').textContent = '访问与安全';
    $('workspaceDeviceState').textContent = '已连接';
    $('loginStatus').textContent = '设备会话已建立。';
    document.documentElement.dataset.session = 'signed-in';
    $('.security-metrics .card:first-child strong').textContent = '设备身份已验证';
    $('.fingerprint strong').textContent = this.api.pin.toUpperCase();
    $('loginPage').hidden = true;
    $('.app-shell').hidden = $('.mobile-nav').hidden = false;
    $('.workspace-card').setAttribute('href', '#settings');
    this.onAuthenticated();

    this.inboxCursor = this.callsCursor = null; this.inboxTotal = this.callsTotal = null;
    this.getMessages().splice(0); this.getCalls().splice(0);
    this.renderMessages(); this.renderCalls();
    this.getWifiNetworks().splice(0); this.renderWifi();
    this.prepareRealModeView();
    this.resetForwardingView();
    $('sessionList').innerHTML = '<div class="empty-note">正在读取真实客户端授权…</div>';
    this.emit('所有者登录成功', 'g');
    await this.restorePendingOperation();
    await this.refreshAll();
    this.startPolling();
    this.onPage(document.querySelector('.page.active').id.slice(5));
    this.toast('已连接真实设备');
  }

  prepareRealModeView() {
    $('syncTime').textContent = '等待设备数据';
    $('.chart-total strong').textContent = '正在读取';
    $('.network-primary p').textContent = '正在读取当前网络…';
    $('.network-primary .pill').textContent = '读取中';
  }

  startPolling() {
    this.stopPolling();
    this.poll = setInterval(() => { if (!document.hidden) this.refreshStatus(); }, 5000);
    this.listPoll = setInterval(() => { if (!document.hidden) this.refreshLists(); }, 12000);
  }
  stopPolling() { clearInterval(this.poll); clearInterval(this.listPoll); this.poll = this.listPoll = null; }

  onPage(page) {
    if (page === 'settings') void this.usbShare.read();
    this.activePage = page;
    if (page !== 'security') this.clearAirsimTicket();
    if (page !== 'bluetooth' && this.nasCodeTimer) { clearTimeout(this.nasCodeTimer); this.nasCodeTimer = null; $('nasBluetoothDetails').textContent = '请重新读取绑定状态'; }
    if (page === 'bluetooth') this.readBluetooth().catch(error => this.toast(error.message, 'info'));
    if (page === 'security') { this.readPairing().catch(() => { $('sessionList').textContent = '当前会话无法读取授权列表'; }); this.readAirsim().catch(() => {}); }
    if (page === 'events') this.renderEvents();
    if (page === 'forwarding') this.readForwarding().catch(error => this.toast(error.message, 'info'));
    if (page === 'processes') this.readProcesses().catch(error => { $('processState').textContent = error.message; });
    if (page === 'tools') this.emit('打开工具与诊断', 'b');
  }

  async refreshAll() {
    if (!this.real) { this.openLogin(); return; }
    await Promise.allSettled([this.refreshStatus(), this.refreshLists()]);
  }
  async refreshStatus() {
    if (!this.real) return;
    const epoch = this.viewEpoch, generation = ++this.statusGeneration;
    $('syncTime').textContent = '更新中…';
    // Read the network snapshot after the other readers release the device's state lock.
    const [system, line, call] = await Promise.allSettled([
      this.api.auth({ op:'system_status' }), this.api.auth({ op:'line_status' }), this.api.auth({ op:'call_status' })
    ]);
    if (!this.current(epoch) || generation !== this.statusGeneration) return;
    let [network] = await Promise.allSettled([this.api.auth({ op:'network_diagnostics' })]);
    if (network.status === 'rejected' && network.reason?.coreCode === 'busy' && this.current(epoch) && generation === this.statusGeneration) {
      [network] = await Promise.allSettled([this.api.auth({ op:'network_diagnostics' })]);
    }
    if (!this.current(epoch) || generation !== this.statusGeneration) return;
    const failures = [];
    $('healthLabel').textContent = system.status === 'fulfilled' ? '设备在线' : '设备状态待确认';
    $('heroConnection').textContent = system.status === 'fulfilled' ? '设备在线' : '状态待确认';
    if (system.status === 'fulfilled') { try { this.renderSystem(system.value); } catch { failures.push('硬件'); } } else failures.push('硬件');
    if (line.status === 'fulfilled') this.renderLine(line.value); else failures.push('SIM');
    if (network.status === 'fulfilled') { try { this.renderNetwork(network.value); } catch { failures.push('网络'); } } else failures.push('网络');
    if (call.status === 'fulfilled') this.renderCallStatus(call.value); else failures.push('通话');
    $('settingsRelease').textContent = this.systemPrev?.firmware_version ? `v${this.systemPrev.firmware_version}` : '版本待读取';
    $('syncTime').textContent = failures.length ? `${failures.join('、')}更新失败` : `刚刚 · ${new Date().toLocaleTimeString('zh-CN', { hour:'2-digit', minute:'2-digit' })}`;
    if (failures.length) this.emit(`状态更新失败：${failures.join('、')}；保留上次数据`, 'n');
  }
  async refreshLists() {
    if (!this.real) return;
    if (this.listsBusy) return;
    this.listsBusy = true;
    const epoch = this.viewEpoch, generation = ++this.listGeneration;
    try {
      const [inbox, calls] = await Promise.allSettled([this.api.auth({ op:'inbox_recent', before:null, limit:16 }), this.api.auth({ op:'calls_recent', before:null, limit:16 })]);
      if (!this.current(epoch) || generation !== this.listGeneration) return;
      if (inbox.status === 'fulfilled') this.applyInbox(inbox.value);
      else this.emit(`短信列表更新失败：${inbox.reason?.message || '请求失败'}`, 'n');
      if (calls.status === 'fulfilled') this.applyCalls(calls.value);
      else this.emit(`通话列表更新失败：${calls.reason?.message || '请求失败'}`, 'n');
    } finally { if (generation === this.listGeneration) this.listsBusy = false; }
  }
  async loadMoreMessages() {
    this.requireLogin();
    if (!this.inboxCursor || this.listsBusy) return;
    $('moreMessages').disabled = true; $('moreMessages').textContent = '加载中…';
    try {
      const page = await this.api.auth({ op:'inbox_recent', before:this.inboxCursor, limit:16 }); this.requireCurrent();
      this.appendInbox(page); this.inboxCursor = page.cursor; this.inboxTotal = page.total;
      $('moreMessages').hidden = this.getMessages().length >= Number(page.total);
    } catch (error) { this.toast(error.message, 'info'); }
    finally { $('moreMessages').disabled = false; $('moreMessages').textContent = '加载更多短信'; }
  }
  async loadMoreCalls() {
    this.requireLogin();
    if (!this.callsCursor || this.listsBusy) return;
    $('moreCalls').disabled = true; $('moreCalls').textContent = '加载中…';
    try {
      const page = await this.api.auth({ op:'calls_recent', before:this.callsCursor, limit:16 }); this.requireCurrent();
      this.appendCalls(page); this.callsCursor = page.cursor; this.callsTotal = page.total;
      $('moreCalls').hidden = this.getCalls().length >= Number(page.total);
    } catch (error) { this.toast(error.message, 'info'); }
    finally { $('moreCalls').disabled = false; $('moreCalls').textContent = '加载更多通话'; }
  }

  renderSystem(s) {
    const previous = this.systemPrev;
    this.systemPrev = s;
    if (s.wifi && (!this.network || this.network.available === false)) this.renderWifiLink(s.wifi);
    $('settingsVersion').textContent = `当前运行 v${text(s.firmware_version)}。应用包需经过签名验证。`;
    $('.hero-footer span:nth-child(2) strong').textContent = finite(s.uptime_seconds) === null ? '—' : new Date(Date.now() - s.uptime_seconds * 1000).toLocaleString('zh-CN');
    const cpu = this.cpuPercent(previous, s);
    const memTotal = finite(s.memory_total_bytes), memAvailable = finite(s.memory_available_bytes);
    const memUsed = memTotal > 0 && memAvailable !== null && memAvailable >= 0 && memAvailable <= memTotal ? Math.round((memTotal - memAvailable) / memTotal * 100) : null;
    const diskTotal = finite(s.storage_total_bytes), diskFree = finite(s.storage_free_bytes);
    const diskUsed = diskTotal > 0 && diskFree !== null && diskFree >= 0 && diskFree <= diskTotal ? Math.round((diskTotal - diskFree) / diskTotal * 100) : null;
    const temp = finite(s.temperature_c);
    const model = text(s.model, '型号未知'), version = text(s.firmware_version, '未知版本');
    const pairs = {
      hwModel:model, hwCores:Number.isSafeInteger(s.cpu_cores) ? `${s.cpu_cores} 核` : '—', hwOs:text(s.os), hwKernel:text(s.kernel), hwVersion:version,
      hwUptime:uptime(s.uptime_seconds), hwLoad:finite(s.load_1m) !== null ? s.load_1m.toFixed(2) : '—', hwCpu:cpu === null ? '采样中' : `${cpu}%`,
      hwMemory:memUsed === null ? '—' : `${memUsed}%`, hwStorage:diskUsed === null ? '—' : `${diskUsed}%`, hwTemp:temp === null ? '—' : `${Math.round(temp)} °C`
    };
    Object.entries(pairs).forEach(([id, value]) => { if ($(id)) $(id).textContent = value; });
    $('hwCpuBar').style.width = `${cpu || 0}%`; $('hwMemoryBar').style.width = `${memUsed || 0}%`; $('hwStorageBar').style.width = `${diskUsed || 0}%`;
    $('.workspace-card strong').textContent = model;
    $('.sidebar-footer b').textContent = `v${version}`;
    $('.device-copy p').textContent = `${text(s.os)} · 独立 Linux 通信设备`;
    $('.hero-footer strong').textContent = uptime(s.uptime_seconds);
    const settingsValues = { '设备型号':model, '处理器':Number.isSafeInteger(s.cpu_cores) ? `Snapdragon 410 · ${s.cpu_cores} 核` : '—', '系统架构':text(s.os), '内核版本':text(s.kernel), '存储空间':`${bytes(diskTotal && diskFree !== null ? diskTotal - diskFree : null)} / ${bytes(diskTotal)}`, '运行时间':uptime(s.uptime_seconds) };
    $$('#page-settings .info-list>div').forEach(row => { const label = row.querySelector('span')?.textContent; if (settingsValues[label]) row.querySelector('strong').textContent = settingsValues[label]; });
    const resources = $$('#page-settings .resource-list>div');
    [cpu, memUsed, diskUsed].forEach((percent, index) => {
      resources[index].querySelector('.progress-track i').style.width = (percent ?? 0) + '%';
    });
    if (resources[0]) resources[0].querySelector('strong').textContent = cpu === null ? '采样中' : `${cpu}%`;
    if (resources[1]) resources[1].querySelector('strong').textContent = memTotal && memAvailable !== null ? `${bytes(memTotal - memAvailable)} / ${bytes(memTotal)}` : '—';
    if (resources[2]) resources[2].querySelector('strong').textContent = diskTotal && diskFree !== null ? `${bytes(diskTotal - diskFree)} / ${bytes(diskTotal)}` : '—';
    if (resources[3]) resources[3].querySelector('strong').textContent = temp === null ? '—' : `${Math.round(temp)} °C`;
    const overviewTemp = $('#page-overview .metric-card:nth-child(4)');
    overviewTemp.querySelector('.metric-bottom strong').textContent = temp === null ? '—' : String(Math.round(temp));
    overviewTemp.querySelector('.pill').textContent = temp === null ? '未提供' : '实时';
    if (temp !== null) { this.temps.push(temp); this.temps = this.temps.slice(-30); this.drawHardwareTrend(); }
    this.trend.push(cpu); this.trend = this.trend.slice(-60);
  }
  cpuPercent(prev, next) {
    const values = [prev?.cpu_busy_ticks, prev?.cpu_total_ticks, next?.cpu_busy_ticks, next?.cpu_total_ticks];
    if (!prev || values.some(v => !Number.isSafeInteger(v) || v < 0) || next.cpu_total_ticks <= prev.cpu_total_ticks || next.cpu_busy_ticks < prev.cpu_busy_ticks) return null;
    return Math.max(0, Math.min(100, Math.round((next.cpu_busy_ticks - prev.cpu_busy_ticks) / (next.cpu_total_ticks - prev.cpu_total_ticks) * 100)));
  }
  drawHardwareTrend() {
    if (this.temps.length < 2) return;
    const lo = Math.min(...this.temps) - 1, hi = Math.max(...this.temps) + 1;
    const points = this.temps.map((v, i) => `${i ? 'L' : 'M'}${(i / (this.temps.length - 1) * 100).toFixed(1)} ${(26 - (v - lo) / (hi - lo) * 24).toFixed(1)}`).join(' ');
    $('hwTempLine').setAttribute('d', points);
    $('overviewTempLine').setAttribute('d', points);
    const trend = this.trend.length > 1 ? this.trend : this.temps;
    const low = Math.min(...trend) - 2, high = Math.max(...trend) + 2;
    const path = trend.map((v, i) => `${i ? 'L' : 'M'}${(i / (trend.length - 1) * 600).toFixed(1)} ${(200 - (v - low) / (high - low) * 170).toFixed(1)}`).join(' ');
    $('hwTrendPath').setAttribute('d', path); $('hwAreaPath').setAttribute('d', `${path} L600 210 L0 210Z`);
  }

  renderLine(line) {
    this.line = line;
    const label = LINE[line.status] || 'SIM 状态未知';
    $('simLineState').textContent = label;
    $('.device-tags span:first-child').innerHTML = `${icon('signal')}${label}`;
    $('#page-phone .large-pill').textContent = label;
    $('.connection-flow .flow-node:last-child small').textContent = label;
    $('simEpoch').textContent = Number.isSafeInteger(line.line) ? String(line.line) : '—';
  }

  applySignal(percent) {
    const value = finite(percent);
    const rounded = value === null ? null : Math.max(0, Math.min(100, Math.round(value)));
    const gauge = $('.gauge-number strong'); if (gauge) gauge.textContent = rounded === null ? '—' : String(rounded);
    const unit = $('.gauge-number span'); if (unit) unit.textContent = '%';
    const arc = $('.signal-card .gauge-value'); if (arc) arc.style.strokeDasharray = rounded === null ? '0 100' : `${rounded} 100`;
    const bars = $$('.signal-bars i');
    const active = rounded === null ? 0 : Math.max(1, Math.round(rounded / 100 * bars.length));
    bars.forEach((bar, i) => bar.classList.toggle('on', i < active));
    const quality = rounded === null ? '未知' : rounded >= 75 ? '优秀' : rounded >= 50 ? '良好' : rounded >= 25 ? '一般' : '较弱';
    $$('.signal-card .pill').forEach(pill => { pill.textContent = quality; pill.classList.toggle('success', rounded !== null && rounded >= 50); pill.classList.toggle('neutral', rounded === null || rounded < 50); });
    return quality;
  }

  renderWifiLink(link) {
    const connected = link.connected === true;
    $('.network-primary h2').textContent = text(link.interface, 'Wi-Fi');
    $('.network-primary p').textContent = connected ? `局域网 · ${text(link.ipv4, '地址未提供')}` : '当前 Wi-Fi 未连接';
    $('.network-primary .pill').textContent = connected ? '已连接' : '未连接';
    $('.connection-flow .flow-node:nth-child(3) small').textContent = text(link.ipv4, location.hostname);
  }

  drawTraffic(sample) {
    const rx = finite(sample.rx_bytes_per_second), tx = finite(sample.tx_bytes_per_second);
    $('.chart-total strong').textContent = rx === null && tx === null ? '设备暂未提供网络监测' : `${rate(rx)} / ${rate(tx)}`;
    if (rx === null && tx === null) return;
    this.traffic = [...(this.traffic || []), [rx, tx]].slice(-60);
    const max = Math.max(125000, ...this.traffic.flat().filter(value => value !== null));
    $$('.chart-y span').forEach((row, index) => { row.textContent = index === 4 ? '0' : rate(max * (4 - index) / 4); });
    if (this.traffic.length < 2) return;
    for (const [index, line, area] of [[0, 'lineCell', 'areaCell'], [1, 'lineWifi', 'areaWifi']]) {
      const segments = [];
      let segment = [];
      this.traffic.forEach((pair, i) => {
        if (pair[index] === null) { if (segment.length) segments.push(segment); segment = []; return; }
        segment.push([(i * 700 / (this.traffic.length - 1)).toFixed(1), (158 - pair[index] * 148 / max).toFixed(1)]);
      });
      if (segment.length) segments.push(segment);
      const command = points => points.map(([x, y], i) => `${i ? 'L' : 'M'}${x} ${y}`).join(' ');
      $(line).setAttribute('d', segments.map(command).join(' '));
      $(area).setAttribute('d', segments.map(points => `${command(points)} L${points.at(-1)[0]} 158 L${points[0][0]} 158Z`).join(' '));
    }
  }

  renderNetwork(sample) {
    this.network = sample;
    this.drawTraffic(sample);
    if (sample.available === false && this.systemPrev?.wifi) this.renderWifiLink(this.systemPrev.wifi);
    const c = sample.cellular || {}, cell = c.serving_cell || {}, devices = Array.isArray(sample.devices) ? sample.devices : [];
    const wifi = devices.find(d => d.kind === 'wifi' && String(d.state).startsWith('100 '));
    const modem = devices.find(d => d.kind === 'cellular' && String(d.state).startsWith('100 '));
    const ip = d => Array.isArray(d?.ipv4) ? String(d.ipv4[0] || '').split('/')[0] : '';
    if (wifi) this.renderWifiLink({ connected:true, interface:wifi.interface, ipv4:ip(wifi) });
    $('.small-stat:nth-child(2) strong').innerHTML = `${finite(sample.rx_bytes_per_second) === null ? '—' : (sample.rx_bytes_per_second * 8 / 1e6).toFixed(1)} <small>Mbps</small>`;
    $('.small-stat:nth-child(3) strong').innerHTML = `${finite(sample.tx_bytes_per_second) === null ? '—' : (sample.tx_bytes_per_second * 8 / 1e6).toFixed(1)} <small>Mbps</small>`;
    const usage = sample.usage || {}, policy = sample.policy || {};
    const total = finite(usage.total_bytes), limit = policy.enabled ? finite(policy.limit_bytes) : null;
    const metric = $$('.metric-card')[2];
    if (metric) { metric.querySelector('.metric-bottom strong').textContent = total === null ? '—' : (total / 1e9).toFixed(2); metric.querySelector('.metric-bottom>span').textContent = limit ? `/ ${(limit / 1e9).toFixed(0)} GB` : '/ 未设限额'; const bar = metric.querySelector('.mini-progress i'); if (bar) bar.style.width = `${limit && total !== null ? Math.min(100, total / limit * 100) : 0}%`; }
    const signal = finite(c.signal_percent);
    const quality = this.applySignal(signal);
    $('.signal-meta>div:nth-child(2) strong').textContent = text(c.operator, '未知');
    $('.signal-meta>div:first-child strong').textContent = Array.isArray(c.access_technologies) ? c.access_technologies.join(' / ').toUpperCase() : '—';
    const values = { simOperator:text(c.operator), simTech:Array.isArray(c.access_technologies) ? c.access_technologies.join(' / ').toUpperCase() : '—', simRegistration:({home:'已注册',roaming:'漫游',searching:'搜索中',denied:'注册被拒绝'})[c.registration] || text(c.registration), simQuality:quality, simRsrp:finite(cell.rsrp) === null ? '—' : `${cell.rsrp} dBm`, simRsrq:finite(cell.rsrq) === null ? '—' : `${cell.rsrq} dB`, simSinr:finite(cell.sinr) === null ? '—' : `${cell.sinr} dB`, simBand:Number.isInteger(cell.channel_derived?.band) ? `Band ${cell.channel_derived.band}` : '—', simEarfcn:Number.isInteger(cell.earfcn) ? String(cell.earfcn) : '—', simPci:cell.physical_cell_id == null ? '—' : String(cell.physical_cell_id), simCell:/^[0-9a-f]+$/i.test(String(cell.cell_id ?? '')) ? `0x${cell.cell_id}` : '—', simTac:/^[0-9a-f]+$/i.test(String(cell.tracking_area_code ?? '')) ? `0x${cell.tracking_area_code}` : '—', simReg:text(c.registration), simModem:text(c.state), simPlmn:text(c.operator_code), simPercent:signal === null ? '—' : `${signal}%`, simBands:Array.isArray(c.configured_bands) ? c.configured_bands.join(', ') : '—', simData:modem ? '已连接' : '未连接' };
    Object.entries(values).forEach(([id, value]) => { if ($(id)) $(id).textContent = value; });
    const summary = $('.usage-summary');
    summary.querySelector('strong').textContent = total === null ? '—' : bytes(total);
    summary.querySelector(':scope > span').textContent = limit === null ? '—' : `/ ${bytes(limit)}`;
    $('.network-side .progress-track i').style.width = `${limit && total !== null ? Math.min(100, total / limit * 100) : 0}%`;
  }

  mapMessage(m) { return { id:m.id, from:text(m.display?.sender, '未知发件人'), preview:text(m.display?.preview, '（正文为空）'), body:text(m.display?.preview, '点击查看完整正文'), time:this.shortTime(m.display?.timestamp), date:text(m.display?.timestamp, '时间未知'), unread:false, color:'green', real:true }; }
  mapCall(c) { return { id:c.id, name:text(c.number, '未知号码'), number:text(c.number, '—'), type:c.direction === 1 ? '呼入' : c.direction === 2 ? '呼出' : '方向未知', time:CALL_STATES[c.state] || text(c.state, '状态未知'), missed:['missed','rejected'].includes(c.state), real:true }; }
  applyInbox(page) {
    const list = Array.isArray(page.messages) ? page.messages : [];
    if (this.getMessages().length > 16) return;
    this.getMessages().splice(0, this.getMessages().length, ...list.map(m => this.mapMessage(m)));
    this.inboxCursor = page.cursor; this.inboxTotal = page.total;
    this.renderMessages();
    $('moreMessages').hidden = !page.cursor || this.getMessages().length >= Number(page.total);
    const summary = $('#page-overview .metric-card:first-child');
    summary.querySelector('.metric-value').textContent = '收件箱短信';
    summary.querySelector('.metric-bottom strong').textContent = Number.isSafeInteger(page.total) ? String(page.total) : '—';
    summary.querySelector('.metric-change').textContent = '本机收件箱';
  }
  appendInbox(page) {
    const ids = new Set(this.getMessages().map(m => m.id));
    this.getMessages().push(...(page.messages || []).filter(m => !ids.has(m.id)).map(m => this.mapMessage(m)));
    this.renderMessages();
  }
  applyCalls(page) {
    const list = Array.isArray(page.calls) ? page.calls : [];
    if (this.getCalls().length > 16) return;
    this.getCalls().splice(0, this.getCalls().length, ...list.map(c => this.mapCall(c)));
    this.callsCursor = page.cursor; this.callsTotal = page.total;
    this.renderCalls();
    $('moreCalls').hidden = !page.cursor || this.getCalls().length >= Number(page.total);
    $('allCalls').disabled = $('moreCalls').hidden;
  }
  appendCalls(page) {
    const ids = new Set(this.getCalls().map(c => c.id));
    this.getCalls().push(...(page.calls || []).filter(c => !ids.has(c.id)).map(c => this.mapCall(c)));
    this.renderCalls();
  }
  shortTime(value) { const d = new Date(value); return Number.isNaN(d.getTime()) ? text(value, '时间未知') : d.toLocaleTimeString('zh-CN', { hour:'2-digit', minute:'2-digit' }); }

  async openMessage(id) {
    const epoch = this.viewEpoch, generation = ++this.messageDetailGeneration;
    const panel = $('messageDetail');
    panel.innerHTML = '<div class="detail-top"><button class="button secondary message-back" data-message-back>返回列表</button></div><div class="empty-state" role="status">正在读取短信正文…</div>';
    let detail;
    try {
      detail = await this.api.auth({ op:'sms_detail', sms_id:id });
    } catch (error) {
      if (this.current(epoch) && generation === this.messageDetailGeneration) panel.querySelector('[role="status"]').textContent = error.message;
      return;
    }
    if (!this.current(epoch) || generation !== this.messageDetailGeneration) return;
    const message = this.getMessages().find(m => m.id === id);
    const body = text(detail.text, '（没有文字正文）');
    const date = text(detail.timestamp, message?.date || '');
    const sender = text(detail.sender, message?.from || '短信');
    if (message) Object.assign(message, { body, date, from:sender });
    const status = panel.querySelector('[role="status"]');
    const header = panel.querySelector('.detail-top');
    if (!status || !header) return;
    header.insertAdjacentHTML('beforeend', `<div class="detail-person"><span class="avatar ${message?.color || 'green'}" aria-hidden="true">${escapeHtml(sender.slice(0,1))}</span><div><h2>${escapeHtml(sender)}</h2><p>设备 SIM 1 · 收件箱</p></div></div><span class="detail-date">${escapeHtml(date)}</span>`);
    status.outerHTML = `<div class="message-body">${escapeHtml(body)}</div><div class="message-meta"><span>${icon('sim')} SIM 1</span><span>${icon('check')} 已保存到设备</span><span>本地存储</span></div><div class="detail-actions"><button class="button secondary" data-detail-action="delete">${icon('close')}移到回收站</button><button class="button primary" data-detail-action="reply">${icon('message')}回复</button></div>`;
    try {
      await this.api.auth({ op:'notification_read', entity:'sms', record_id:id });
    } catch (error) {
      if (this.current(epoch) && generation === this.messageDetailGeneration) this.toast(`标记已读失败：${error.message}`, 'info');
    }
  }

  async sendSms(recipient, body) {
    this.requireLogin();
    if (this.pendingOperation?.submit_started && !['submitted', 'cancelled', 'failed'].includes(this.pendingOperation.state)) throw new Error('上次操作结果尚未确认，请先查询原操作，不要重复发送');
    const epoch = this.viewEpoch;
    const line = await this.api.auth({ op:'line_status' }); this.requireCurrent(epoch);
    if (line.status !== 'ready' || !Number.isSafeInteger(line.line)) throw new Error('SIM 尚未就绪');
    const idempotencyKey = crypto.randomUUID();
    const prepared = await this.api.auth({ op:'prepare_sms', line_epoch:line.line, idempotency_key:idempotencyKey, recipient, text:body }); this.requireCurrent(epoch);
    const operation = prepared.operation || prepared;
    if (!operation.id) throw new Error('设备没有返回操作编号');
    this.smsPending = { type:'sms', action:'send', id:operation.id, state:operation.state || 'prepared', submit_started:false, created_at:new Date().toISOString() };
    this.pendingOperation = this.smsPending;
    await this.persistOperation();
    this.smsPending.submit_started = true; this.smsPending.state = 'submitting';
    await this.persistOperation();
    const result = await this.api.auth({ op:'submit_sms', operation_id:operation.id }); this.requireCurrent(epoch);
    this.smsPending.state = (result.operation || result).state || 'submitted';
    await this.persistOperation();
    this.emit(`短信操作 ${operation.id.slice(0,8)}… 已提交`, 'g');
    this.toast('短信已提交；是否送达需以运营商回执为准');
    return this.smsPending;
  }
  async querySms() { if (!this.smsPending) throw new Error('没有待查询的短信操作'); const result = await this.api.auth({ op:'sms_operation', operation_id:this.smsPending.id }); this.smsPending.state = (result.operation || result).state; await this.persistOperation(); return result; }
  async deleteSms(id) {
    this.requireLogin();
    if (!confirm('将这条短信移到棒子本地回收站？SIM 存储保持不变。')) return;
    const result = await this.api.auth({ op:'delete_sms', sms_id:id });
    if (result.sms_id !== id || result.deleted !== true) throw new Error('设备响应不匹配');
    await this.refreshLists(); this.toast('已移到本地回收站');
  }
  async openTrash() {
    this.requireLogin();
    $('messagesWorkspace').hidden = true; $('trashCard').hidden = false;
    await this.loadTrash();
  }
  async loadTrash() {
    this.requireLogin();
    const status = await this.api.auth({ op:'sms_management_status' });
    if (!status.available) return this.toast('当前会话不能管理回收站，请重新登录所有者', 'info');
    const page = await this.api.auth({ op:'deleted_inbox', after:null, limit:16 });
    $('trashList').innerHTML = (page.messages || []).map(m => `<div class="trash-row"><div><strong>${escapeHtml(m.display?.sender || '未知发件人')}</strong><small>${escapeHtml(m.display?.preview || '')}</small></div><button class="button secondary" data-trash-view="${escapeHtml(m.id)}">查看</button><button class="button primary" data-trash-restore="${escapeHtml(m.id)}">恢复</button></div>`).join('') || '<div class="empty-note">回收站为空</div>';
    $$('[data-trash-view]').forEach(b => b.addEventListener('click', async () => { const d = await this.api.auth({ op:'deleted_sms_detail', sms_id:b.dataset.trashView }); $('trashDetail').textContent = `${d.sender}\n${d.timestamp}\n\n${d.text}`; }));
    $$('[data-trash-restore]').forEach(b => b.addEventListener('click', async () => { await this.api.auth({ op:'restore_sms', sms_id:b.dataset.trashRestore }); this.toast('短信已恢复'); this.loadTrash(); this.refreshLists(); }));
  }

  async scanWifi() {
    this.requireLogin();
    const result = await this.api.auth({ op:'wifi_scan' }).catch(() => this.api.auth({ op:'wifi_networks' }));
    this.requireCurrent();
    const networks = this.getWifiNetworks();
    networks.splice(0, networks.length, ...(result.networks || []).map(n => ({ name:n.ssid, detail:`${n.frequency_mhz} MHz · 信号 ${n.strength}% · ${({wpa2_personal:'WPA2', wpa2_psk:'WPA2', open:'开放网络'})[n.security] || '其他安全类型'}`, strength:n.strength >= 70 ? 3 : n.strength >= 40 ? 2 : 1, connected:n.connected })));
    this.renderWifi();
    $('.wifi-card .pill').textContent = result.wifi_enabled === false ? 'Wi-Fi 已关闭' : result.scan_requested ? `${networks.length} 个网络` : `最近发现 ${networks.length} 个`;
  }
  wifiReceipt() {
    const raw = sessionStorage.getItem('rsh-station-wifi');
    if (!raw) return null;
    const entry = JSON.parse(raw);
    return entry?.pin === this.api.pin && /^[a-f0-9-]{36}$/.test(entry.key) &&
      Number.isSafeInteger(entry.started) && Date.now() - entry.started < 300000 ? entry : null;
  }
  openWifi(ssid = '') {
    this.requireLogin();
    $('wifiSsid').value = ssid;
    $('wifiPassphrase').value = '';
    const receipt = this.wifiReceipt();
    $('wifiTrialState').textContent = receipt ? '发现上次试连记录，可查询原进度。' : '切换网络可能使当前页面暂时断开，请准备备用维护连接。';
    $('wifiBegin').disabled = !!receipt;
    $('wifiTrialQuery').disabled = !receipt;
    $('wifiConfirm').hidden = $('wifiCancelTrial').hidden = true;
    this.openModal('wifiModal');
  }
  async beginWifi() {
    this.requireLogin();
    if (this.wifiBusy || this.wifiReceipt()) return;
    const ssid = $('wifiSsid').value, passphrase = $('wifiPassphrase').value;
    if (!ssid || new TextEncoder().encode(ssid).length > 32 || /[\u0000-\u001f\u007f-\u009f]/u.test(ssid)) throw new Error('网络名称须为 1–32 字节');
    if (!/^[\x20-\x7e]{8,63}$/.test(passphrase) && !/^[a-f0-9]{64}$/i.test(passphrase)) throw new Error('请填写有效的 WPA2 密码');
    const receipt = { key:crypto.randomUUID(), pin:this.api.pin, started:Date.now() };
    sessionStorage.setItem('rsh-station-wifi', JSON.stringify(receipt));
    this.wifiBusy = true;
    $('wifiPassphrase').value = '';
    $('wifiBegin').disabled = true;
    $('wifiTrialQuery').disabled = false;
    try {
      this.renderWifiTrial(await this.api.auth({ op:'wifi_begin', idempotency_key:receipt.key, ssid, passphrase }));
    } finally { this.wifiBusy = false; }
  }
  async wifiAction(op) {
    this.requireLogin();
    if (this.wifiBusy) return;
    const receipt = this.wifiReceipt();
    if (!receipt) throw new Error('试连记录已到期，请重新打开配网窗口');
    this.wifiBusy = true;
    try {
      const command = op === 'wifi_status' ? { op:'wifi_connect_status', idempotency_key:receipt.key } : { op, trial_id:this.wifiTrial?.trial_id };
      this.renderWifiTrial(await this.api.auth(command));
    } finally { this.wifiBusy = false; }
  }
  renderWifiTrial(result) {
    if (!/^[a-f0-9]{64}$/.test(result?.trial_id)) throw new Error('试连回执无效，请重新查询');
    this.wifiTrial = result;
    if (['saved','rolled_back'].includes(result.state)) {
      sessionStorage.removeItem('rsh-station-wifi');
      $('wifiBegin').disabled = false;
      $('wifiTrialQuery').disabled = true;
    }
    const names = { starting:'正在开始', connecting:'正在连接', ready:'已连接，等待确认', saving:'正在保存', saved:'已保存', rolled_back:'已恢复原连接', unknown:'结果不明，请查询' };
    $('wifiTrialState').textContent = `${names[result.state] || '状态未知'} · 剩余 ${finite(result.expires_in_seconds) || 0} 秒`;
    $('wifiConfirm').hidden = result.state !== 'ready'; $('wifiCancelTrial').hidden = ['saved','rolled_back','unknown'].includes(result.state);
  }

  openPolicy() { this.requireLogin(); const p = this.network?.policy || {}; $('policyEnabled').checked = p.enabled === true; $('policyGb').value = finite(p.limit_bytes) ? String(p.limit_bytes / 1e9) : '5'; $('policyResetDay').value = String(p.reset_day || 1); this.openModal('policyModal'); }
  async savePolicy() {
    this.requireLogin();
    const gb = Number($('policyGb').value), day = Number($('policyResetDay').value);
    if (!Number.isFinite(gb) || gb <= 0 || gb > 100000 || !Number.isInteger(day) || day < 1 || day > 31) throw new Error('请填写有效额度和 1–31 日的重置日');
    const requestId = crypto.randomUUID();
    const result = await this.api.auth({ op:'set_network_policy', request_id:requestId, enabled:$('policyEnabled').checked, limit_bytes:Math.round(gb * 1e9), reset_day:day, acknowledge_meter_gap:false });
    this.policyPending = requestId;
    this.closeModal('policyModal'); this.toast('限额已提交，正在核对应用状态'); await this.refreshStatus();
    $('policySave').disabled = false;
    return result;
  }

  async submitCallAction(action, call, number = '') {
    if (this.callActionBusy) throw new Error('通话操作正在处理，请等待回执');
    this.callActionBusy = true;
    try { return await this.prepareAndSubmitCall(action, call, number); }
    finally { this.callActionBusy = false; }
  }
  async prepareAndSubmitCall(action, call, number) {
    this.requireLogin();
    if (!call) throw new Error('当前没有进行中的通话');
    if (this.pendingOperation?.submit_started && !['submitted', 'cancelled', 'failed'].includes(this.pendingOperation.state)) throw new Error('上次通话操作结果尚未确认，请先查询原操作');
    const epoch = this.viewEpoch;
    const prepared = await this.api.auth({ op:'prepare_call', line_epoch:call.line, idempotency_key:crypto.randomUUID(), action:action === 'reject' ? 'hangup' : action, call_id:call.id, payload:number }); this.requireCurrent(epoch);
    const operation = prepared.operation || prepared;
    if (!operation.id || operation.state !== 'prepared' || operation.line !== call.line ||
        (action !== 'dial' && operation.call_id !== call.id)) throw new Error('设备未确认准备此通话操作');
    this.callPending = { type:'call', action, id:operation.id, call_id:call.id, state:operation.state || 'prepared', submit_started:false, created_at:new Date().toISOString() };
    this.pendingOperation = this.callPending;
    await this.persistOperation();
    this.callPending.submit_started = true; this.callPending.state = 'submitting';
    await this.persistOperation();
    const result = await this.api.auth({ op:'submit_call', operation_id:operation.id, lease:action === 'reject' ? null : this.callLease || null, urgent:['reject','hangup'].includes(action) }); this.requireCurrent(epoch);
    if (result.operation?.id !== operation.id || result.operation.line !== call.line) throw new Error('通话回执不匹配，请查询原操作');
    this.callPending.state = result.operation.state;
    this.pendingOperation = this.callPending;
    if (result.lease) this.callLease = result.lease;
    await this.persistOperation();
    if (this.callPending.state !== 'submitted') throw new Error('设备尚未确认通话操作，请查询原回执');
    return result;
  }
  async dial(number) {
    this.requireLogin();
    if (!/^\+?[0-9]{3,32}$/.test(number)) throw new Error('请输入有效电话号码');
    const epoch = this.viewEpoch;
    const line = await this.api.auth({ op:'line_status' }); this.requireCurrent(epoch);
    if (line.status !== 'ready') throw new Error('SIM 尚未就绪');
    const result = await this.submitCallAction('dial', { id:null, line:line.line }, number);
    this.callPending = result.operation || this.callPending;
    this.showCall(number, '正在呼叫…', false); this.startCallPolling(); this.emit(`拨出 ${number}`, 'b');
  }
  async acceptCall() { const result = await this.submitCallAction('accept', this.call); this.callPending = result.operation || this.callPending; $('incomingAccept').hidden = true; $('incomingReject').hidden = true; $('callState').textContent = '正在接听…'; }
  async rejectCall() { await this.submitCallAction('reject', this.call); this.toast('拒绝来电操作已提交'); }
  async hangup() {
    if (!this.real) return;
    if (!this.call || !this.callLease || this.callLease.call_id !== this.call.id) {
      this.toast('当前通话控制权待确认，请查询原操作', 'info');
      return;
    }
    try {
      await this.submitCallAction('hangup', this.call);
      this.audio.stop();
      $('callState').textContent = '已提交挂断，正在核对通话状态';
      await this.refreshStatus();
    } catch (error) { this.toast(error.message, 'info'); }
  }
  showCall(number, state, incoming) { $('callNumber').textContent = number; $('callState').textContent = state; $('callPreviewNote').textContent = '电话状态与浏览器声音分别显示'; $('callPreviewNote').classList.remove('call-audio-status'); $('incomingAccept').hidden = !incoming; $('incomingReject').hidden = !incoming; this.openModal('callOverlay'); }
  renderCallStatus(status) {
    const metric = $('#page-overview .metric-card:nth-child(2)');
    const active = (status.live_calls || []).some(call => call.modem_state !== 7);
    metric.querySelector('.metric-bottom strong').textContent = active ? '通话中' : this.line?.status === 'ready' ? '可接听' : LINE[this.line?.status] || '状态未知';
    metric.querySelector('.pill').textContent = active ? '活动通话' : '当前空闲';
    const calls = Array.isArray(status.live_calls) ? status.live_calls.filter(c => c.modem_state !== 7) : [];
    if (!calls.length) { if (this.call) { this.stopCallPolling(); this.audio.stop(); this.call = null; this.callLease = null; this.closeModal('callOverlay'); $('callOverlay').setAttribute('aria-hidden','true'); } return; }
    const incoming = calls.find(c => c.modem_state === 3 && c.state === 'ringing_in');
    const own = this.callLease ? calls.find(c => c.id === this.callLease.call_id) : null;
    $('toneControls').hidden = !own || own.state !== 'active' || own.modem_state !== 4;
    const selected = own || incoming || calls[0];
    const changed = !this.call || this.call.id !== selected.id;
    this.call = selected;
    if (changed || !$('callOverlay').classList.contains('open')) this.showCall(text(selected.number, '未知号码'), CALL_STATES[selected.state] || '通话中', !!incoming && !own);
    else $('callState').textContent = CALL_STATES[selected.state] || '通话中';
    if (own && selected.state === 'active' && selected.modem_state === 4 && this.audio.state === 'closed' && !this.audioAttempted) {
      this.audioAttempted = true;
      this.audio.start({ token:this.api.token, lease:this.callLease }).catch(error => { $('callPreviewNote').textContent = `声音未连接：${error.message}`; });
    }
  }
  startCallPolling() { this.stopCallPolling(); const epoch = this.viewEpoch; this.callPoll = setInterval(async () => { if (!this.current(epoch)) return this.stopCallPolling(); try { const status = await this.api.auth({ op:'call_status' }); if (!this.current(epoch)) return; this.renderCallStatus(status); if (this.callLease && Date.now() - this.lastLeaseRenew > 8000) { const old = this.callLease; const r = await this.api.auth({ op:'renew_call', lease:old }); if (this.current(epoch) && r.lease) { this.callLease = r.lease; this.lastLeaseRenew = Date.now(); } } } catch { /* A later poll reconciles; no automatic call action. */ } }, 2000); this.lastLeaseRenew = Date.now(); }
  stopCallPolling() { clearInterval(this.callPoll); this.callPoll = null; this.audioAttempted = false; }

  openForwardingEditor() {
    this.requireLogin();
    for (const id of ['forwardEndpoint','forwardKey','forwardChat','forwardBearer','forwardSender','forwardContains']) $(id).value = '';
    this.openModal('forwardingModal');
  }
  async saveForwardingEditor() {
    this.requireLogin();
    if (!this.forwarding || !this.forwardingView) await this.readForwarding();
    const status = this.forwarding, view = this.forwardingView;
    const kind = $('forwardKind').value, endpoint = $('forwardEndpoint').value.trim(), key = $('forwardKey').value.trim(), chat = $('forwardChat').value.trim(), bearer = $('forwardBearer').value.trim();
    if (!key) throw new Error('请填写渠道 Key / Token');
    if (['bark','webhook','gotify'].includes(kind) && !endpoint) throw new Error('请填写 HTTPS 服务地址');
    if (kind === 'telegram' && !chat) throw new Error('请填写 Telegram chat ID');
    const newId = crypto.randomUUID();
    let destination;
    if (kind === 'webhook') destination = { kind:'webhook', url:endpoint, bearer:bearer || null };
    else if (kind === 'bark') destination = { kind:'bark', server:endpoint, key };
    else if (kind === 'telegram') destination = { kind:'telegram', bot_token:key, chat_id:chat };
    else if (kind === 'gotify') destination = { kind:'gotify', server:endpoint, token:key };
    else if (kind === 'dingtalk') destination = { kind:'dingtalk', access_token:key, secret:chat || null };
    else if (kind === 'wecom') destination = { kind:'wecom', key };
    else if (kind === 'feishu') destination = { kind:'feishu', hook:key, secret:chat || null };
    else if (kind === 'serverchan') destination = { kind:'serverchan', send_key:key };
    else destination = { kind:'pushplus', token:key };
    const targets = [...(view.targets || []).map(t => ({ id:t.id, destination:{ kind:'keep' } })), { id:newId, destination }];
    const rules = [...(view.rules || []).map(r => ({ id:r.id, targets:r.targets.slice(), sender_equals:r.sender_equals || null, body_contains:r.body_contains || null, line:r.line ?? null, share:r.share, ...(r.conditions ? { conditions:r.conditions } : {}) })), { id:crypto.randomUUID(), targets:[newId], sender_equals:$('forwardSender').value.trim() || null, body_contains:$('forwardContains').value.trim() || null, line:null, share:$('forwardShare').value }];
    const requestId = crypto.randomUUID();
    const result = await this.api.auth({ op:'forwarding_configure', expected_generation:status.generation, request_id:requestId, policy:{ enabled:status.enabled === true, targets, rules, ...(status.rules_revision ? { rules_revision:status.rules_revision } : {}) } });
    for (const id of ['forwardEndpoint','forwardKey','forwardChat','forwardBearer']) $(id).value = '';
    this.closeModal('forwardingModal');
    this.toast(result.configuration_applied ? '转发目标与规则已保存' : '保存结果尚未确认，请读取设备配置核对');
    await this.readForwarding();
  }

  async runNetworkTest(profile) {
    this.requireLogin();
    const iface = $('networkTestInterface').value;
    if (!iface) throw new Error('请选择测试链路');
    $('networkTestState').textContent = '测试中'; $('networkTestResult').textContent = '正在测试所选链路，最多 15 秒…';
    const controller = new AbortController(); const timer = setTimeout(() => controller.abort(), 35000);
    try {
      const response = await fetch('/api/network/v1/test', { method:'POST', headers:{ 'Content-Type':'application/json', 'X-RustSimHub-Request':'2' }, body:JSON.stringify({ interface:iface, profile, allow_cellular:$('networkTestCellular').checked, token:this.api.token }), credentials:'omit', cache:'no-store', redirect:'error', signal:controller.signal });
      if (!response.ok) throw new Error(response.status === 429 ? '测试正在运行或需间隔 15 秒' : '网络测试请求未获确认');
      const result = await response.json();
      $('networkTestResult').textContent = result.ok ? `通过 · ${result.target}\nDNS ${result.dns_ms} ms / TCP ${result.tcp_ms} ms / TLS ${result.tls_ms} ms / 首字节 ${result.first_byte_ms} ms\n接收 ${bytes(result.received_bytes)} · 本次样本 ${Number(result.sample_download_mbps).toFixed(2)} Mbps` : `未通过：${result.reason || '请求失败'}；未自动重试或切换链路`;
      $('networkTestState').textContent = result.ok ? '通过' : '未通过';
    } catch (error) { $('networkTestState').textContent = '未完成'; $('networkTestResult').textContent = `${error.message}；未自动重试`; }
    finally { clearTimeout(timer); }
  }

  async readForwarding() {
    this.requireLogin();
    const epoch = this.viewEpoch;
    const [status, view] = await Promise.all([this.api.auth({ op:'forwarding_status' }), this.api.auth({ op:'forwarding_rules' })]);
    this.requireCurrent(epoch);
    this.forwarding = status; this.forwardingView = view;
    const toggle = $('[data-toggle="forwarding"]'); toggle.classList.toggle('on', status.enabled === true); toggle.setAttribute('aria-checked', String(status.enabled === true));
    toggle.disabled = false;
    delete $('enableForwarding').dataset.action;
    $('.forward-banner h3').textContent = `短信转发当前已${status.enabled ? '开启' : '关闭'}`; $('enableForwarding').textContent = status.enabled ? '停用转发' : '启用转发';
    const targets = view.targets || [];
    const targetNames = new Map(targets.map(t => [t.id, t.kind]));
    const rules = this.getRules(); rules.splice(0, rules.length, ...(view.rules || []).map(r => ({ name:r.sender_equals || r.body_contains || '匹配规则', match:[r.sender_equals && `发送方 ${r.sender_equals}`, r.body_contains && `包含 ${r.body_contains}`].filter(Boolean).join(' · ') || '全部新短信', channel:(r.targets || []).map(id => targetNames.get(id)).filter(Boolean).join(' + ') || '未配置', enabled:status.enabled === true })));
    this.renderRules();
    $('.channel-grid').innerHTML = targets.map(t => `<article class="card channel-card"><span class="channel-icon ${t.kind === 'bark' ? 'bark' : 'telegram'}" aria-hidden="true">${escapeHtml(t.kind.slice(0,1).toUpperCase())}</span><div><h3>${escapeHtml(t.kind)}</h3><p>凭据由设备保管</p></div><span class="pill success">已配置</span><div class="channel-footer"><span class="status-dot"></span>目标 ${escapeHtml(t.id.slice(0,8))}<button type="button" class="icon-button" data-channel-kind="${escapeHtml(t.kind)}" data-channel-id="${escapeHtml(t.id)}" aria-label="${escapeHtml(t.kind)} 渠道详情">${icon('settings')}</button></div></article>`).join('') + `<button type="button" class="card channel-card add-channel" data-channel-action="add"><span>${icon('plus')}</span><strong>添加通知渠道</strong><small>支持 Webhook 等渠道</small></button>`;
    this.toast('已读取设备转发配置；凭据不会回显');
  }
  resetForwardingView() {
    this.forwarding = this.forwardingView = null;
    this.getRules().splice(0);
    this.renderRules();
    const toggle = $('[data-toggle="forwarding"]');
    toggle.classList.remove('on');
    toggle.setAttribute('aria-checked', 'false');
    toggle.disabled = true;
    $('.forward-banner h3').textContent = '等待读取设备转发状态';
    $('enableForwarding').textContent = '读取状态';
    $('enableForwarding').dataset.action = 'read';
    $('.channel-grid').innerHTML = `<button type="button" class="card channel-card add-channel" data-channel-action="read"><span>${icon('forward')}</span><strong>读取设备配置</strong><small>查看已配置的渠道</small></button>`;
  }
  async toggleForwarding() {
    this.requireLogin(); if (!this.forwarding) await this.readForwarding();
    const enabled = !this.forwarding.enabled;
    if (enabled && (!this.forwardingView?.targets?.length || !this.forwardingView?.rules?.length)) throw new Error('请先保存至少一个目标和一条规则');
    await this.api.auth({ op:'set_forwarding_enabled', enabled }); await this.readForwarding();
  }
  async testForwarding() {
    this.requireLogin(); await this.readForwarding();
    if (!this.forwarding?.synthetic_test_api || !this.forwarding.enabled || !this.forwarding.process_state_verified || this.forwarding.state !== 'running') throw new Error('转发尚未确认运行');
    const target = this.forwardingView.targets[0]; if (!target) throw new Error('没有测试目标');
    await this.api.auth({ op:'forwarding_test', expected_generation:this.forwarding.generation, request_id:crypto.randomUUID(), target_id:target.id });
    this.toast('合成测试通知已提交；递送结果请读取回执');
  }

  async readPairing() {
    this.requireLogin();
    const [pending, clients] = await Promise.all([this.api.auth({ op:'pending_pairings' }).then(pendingInput), this.api.auth({ op:'clients' }).then(clientsInput)]);
    $('pairingState').textContent = `${pending.length} 待审批 · ${clients.filter(c => c.active).length} 已授权`;
    const activeClients = clients.filter(c => c.active && c.kind !== 'owner');
    $('.security-metrics>.card:nth-child(3) strong').textContent = `${activeClients.length} 个活跃客户端`;
    $('sessionList').innerHTML = activeClients.map(c => `<div class="session-row"><span class="session-device">${icon(c.kind === 'nas' ? 'nas' : 'globe')}</span><div><strong>${escapeHtml(c.kind)} · 第 ${c.generation} 代</strong><small>${c.public_key.map(b => b.toString(16).padStart(2,'0')).join('').slice(0,32)}… · 活跃</small></div><button class="button secondary" data-security-revoke="${escapeHtml(c.id)}">撤销</button></div>`).join('') || '<div class="empty-note">没有已授权客户端</div>';
    $$('[data-security-revoke]').forEach(b => b.addEventListener('click', () => this.revokeClient(b.dataset.securityRevoke, clients)));
    if (this.api.pin) $('.fingerprint strong').textContent = this.api.pin.match(/.{1,2}/g).join(':').toUpperCase();
    $('pairingPending').innerHTML = pending.length ? pending.map(p => `<div class="pair-row"><div><strong>${escapeHtml(p.kind)}</strong><code>${p.public_key.map(b => b.toString(16).padStart(2,'0')).join('')}</code><small>权限 ${escapeHtml(scopeText(p.scopes))} · 剩余 ${p.expires_in_seconds} 秒</small></div><button class="button primary" data-approve="${escapeHtml(p.id)}">核对后批准</button></div>`).join('') : '<div class="empty-note">没有待批准的申请</div>';
    $('pairingClients').innerHTML = clients.filter(c => c.active && c.kind !== 'owner').map(c => `<div class="pair-row"><div><strong>${escapeHtml(c.kind)} · 第 ${c.generation} 代</strong><code>${c.public_key.map(b => b.toString(16).padStart(2,'0')).join('')}</code></div><button class="button secondary" data-revoke-client="${escapeHtml(c.id)}">撤销</button></div>`).join('') || '<div class="empty-note">没有已授权客户端</div>';
    $$('[data-approve]').forEach(b => b.addEventListener('click', () => this.approvePairing(b.dataset.approve, pending)));
    $$('[data-revoke-client]').forEach(b => b.addEventListener('click', () => this.revokeClient(b.dataset.revokeClient, clients)));
    const nas = clients.filter(c => c.active && c.kind === 'nas');
    $('nasClient').innerHTML = nas.map(c => `<option value="${escapeHtml(c.public_key.map(v => v.toString(16).padStart(2,'0')).join(''))}">NAS ${c.public_key.slice(0,6).map(v => v.toString(16).padStart(2,'0')).join('')}…</option>`).join('');
  }
  async openPairing() { this.requireLogin(); if (!confirm('允许新设备配对 5 分钟？重新开放会作废尚未批准的申请。')) return; await this.api.auth({ op:'open_pairing' }); this.toast('已允许配对 5 分钟，请刷新列表核对申请'); this.readPairing(); }
  async approvePairing(id, pending) {
    const p = pending.find(x => x.id === id); if (!p) return;
    if (!confirm(`批准这台 ${p.kind}？\n公钥：${p.public_key.map(b => b.toString(16).padStart(2,'0')).join('')}\n权限：${scopeText(p.scopes)}\n请逐字核对公钥。`)) return;
    try { await this.api.auth({ op:'approve', pairing_id:p.id, public_key:p.public_key, kind:p.kind, scopes:p.scopes }); this.toast('已批准'); this.readPairing(); }
    catch (error) { this.toast(`${error.message}；请刷新列表核对，不会自动重试`, 'info'); }
  }
  async revokeClient(id, clients) { const c = clients.find(x => x.id === id); if (!c || !confirm('撤销此客户端？它会立即失效。')) return; try { await this.api.auth({ op:'revoke', public_key:c.public_key }); this.toast('已撤销'); this.readPairing(); } catch (error) { this.toast(`${error.message}；请刷新核对`, 'info'); } }
  async requestPairing() { this.requireLogin(); const scopes = ['status.read','sms.read','calls.read']; if (confirm('同时申请短信发送、通话控制和音频权限？')) scopes.push('sms.send','calls.control','media.use'); const r = await this.api.pair(scopes); this.toast(`配对申请已提交：${r.pairing_id}。请所有者在另一页面批准`); }
  async copyClientKey() { await this.copyText($('clientPublicKey').textContent, '浏览器公钥已复制'); }

  async readAirsim() {
    this.requireLogin(); const status = await this.api.auth({ op:'airsim_status' });
    $('airsimSaveRate').hidden = $('airsimPair').hidden = $('airsimDisable').hidden = !status.enabled;
    $('airsimEnable').hidden = status.enabled;
    if (!status.enabled) this.clearAirsimTicket();
    $('airsimState').textContent = status.enabled ? '已启用' : '未启用'; $('airsimRate').value = String(status.pcm_rate || 8000);
    $('airsimPairs').innerHTML = (status.pairings || []).map(p => `<div class="airsim-row"><div><strong>iPhone 配对</strong><small>${escapeHtml(p.id)}</small></div><button class="button secondary" data-airsim-revoke="${escapeHtml(p.id)}">解除配对</button></div>`).join('') || '<div class="empty-note">没有已配对的 iPhone</div>';
    $$('[data-airsim-revoke]').forEach(b => b.addEventListener('click', async () => { if (confirm('解除这台 iPhone 的配对？')) { await this.api.auth({ op:'airsim_revoke', pairing_id:b.dataset.airsimRevoke }); this.readAirsim(); } }));
  }
  async configureAirsim(enabled) { this.requireLogin(); if (!enabled && !confirm('停用 AirSIM 直连？所有已配对 iPhone 会立即失效。')) return; await this.api.auth({ op:'airsim_configure', enabled, pcm_rate:Number($('airsimRate').value) }); await this.readAirsim(); this.toast(enabled ? 'AirSIM 已启用' : 'AirSIM 已停用'); }
  clearAirsimTicket() {
    clearInterval(this.airsimPairingTimer);
    this.airsimPairing = null;
    $('airsimPairingCode').textContent = '—';
    $('airsimPairingTicket').hidden = true;
  }
  async openAirsimPairing() {
    this.requireLogin(); const epoch = this.viewEpoch;
    const r = await this.api.auth({ op:'airsim_open_pairing' }); this.requireCurrent(epoch);
    if (!/^[0-9]{6}$/.test(r.code) || !Number.isSafeInteger(r.expires_at) || !Number.isSafeInteger(r.pairing_port)) throw new Error('配对码响应无效');
    if (this.activePage !== 'security') return;
    this.airsimPairing = r;
    $('airsimPairingTicket').hidden = false; $('airsimPairingCode').textContent = r.code;
    $('airsimPairingMeta').textContent = `端口 ${r.pairing_port} · 请在 AirSIM 中输入配对码`;
    clearInterval(this.airsimPairingTimer);
    const tick = () => {
      if (!this.current(epoch)) { clearInterval(this.airsimPairingTimer); return; }
      const seconds = Math.max(0, Math.ceil((r.expires_at * 1000 - Date.now()) / 1000));
      $('airsimPairingMeta').textContent = seconds ? `${location.hostname} · 端口 ${r.pairing_port} · ${Math.floor(seconds / 60)}分${String(seconds % 60).padStart(2,'0')}秒后失效` : '配对码已失效，请重新开始配对';
      if (!seconds) this.clearAirsimTicket();
    };
    tick(); this.airsimPairingTimer = setInterval(tick, 1000);
    this.toast('配对窗口已打开；请核对页面中的配对码', 'info');
    this.readAirsim().catch(error => this.toast(error.message, 'info'));
  }

  async readNas() { this.requireLogin(); await this.readPairing(); const alias = $('nasAlias').value.trim() || `nas-${$('nasClient').value.slice(0,8)}`; if (!alias) return this.toast('请选择已批准的 NAS 并填写别名', 'info'); const result = await this.api.auth({ op:'legacy_binding_status', core_id:alias }); $('nasDetails').textContent = JSON.stringify(result, null, 2); }
  async readBluetooth() { this.requireLogin(); const state = await this.api.auth({ op:'bluetooth_mode_status' }); this.bluetooth = state; this.bluetoothTarget = state.pending || state.mode; this.renderBluetooth(); }
  renderBluetooth() {
    const s = this.bluetooth; if (!s) return;
    $('bluetoothState').textContent = s.pending ? `切换到 ${s.pending}` : s.healthy ? `当前 ${s.mode}` : '服务未运行';
    $$('[data-bt-mode]').forEach(b => b.classList.toggle('selected', b.dataset.btMode === this.bluetoothTarget));
    $('btAirsim').textContent = s.mode === 'airsim' ? '使用中' : '未使用'; $('btNas').textContent = s.mode === 'nassimhub' ? '使用中' : s.nas_configured ? '可用' : '需绑定';
  }
  async applyBluetooth() { this.requireLogin(); if (!this.bluetooth || !this.bluetoothTarget) return; if (this.bluetoothTarget === 'nassimhub' && !this.bluetooth.nas_configured) throw new Error('NasSimHub 需要先配置 N1 配对'); if (!confirm('切换业务蓝牙模式？当前连接会断开。')) return; await this.api.auth({ op:'bluetooth_mode_set', expected:this.bluetooth.mode, mode:this.bluetoothTarget }); this.toast('切换已提交，请读取状态确认'); this.readBluetooth(); }
  nasBluetooth(op, fields = {}) {
    this.requireLogin();
    if (this.bluetooth?.effective !== 'nassimhub' || this.bluetooth.pending) throw new Error('请先读取状态并切换到 NasSimHub 蓝牙');
    return this.api.auth({ op:'nas_bluetooth', request:{ op, ...fields, token:this.api.token } });
  }

  async readNasBluetooth() {
    const status = await this.nasBluetooth('airsim_status');
    if (typeof status.enabled !== 'boolean' || !Array.isArray(status.pairings) || status.pairings.length > 1 ||
        status.pairings.some(item => !/^[a-f0-9]{24}$/.test(item.id))) throw new Error('绑定状态无效');
    clearTimeout(this.nasCodeTimer);
    $('nasBluetoothDetails').textContent = status.pairings.length ? '已绑定一台 NasSimHub' : '尚未绑定';
    $('nasBluetoothCode').disabled = status.pairings.length !== 0;
    $('nasBluetoothRevoke').disabled = status.pairings.length !== 1;
    return status;
  }

  async nasBluetoothCode() {
    const status = await this.readNasBluetooth();
    if (status.pairings.length) throw new Error('更换 NasSimHub 前请先解除现有绑定');
    if (!status.enabled) await this.nasBluetooth('airsim_configure', { enabled:true, pcm_rate:8000 });
    const result = await this.nasBluetooth('airsim_open_pairing');
    if (!/^[0-9]{6}$/.test(result.code) || !Number.isSafeInteger(result.expires_at)) throw new Error('配对码结果无效');
    $('nasBluetoothDetails').textContent = `一次性配对码 ${result.code}。请在 N1 输入。`;
    this.nasCodeTimer = setTimeout(() => { $('nasBluetoothDetails').textContent = '配对码已过期，请刷新绑定状态'; }, Math.min(120000, Math.max(0, result.expires_at * 1000 - Date.now())));
  }

  async nasBluetoothRevoke() {
    const status = await this.readNasBluetooth();
    const pairing = status.pairings[0];
    if (!pairing || !confirm('解除当前 NasSimHub 绑定？原连接将失效。')) return;
    const result = await this.nasBluetooth('airsim_revoke', { pairing_id:pairing.id });
    if (result.revoked !== true) throw new Error('设备尚未确认解除绑定');
    await this.readNasBluetooth();
  }

  async readProcesses() {
    this.requireLogin();
    if ($('processRefresh').disabled) return;
    $('processRefresh').disabled = true;
    $('processState').textContent = '正在读取进程…';
    const epoch = this.viewEpoch;
    try {
      const value = await this.api.auth({ op:'process_list' });
      this.requireCurrent(epoch);
      if (!Array.isArray(value.processes)) throw new Error('设备未提供进程列表');
      this.processes = value.processes.slice(0, 240).filter(row => Number.isSafeInteger(row.pid) && row.pid > 0 && typeof row.name === 'string');
      this.processTruncated = value.truncated === true;
      this.renderProcesses();
    } catch (error) {
      if (this.current(epoch)) $('processState').textContent = error.message;
    } finally { $('processRefresh').disabled = false; }
  }

  renderProcesses() {
    if (!this.processes) return;
    const query = $('processFilter').value.trim().toLowerCase();
    const hideSleeping = $('processHideSleeping').checked;
    const states = { R:'运行', S:'休眠', D:'等待', Z:'僵尸', T:'停止', I:'空闲' };
    const rows = this.processes.filter(row => (!hideSleeping || row.state !== 'S') &&
      (!query || String(row.pid).includes(query) || row.name.toLowerCase().includes(query)));
    $('processState').textContent = rows.length ? `显示 ${rows.length} 个进程${this.processTruncated ? ' · 设备列表已截断' : ''}` : '没有匹配的进程';
    $('processRows').closest('table').hidden = !rows.length;
    $('processRows').replaceChildren(...rows.map(row => {
      const tr = document.createElement('tr');
      for (const value of [row.pid, row.name, Object.hasOwn(states, row.state) ? states[row.state] : '未知', bytes(row.resident_bytes)]) {
        const td = document.createElement('td');
        td.textContent = String(value);
        tr.append(td);
      }
      return tr;
    }));
  }

  renderNotifications() {
    $('.notification-list').innerHTML = this.events.slice(0, 5).map(event => `<div><span class="notification-icon">${icon('bell')}</span><div><strong>${escapeHtml(event.message)}</strong><small>${event.at.toLocaleTimeString('zh-CN')}</small></div></div>`).join('') || '<div class="empty-note">本次会话没有新通知。</div>';
  }

  emit(message, tone = 'g') {
    this.events.unshift({ message, tone, at:new Date() }); this.events = this.events.slice(0, 100); this.renderEvents();
  }
  renderEvents() { $('eventsList').innerHTML = this.events.length ? this.events.map(e => `<div class="event-row ${e.tone === 'b' ? 'info' : e.tone === 'n' ? 'warn' : ''}"><span class="event-dot"></span><div><strong>${escapeHtml(e.message)}</strong><p>RustSimHub 设备本地事件</p></div><time>${e.at.toLocaleTimeString('zh-CN')}</time></div>`).join('') : '<div class="empty-state">本次会话还没有事件</div>'; }

  async runTest(kind) {
    this.requireLogin();
    if (kind !== 'check') { location.assign('/classic?view=settings/3'); return; }
    if (this.testRunning) return;
    this.testRunning = true; const token = ++this.testToken; $$('[data-test]').forEach(b => b.disabled = true); $('testState').textContent = '运行中';
    const report = []; const log = value => { report.push(value); $('testReport').textContent = report.join('\n'); };
    try {
      log(`开始 ${kind} 测试 · ${new Date().toLocaleString('zh-CN')}`);
      if (kind === 'check') { const [health, line, system] = await Promise.all([this.api.auth({op:'health'}), this.api.auth({op:'line_status'}), this.api.auth({op:'system_status'})]); log(`健康：${JSON.stringify(health)}`); log(`SIM：${LINE[line.status] || line.status}`); log(`固件：${system.firmware_version || '未知'}`); }
      $('testState').textContent = '完成';
    } catch (error) { log(`未完成：${error.message}`); $('testState').textContent = '未完成'; }
    finally { if (token === this.testToken) { this.testRunning = false; $$('[data-test]').forEach(b => b.disabled = false); } }
  }

  async queryReceipt() { this.requireLogin(); const id = $('receiptId').value.trim(), type = $('receiptType').value; if (!id) throw new Error('请填写原操作 ID'); const result = await this.api.auth({ op:type, operation_id:id }); $('receiptResult').textContent = JSON.stringify(result, null, 2); this.toast('已查询原操作；没有重新提交'); }
  async copyDiagnostics() {
    this.requireLogin();
    const report = diagnosticText({
      origin:location.origin, device_pin:this.api.pin, session:'authenticated',
      business:this.systemPrev ? 'available' : 'unknown', operation:this.pendingOperation
    });
    await this.copyText(report, '脱敏诊断已复制');
  }
  async readNkn() {
    this.requireLogin();
    const state = $('nknState');
    try {
      const value = await this.api.auth({ op:'nkn_status' });
      const enabled = value.provider?.status?.enabled;
      state.textContent = enabled === 'on' ? '已启用' : enabled === 'off' ? '未启用' : '状态未知';
      $('nknDetails').textContent = JSON.stringify(value, null, 2);
    } catch (error) {
      state.textContent = '当前不可用';
      $('nknDetails').textContent = error.message;
    }
  }

  async readUsage() {
    const button = $('usageQuery');
    if (button.disabled) return;
    button.disabled = true;
    $('usageDetails').textContent = '正在查询公开统计…';
    try {
      const response = await fetch('/api/usage-count/v1', {
        method:'POST', headers:{ 'Content-Type':'application/json', 'X-RustSimHub-Request':'2' },
        credentials:'omit', cache:'no-store', redirect:'error', body:'{}', signal:AbortSignal.timeout(11000)
      });
      if (!response.ok) throw new Error('公开统计暂不可用');
      const result = await response.json();
      const windows = ['24h', '30d', '90d'];
      const source = { domestic:'国内节点', official:'官方主网' };
      const index = windows.indexOf($('usageWindow').value);
      if (index < 0 || !Object.hasOwn(source, result.source) || !Array.isArray(result.counts) ||
          result.counts.length !== windows.length || !result.counts.every(count => Number.isSafeInteger(count) && count >= 0)) {
        throw new Error('设备未返回有效统计');
      }
      $('usageDetails').textContent = `近期活跃安装估计：${result.counts[index].toLocaleString('zh-CN')} · ${source[result.source]}`;
    } catch (error) { $('usageDetails').textContent = error.message; }
    finally { button.disabled = false; }
  }
  async readParticipation() {
    this.requireLogin();
    const value = await this.api.auth({ op:'usage_participation_status' });
    $('usageDetails').textContent = JSON.stringify(value, null, 2);
  }
  async readHistory() {
    this.requireLogin(); const sources = await this.api.auth({ op:'history_sources' }); const previous = $('historySource').value;
    $('historySource').innerHTML = (sources.sources || sources).map(s => `<option value="${escapeHtml(s.source)}">${escapeHtml(s.source)}</option>`).join(''); if (previous) $('historySource').value = previous;
    const source = $('historySource').value, entity = $('historyEntity').value; if (!source) return;
    const page = await this.api.auth({ op:'history_page', source, entity, after:null, limit:16 });
    $('historyList').innerHTML = (page.records || []).map(r => `<button class="history-row-button" data-history-id="${escapeHtml(r.id)}">${escapeHtml(r.id)} · ${r.deleted ? '已删除的历史' : '归档记录'}</button>`).join('') || '<div class="empty-note">没有历史记录</div>';
    $$('[data-history-id]').forEach(b => b.addEventListener('click', async () => { const detail = await this.api.auth({ op:'history_detail', source, entity, record_id:b.dataset.historyId }); $('historyDetail').textContent = JSON.stringify(detail, null, 2); }));
  }

  async copyText(value, message) { try { await navigator.clipboard.writeText(value); this.toast(message); } catch { this.toast('复制失败，请手动选择文本', 'info'); } }
}
