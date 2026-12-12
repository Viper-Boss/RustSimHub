import { RecordActions } from './record-actions.js';
import { bindBluetooth } from '/bluetooth.js';
import { bindUsageCounts } from '/usage-stats.js';
import { ConfigurationIndicator } from '/indicator.js';
import { ConfigurationState } from '/configuration-state.js';
import { checkedWifiCatalogue, isNetworkTestLink, servingFrequencies } from '/network.js';
import { NetworkPolicy, renderNetworkLinks } from './network-controls.js';
import { DailyPhone, checkedCallOperation } from '/phone.js';
import { SmsManager } from '/sms-management.js';
import { HistoryArchive } from './history.js';
import { CallTest } from '/call-test.js';
import { callView, checkedAirsimStatus, otpOf, smsTime, transientReadError } from '/console.js';
import { EventSync } from '/event-sync.js';
import { bindDataRoaming } from '/data-roaming.js';
import { ApConfigurator, apWifiJournal } from '/ap-wifi.js';
import { bindUsbShare } from '/usb-share.js';
import { NasBridgePanel, nasJournal } from '/nas-bridge.js';
import { NknProductPanel, nknJournal } from '/nkn-product.js';
import { ClientsPanel } from '/clients.js';
// SPDX-License-Identifier: AGPL-3.0-only
import { ForwardingPanel, ForwardingHistory, ForwardingQuickTest, forwardingJournals } from '/forwarding.js';
import { UpdatePackage } from '/update-package.js';
import { diagnosticText } from '/diagnostics.js';
import { AudioLink } from '/media.js';

const $ = selector => selector.startsWith('.') || selector.startsWith('[') || selector.startsWith('#') ? document.querySelector(selector) : document.getElementById(selector);
const $$ = selector => [...document.querySelectorAll(selector)];
const text = (value, fallback = '—') => typeof value === 'string' && value.trim() ? value.trim() : fallback;
const finite = value => typeof value === 'number' && Number.isFinite(value) ? value : null;
const bytes = value => { let n = finite(value); if (n === null || n < 0) return '—'; const units = ['B','KB','MB','GB','TB']; let i = 0; while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; } return `${n.toFixed(i ? 2 : 0)} ${units[i]}`; };
const rate = value => value === null ? '—' : (value * 8 / 1e6).toFixed(2) + ' Mbps';
const networkRate = value => Number.isFinite(value) && value >= 0 ? value : null;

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
const LINE = { ready:'SIM 就绪', locked:'SIM 已锁定', observing:'正在确认 SIM', absent:'未插 SIM', unavailable:'SIM 不可用' };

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

export class DeviceIntegration {
  constructor({ api, toast, openModal, closeModal, onAuthenticated, onSmsChange, clearMessage, renderMessages, renderCalls, renderWifi, getMessages, getCalls, getWifiNetworks }) {
    Object.assign(this, { api, toast, openModal, closeModal, onAuthenticated, onSmsChange, clearMessage, renderMessages, renderCalls, renderWifi, getMessages, getCalls, getWifiNetworks });
    this.real = false;
    this.events = [];
    this.airsimView = 0;
    this.receiptView = 0;
    let savedLimit;
    try { savedLimit = Number(localStorage.getItem('rustsimhub-log-limit')); } catch {}
    this.logLimit = Number.isInteger(savedLimit) && savedLimit >= 1 && savedLimit <= 500 ? savedLimit : 100;
    $('sessionLogLimit').value = String(this.logLimit);
    this.deviceEvents = { sms:[], calls:[] };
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
    this.temps = [];
    this.resources = [];
    this.traffic = [];
    this.network = null;
    this.line = null;
    this.poll = null;
    this.listPoll = null;
    this.wifiTrial = null;
    this.callDetailView = 0;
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
    this.callsCursor = null;
    this.inboxTotal = null;
    this.callsTotal = null;
    this.listsBusy = false;
    this.pendingOperation = null;
    this.smsReview = null;
    this.messageDetailGeneration = 0;
    this.airsimPairing = null;
    this.airsimPairingTimer = null;
    this.audio = new AudioLink($('callAudio'), (message, state) => {
      $('phone-audio-state').textContent = message;
      $('phone-audio-state').classList.toggle('call-audio-status',state === 'active');
    });
    this.roaming = bindDataRoaming({
      $, auth:command => this.api.auth(command), signedIn:() => this.real, sessionEpoch:() => this.viewEpoch,
      run:action => action().catch(error => this.toast(error.message,'info')),
      login:async() => {
        this.requireLogin();
        if (this.phoneBusy()) throw Error('请结束当前通话后再验证身份');
        await this.api.loginApproved();
      }
    });
    this.usbShare = bindUsbShare({ $, auth:command=>this.api.auth(command), signedIn:()=>this.real, sessionEpoch:()=>this.viewEpoch });
    this.firmware = new UpdatePackage({
      document, requireStatus:true, getToken: () => this.api.token, request: command => this.api.auth(command),
      reconnect: () => {
        this.requireLogin();
        if (this.phoneBusy()) throw Error('当前有通话占用设备');
        return this.api.loginApproved();
      }
    });
    this.api.awaitingUpdate = () => this.firmware.waiting() && Date.now() < this.firmware.watchUntil;
    const forwardingStores = forwardingJournals({
      stored:key => this.api.stored(key), atomicStored:(key, change) => this.api.atomicStored(key, change),
      getEpoch:() => this.viewEpoch, current:epoch => this.requireCurrent(epoch)
    });
    const common = { document, getToken:() => this.api.token, request:command => this.api.auth(command), confirm:message => window.confirm(message) };
    const storage = { stored:key => this.api.stored(key), atomicStored:(key, change) => this.api.atomicStored(key, change) };
    this.apWifi = new ApConfigurator({
      ...common, ...apWifiJournal(storage), login:() => this.api.loginApproved(),
      blocked:() => !this.real || this.testRunning || this.phoneBusy() || this.wifiBusy || !!this.wifiReceipt() ||
        (!!this.pendingOperation && !['submitted','cancelled','failed'].includes(this.pendingOperation.state))
    });
    window.addEventListener('pagehide', () => this.apWifi.suspend());
    const getDevicePin = () => this.real && this.api.token ? this.api.pin : null;
    this.clientsPanel = new ClientsPanel({
      ...common,
      onClients:clients => { $('clientCount').textContent = String(clients.filter(client => client.active && client.kind !== 'owner').length); }
    });
    this.nasPanel = new NasBridgePanel({ ...common, getDevicePin, ...nasJournal({
      ...storage, getDevicePin, getDb:() => this.api.db, getEpoch:() => this.viewEpoch, current:epoch => this.requireCurrent(epoch)
    }) });
    this.nknPanel = new NknProductPanel({ ...common, root:$('nknControls'), ...nknJournal(storage) });
    const resetAccess = () => { this.nasPanel.reset(); this.nknPanel.reset(); };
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
      keypadInputId:'phone-number', pollWhen:() => this.activePage === 'phone' || this.phone.managing,
      canDial:() => !this.communicationHold(),
      reviewContext:() => this.activePage==='phone'&&!document.hidden ? this.recordsViewEpoch : null,
      confirmManual:message=>confirm(message),
      ensureSession:() => this.api.session.ensure(), context:lease => ({token:this.api.token,lease}),
      request:command => this.api.auth(command), getPending:() => this.pendingOperation,
      setPending:(value,check) => this.savePhoneOperation(value,check),
      archiveKnown:record => this.archivePhoneOperation(record,false),
      archivePending:record => this.archivePhoneOperation(record,true),
      blocked:() => this.testRunning || this.smsBusy || this.wifiBusy || this.apWifi.working || this.apWifi.managing,
      setLease:() => {}
    });
    window.addEventListener('pagehide', () => {
      this.phone.reset();
      this.smsReview = null;
    });
    window.addEventListener('pageshow', event => {
      if (event.persisted) this.renderPendingOperation();
    });
    window.addEventListener('pageshow', event => { if (event.persisted && this.real) this.phone.start(); });
    this.smsManager = new SmsManager({
      document, request:command => {
        if ((this.records?.job || this.records?.needsReview('sms')) && ['delete_sms','restore_sms'].includes(command.op)) throw Error('正在执行批量操作');
        return this.api.auth(command);
      }, reloadInbox:() => this.refreshLists(true),
      confirm:message => confirm(message), clearDetail:() => this.clearMessage(), onTrashRows:() => this.renderRecordActions(), onRead:id => this.markSmsRead(id)
    });
    window.addEventListener('pagehide', () => this.smsManager.reset());
    this.networkPolicy = new NetworkPolicy({
      api:this.api, current:epoch => this.current(epoch), epoch:() => this.viewEpoch,
      refresh:() => this.refreshStatus(), open:() => this.openModal('policyModal'), toast:this.toast
    });
    this.configurationState = new ConfigurationState({document,root:$('workspaceConfiguration'),read:null});
    this.configurationIndicator = new ConfigurationIndicator(command => {
      const token = this.api.token, epoch = this.viewEpoch;
      return () => this.sendConfigurationHint(command,token,epoch);
    });
    document.addEventListener('visibilitychange', () => {
      if (this.configurationEnabled) void this.configurationIndicator.set(!document.hidden);
      if (document.hidden) this.configurationState.reset();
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
      verifySms:() => this.smsManager.permissions(),
      refresh:kind => this.refreshRecords(kind),
      onChange:() => this.renderRecordActions(),
      currentView:kind => {
        const epoch = this.viewEpoch, view = this.recordsViewEpoch, page = kind === 'call' ? 'phone' : 'messages';
        return () => this.current(epoch) && this.recordsViewEpoch===view && this.activePage === page &&
          (kind === 'call' || $('trashCard').hidden === (kind !== 'trash'));
      }
    });
    this.bind();
  }

  bind() {
    const click = (id, fn) => $(id).addEventListener('click', () => Promise.resolve().then(fn).catch(error => this.toast(error.message, 'info')));
    click('endSession', () => this.signOut());
    click('accountLogout', () => this.signOut());
    click('accountReauth', () => this.reauthenticateAccount());
    click('copyDeviceKey', () => this.copyText(this.api.pin,'设备公钥已复制'));
    click('accountCopyBrowser', () => this.copyText(this.browserKey(),'浏览器公钥已复制'));
    click('configurationStart', () => this.setConfiguration(true));
    click('configurationStop', () => this.setConfiguration(false));
    click('connectDevice', () => this.real ? location.hash = 'account' : this.openLogin());
    click('checkUpdate', () => {
      this.requireLogin();
      this.openModal('firmwareModal');
      return this.firmware.query();
    });
    $('deviceLoginForm').addEventListener('submit', event => { event.preventDefault(); void this.loginPassword(); });
    click('browserLogin', () => this.loginApproved());
    $('ownerSetupForm').addEventListener('submit', event => { event.preventDefault(); void this.setupOwner(); });
    $('browserPairForm').addEventListener('submit', event => { event.preventDefault(); void this.requestPairing(); });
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
    click('otpClear', () => this.runRecordAction('sms',false,this.getMessages().filter(message=>message.code).map(message=>message.id)));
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
    click('networkOwnerLogin', async () => {
      if (this.phoneBusy() || this.callTest.running || this.wifiBusy) throw Error('请先结束正在处理的操作');
      await this.api.loginApproved();
      await this.refreshStatus();
    });
    click('networkDetailsRefresh', () => this.refreshStatus());
    click('trashButton', () => this.openTrash());
    click('trashBack', () => this.closeTrash());
    click('sms-login', async () => {
      if (this.phoneBusy() || this.callTest.running || this.smsManager.active) throw Error('请先结束正在执行的操作');
      const epoch = this.viewEpoch;
      await this.api.loginApproved();
      this.requireCurrent(epoch);
      const ready = await this.smsManager.permissions();
      this.requireCurrent(epoch);
      $('sms-management-state').textContent = ready ? '已验证所有者身份。' : '当前设备或账号暂未提供短信管理权限。';
      if (ready && !$('trashCard').hidden) await this.smsManager.loadTrash(true);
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
    click('eventsRestart', () => {
      if (this.eventSync.active) return;
      this.eventSync.reset();
      this.deviceEvents = {sms:[], calls:[]};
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
    click('processRefresh', () => this.readProcesses());
    $('processFilter').addEventListener('input', () => this.renderProcesses());
    $('processHideSleeping').addEventListener('change', () => this.renderProcesses());
    $$('[data-test]').forEach(button => button.addEventListener('click', () => this.runTest(button.dataset.test).catch(error => this.toast(error.message, 'info'))));
    click('testCopy', () => this.copyText($('testReport').textContent, '测试结果已复制'));
    click('testStop', () => { this.stopTestRequested = true; return this.callTest.stop(); });
    click('receiptQuery', () => this.queryReceipt());
    click('diagnosticsCopy', () => this.copyDiagnostics());
    this.archive = new HistoryArchive({request:command => this.api.auth(command)});
    window.addEventListener('pagehide', () => this.archive.reset());
    window.addEventListener('pageshow', event => { if (event.persisted && this.real && this.activePage === 'history') void this.archive.open(); });
    $$('[data-refresh-page]').forEach(button => button.addEventListener('click', () => this.refreshAll().catch(error => this.toast(error.message, 'info'))));
    this.api.onSessionChange = active => {
      if (active || !this.real) return;
      this.viewEpoch++;
      this.real = false;
      this.smsReview = null;
      this.smsRead.clear();
      document.documentElement.dataset.session = 'signed-out';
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
      this.eventSync.reset();
      this.roaming.reset();
      void this.callTest.stop(false);
      this.apWifi.suspend();
      this.clientsPanel.reset();
      this.firmware.reset();
      this.nasPanel.reset(); this.nknPanel.reset();
      this.stopPolling(); this.phone.reset();
      window.location.reload();
    };
  }

  async init() {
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
      if (!this.api.identity) $('connectionLabel').textContent = '设备暂不可用';
    } finally {
      this.updateLoginButtons(false);
    }
  }

  openLogin() {
    const target = this.api.identity?.owner_setup_available ? $('#firstOwnerUsb a') : $('loginUsername');
    target.focus();
  }
  renderEnrollment() {
    const setup = this.api.identity.owner_setup_available === true && !this.api.identityChanged;
    $('firstOwnerUsb').hidden = $('firstOwnerDetails').hidden = !setup;
    $('deviceLoginForm').hidden = $('browserLogin').hidden = $('browserPairDetails').hidden = setup;
    if (setup) $('loginStatus').textContent = '设备尚未初始化所有者。';
  }
  updateLoginButtons(busy) {
    const ready = Boolean(this.api.db && this.api.identity);
    $('passwordLogin').disabled = busy || !ready;
    for (const id of ['browserLogin','requestPairing','setupOwner']) $(id).disabled = busy || !ready || this.api.identityChanged;
  }
  browserKey() {
    return Array.from(this.api.publicKey || [],byte => byte.toString(16).padStart(2,'0')).join('');
  }
  renderBrowserKeys() {
    const value = this.browserKey();
    for (const id of ['clientPublicKey','accountBrowserKey','pairBrowserKey']) $(id).textContent = value;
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
      this.renderAccount();
      $('accountSession').textContent = '已重新验证此浏览器。';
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
          value.result.expires_in_seconds !== 25) throw Error('设备未确认配置提示');
      if (this.current(epoch) && !document.hidden) $('accountIndicator').textContent = command.active ? '当前标签页已开启配置提示。' : '当前标签页已结束配置。';
    } catch {
      if (this.current(epoch) && !document.hidden) $('accountIndicator').textContent = '设备暂未确认配置提示。';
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
    this.api.logout();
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
  async loginApproved() {
    if ($('browserLogin').disabled) return;
    this.updateLoginButtons(true);
    try { await this.api.loginApproved(); await this.afterLogin(); }
    catch (error) { $('loginStatus').textContent = error.message; }
    finally { this.updateLoginButtons(false); }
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
    $('pendingOperationCard').hidden = !op;
    $('pendingPhoneLink').hidden = op?.type !== 'call';
    $('pendingOperationQuery').hidden = $('pendingOperationClear').hidden = op?.type === 'call';
    $('phone-sms-pending').hidden = op?.type !== 'sms';
    $('pendingSmsReview').hidden = !this.reviewableSms();
    this.onSmsChange?.();
    if (!op) return;
    $('pendingOperationState').textContent = ['submitted', 'cancelled', 'failed', 'unknown'].includes(op.state) ? ({ submitted:'已提交', cancelled:'已取消', failed:'已失败', unknown:'状态未知' }[op.state]) : op.submit_started ? '结果待确认' : '已准备';
    $('pendingOperationDetail').textContent = `类型：${op.type === 'sms' ? '短信发送' : '通话操作'}\n操作 ID：${op.id}\n动作：${op.action}\n状态：${op.state}\n创建时间：${new Date(op.created_at).toLocaleString('zh-CN')}\n\n此记录只含操作编号，不含短信正文、密码或会话令牌。`;
    $('pendingOperationQuery').disabled = !!this.smsBusy;
    $('pendingOperationClear').disabled = !!this.smsBusy || !this.canCloseOperation(op);
    $('pendingOperationClear').textContent=op.state==='prepared'?'放弃未发送操作':'归档并关闭';
    $('receiptType').value = op.type === 'sms' ? 'sms_operation' : 'call_operation';
    $('receiptId').value = op.id;
  }
  async restorePendingOperation() {
    this.pendingOperation = await this.api.loadOperation('current');
    this.persistedOperation = this.pendingOperation && {...this.pendingOperation};
    this.renderPendingOperation();
    if (this.pendingOperation?.submit_started) this.toast('发现上次未确认的操作，请在“工具与诊断”查询原操作，不要重复发送', 'info');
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
    this.viewEpoch++;
    this.real = true;
    this.nknPanel.reset();
    this.firmware.reset();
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
      this.refreshNknTopbar = bindUsageCounts($('nknTopbarCounts'), readUsage);
      bindUsageCounts($('nknToolsCounts'), readUsage, {autoRefresh:false});
    }
    $('.workspace-card').setAttribute('href', '#settings');
    this.onAuthenticated();

    this.inboxVisibility = this.inboxCursor = this.callsCursor = null; this.inboxTotal = this.callsTotal = null;
    this.getMessages().splice(0); this.getCalls().splice(0);
    this.renderMessages(); this.renderCalls();
    this.getWifiNetworks().splice(0); this.renderWifi();
    this.prepareRealModeView();
    this.forwardPanel.reset();
    this.forwardHistory.reset();
    this.clientsPanel.reset();
    $('clientCount').textContent = '—';
    this.emit('所有者登录成功', 'g');
    await this.restorePendingOperation();
    await this.networkPolicy.restore();
    await this.refreshAll();
    this.phone.start();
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
    this.listPoll = setInterval(() => {
      if (document.hidden) return;
      this.refreshLists();
      if (this.activePage === 'sim') void this.roaming.poll();
    }, 12000);
  }
  stopPolling() { clearInterval(this.poll); clearInterval(this.listPoll); this.poll = this.listPoll = null; }

  onPage(page) {
    if (this.activePage !== page && ['phone','messages'].includes(this.activePage)) {
      this.recordsViewEpoch++;
      this.records.reset();
      this.closeCallDetail();
    }
    if (this.activePage === 'messages' && page !== 'messages') {
      this.messageDetailGeneration++;
      if (!this.smsManager.active) {
        this.smsManager.select(null);
        this.clearMessage();
      }
      this.closeTrash(false);
    }
    if (page === 'messages') void this.smsManager.permissions();
    if (this.activePage === 'history' && page !== 'history') this.archive.reset();
    if (page === 'history') void this.archive.open();
    if (this.activePage === 'network' && page !== 'network') this.cancelNetworkTest();
    if (this.activePage === 'sim' && page !== 'sim') this.roaming.reset();
    if (page === 'sim') void this.roaming.read();
    if (page === 'settings') void this.usbShare.read();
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
      this.configurationState.read = null;
      this.configurationState.reset();
      this.nknPanel.reset();
    }
    if (this.activePage === 'wifi-setup' && page !== 'wifi-setup') this.apWifi.suspend();
    this.activePage = page;
    if (page === 'account') this.renderAccount();
    if (page === 'phone') {
      void this.readTestCapabilities();
      void this.phone.refresh();
    }
    if (page === 'wifi-setup') void this.apWifi.open().catch(error => this.toast(error.message, 'info'));
    if (page === 'bluetooth') void this.bluetoothPanel.read();
    else this.bluetoothPanel.reset();
    if (page === 'security') void this.loadSecurityPage();
    if (page === 'events') { this.renderEvents(); this.renderDeviceEvents(); void this.readDeviceEvents(); }
    if (page === 'forwarding') void this.forwardPanel.enter();
    if (page === 'processes') this.readProcesses().catch(error => { $('processState').textContent = error.message; });
    if (page === 'tools') {
      this.configurationState.read = options => this.readConfiguration(options);
      this.configurationState.reset();
      this.emit('打开工具与诊断', 'b');
      void this.readTestCapabilities();
    }
  }

  async refreshAll() {
    if (!this.real) { this.openLogin(); return; }
    await Promise.allSettled([this.refreshStatus(), this.refreshLists()]);
  }
  async readSnapshot(command, current) {
    // Core uses a shared state lock. Give short overlapping reads time to finish.
    for (const delay of [0,300,750]) {
      if (delay) await new Promise(resolve=>setTimeout(resolve,delay));
      if (!current()) throw Error('当前读取已结束');
      try { return await this.api.auth(command); }
      catch (error) {
        if (error.coreCode!=='busy' || delay===750) throw error;
      }
    }
  }
  async refreshStatus() {
    if (!this.real) return;
    const epoch = this.viewEpoch, generation = ++this.statusGeneration;
    const current=()=>this.current(epoch)&&generation===this.statusGeneration;
    const read=op=>this.readSnapshot({op},current);
    $('syncTime').textContent = '更新中…';
    const [system, line, call] = await Promise.allSettled(['system_status','line_status','call_status'].map(read));
    if (!current()) return;
    const [network] = await Promise.allSettled([read('network_diagnostics')]);
    if (!current()) return;
    let basic;
    if (network.value?.available !== true && $('#page-network').classList.contains('active')) {
      basic = await read('network_status').catch(() => null);
      if (!current()) return;
    }
    const failures = [];
    $('healthLabel').textContent = system.status === 'fulfilled' ? '设备在线' : '设备状态待确认';
    $('heroConnection').textContent = system.status === 'fulfilled' ? '设备在线' : '状态待确认';
    if (system.status === 'fulfilled') {
      try { this.renderSystem(system.value); } catch { failures.push('硬件'); }
    } else {
      this.drawHardwareTrend(null,null,null);
      failures.push('硬件');
    }
    if (line.status === 'fulfilled') this.renderLine(line.value); else failures.push('SIM');
    if (network.status === 'fulfilled') { try { this.renderNetwork(network.value,basic); } catch { failures.push('网络'); } }
    else {
      this.renderNetwork({available:false,reason:network.reason?.message},basic);
      failures.push('网络');
    }
    if (call.status === 'fulfilled') this.renderCallStatus(call.value); else failures.push('通话');
    $('settingsRelease').textContent = this.systemPrev?.firmware_version ? `v${this.systemPrev.firmware_version}` : '版本待读取';
    $('syncTime').textContent = failures.length ? `${failures.join('、')}更新失败` : `刚刚 · ${new Date().toLocaleTimeString('zh-CN', { hour:'2-digit', minute:'2-digit' })}`;
    if (failures.length) this.emit(`状态更新失败：${failures.join('、')}；保留上次数据`, 'n');
  }
  async refreshLists(force = false) {
    if (!this.real) return;
    if (this.listsBusy && !force) return;
    this.listsBusy = true;
    const epoch = this.viewEpoch, generation = ++this.listGeneration;
    const current=()=>this.current(epoch)&&generation===this.listGeneration;
    try {
      const [inbox, calls] = await Promise.allSettled(['inbox_recent','calls_recent'].map(op=>
        this.readSnapshot({op,before:null,limit:16},current)));
      if (!current()) return;
      if (inbox.status === 'fulfilled') this.applyInbox(inbox.value,force);
      else this.emit(`短信列表更新失败：${inbox.reason?.message || '请求失败'}`, 'n');
      if (calls.status === 'fulfilled') this.applyCalls(calls.value,force);
      else this.emit(`通话列表更新失败：${calls.reason?.message || '请求失败'}`, 'n');
      return {sms:inbox.status==='fulfilled',call:calls.status==='fulfilled'};
    } finally { if (generation === this.listGeneration) this.listsBusy = false; }
  }
  async loadMoreMessages() {
    this.requireLogin();
    if (!this.inboxCursor || this.listsBusy) return;
    const epoch = this.viewEpoch, generation = this.listGeneration;
    $('moreMessages').disabled = true; $('moreMessages').textContent = '加载中…';
    try {
      const page = await this.api.auth({ op:'inbox_recent', before:this.inboxCursor, limit:16 }); this.requireCurrent(epoch);
      if (generation !== this.listGeneration) return;
      if (page.visibility_seq !== this.inboxVisibility || !page.cursor ||
          page.cursor.db_epoch !== this.inboxCursor?.db_epoch) {
        await this.refreshLists(true);
        return;
      }
      this.appendInbox(page); this.inboxCursor = page.cursor; this.inboxTotal = page.total;
      $('moreMessages').hidden = this.getMessages().length >= Number(page.total);
    } catch (error) { this.toast(error.message, 'info'); }
    finally { $('moreMessages').disabled = false; $('moreMessages').textContent = '加载更多短信'; }
  }
  async loadMoreCalls() {
    this.requireLogin();
    if (!this.callsCursor || this.listsBusy) return;
    const epoch = this.viewEpoch, generation = this.listGeneration;
    $('moreCalls').disabled = true; $('moreCalls').textContent = '加载中…';
    try {
      const page = await this.api.auth({ op:'calls_recent', before:this.callsCursor, limit:16 }); this.requireCurrent(epoch);
      if (generation !== this.listGeneration) return;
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
    this.drawHardwareTrend(cpu,memUsed,temp);
  }
  cpuPercent(prev, next) {
    const values = [prev?.cpu_busy_ticks, prev?.cpu_total_ticks, next?.cpu_busy_ticks, next?.cpu_total_ticks];
    if (!prev || values.some(v => !Number.isSafeInteger(v) || v < 0) || next.cpu_total_ticks <= prev.cpu_total_ticks || next.cpu_busy_ticks < prev.cpu_busy_ticks) return null;
    return Math.max(0, Math.min(100, Math.round((next.cpu_busy_ticks - prev.cpu_busy_ticks) / (next.cpu_total_ticks - prev.cpu_total_ticks) * 100)));
  }
  drawHardwareTrend(cpu,memory,temp) {
    this.temps=[...this.temps,temp].slice(-30);
    const validTemps=this.temps.filter(value=>value!==null);
    const spark=validTemps.length>1 ? plot(this.temps,{
      width:100,top:2,bottom:26,min:Math.min(...validTemps)-1,max:Math.max(...validTemps)+1
    }).line : '';
    $('hwTempLine').setAttribute('d',spark);
    $('overviewTempLine').setAttribute('d',spark);
    const tempState=$('hwTempState');
    tempState.textContent=temp===null?'等待采样':'实时';
    tempState.classList.toggle('success',temp!==null);

    this.resources=[...this.resources,[cpu,memory]].slice(-60);
    const bounds={width:600,top:6,bottom:154,min:0,max:100};
    const haveCpu=drawSeries('hwTrendPath','hwAreaPath',this.resources.map(pair=>pair[0]),bounds);
    const haveMemory=drawSeries('hwMemoryTrendPath',null,this.resources.map(pair=>pair[1]),bounds);
    $('hwTrendState').textContent=cpu===null && memory===null?'当前采样缺失':
      haveCpu || haveMemory?'本次会话采样':'等待更多样本';
  }

  communicationHold() {
    const state=this.line?.status;
    return state && state!=='ready' && Object.hasOwn(LINE,state) ? LINE[state] : '';
  }

  renderLine(line) {
    const previous=this.communicationHold();
    this.line = line;
    if (previous!==this.communicationHold()) {
      this.onSmsChange?.();
      this.phone.render();
      this.updateTestButtons();
    }
    const label = LINE[line.status] || 'SIM 状态未知';
    $('simLineState').textContent = label;
    $('.device-tags span:first-child').innerHTML = `${icon('signal')}${label}`;
    $('phoneLineState').textContent = label;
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
    const badge=$('.network-primary .pill');
    badge.textContent=connected?'已连接':'未连接';
    badge.classList.toggle('success',connected);
    badge.classList.toggle('neutral',!connected);
    $('.connection-flow .flow-node:nth-child(3) small').textContent = text(link.ipv4, location.hostname);
  }

  drawTraffic(sample) {
    const available=sample.available===true;
    const rx=available?networkRate(sample.rx_bytes_per_second):null;
    const tx=available?networkRate(sample.tx_bytes_per_second):null;
    $('.chart-total strong').textContent=rx===null&&tx===null?
      (sample.available===true?'等待蜂窝采样':'设备暂未提供网络监测'):rate(rx)+' / '+rate(tx);
    $('networkReceiveRate').textContent=rate(rx);
    $('networkSendRate').textContent=rate(tx);
    this.traffic=[...this.traffic,[rx,tx]].slice(-60);
    const measured=this.traffic.flat().filter(value=>value!==null);
    const max=Math.max(125000,...measured);
    const bounds={width:700,top:10,bottom:158,min:0,max};
    $$('.traffic-chart .chart-y span').forEach((axis,index)=>{
      axis.textContent=index===4?'0':measured.length?rate(max*(4-index)/4):'—';
    });
    for (const [index,line,area,barSeries] of [[0,'lineCell','areaCell','networkReceiveBars'],[1,'lineWifi','areaWifi','networkSendBars']]) {
      const series=this.traffic.map(pair=>pair[index]);
      drawSeries(line,area,series,bounds);
      const recent=series.slice(-8);
      const values=[...Array(8-recent.length).fill(null),...recent];
      [...$(barSeries).children].forEach((bar,i)=>{
        const value=values[i];
        bar.style.setProperty('--sample-height',value>0?Math.max(4,100*value/max)+'%':'0%');
      });
    }
  }

  renderNetwork(sample,basic) {
    this.network = sample;
    renderNetworkLinks(sample,basic);
    this.renderNetworkTestLinks(sample);
    void this.networkPolicy.observe(sample);
    this.drawTraffic(sample);
    if (sample.available === false && this.systemPrev?.wifi) this.renderWifiLink(this.systemPrev.wifi);
    const c = sample.cellular || {}, cell = c.serving_cell || {}, devices = Array.isArray(sample.devices) ? sample.devices : [];
    const wifi = devices.find(d => d.kind === 'wifi' && String(d.state).startsWith('100 '));
    const modem = devices.find(d => d.kind === 'cellular' && String(d.state).startsWith('100 '));
    const ip = d => Array.isArray(d?.ipv4) ? String(d.ipv4[0] || '').split('/')[0] : '';
    if (wifi) this.renderWifiLink({ connected:true, interface:wifi.interface, ipv4:ip(wifi) });
    const usage = sample.usage || {}, policy = sample.policy || {};
    const total = finite(usage.total_bytes), limit = policy.enabled ? finite(policy.limit_bytes) : null;
    const metric = $$('.metric-card')[2];
    if (metric) { metric.querySelector('.metric-bottom strong').textContent = total === null ? '—' : (total / 1e9).toFixed(2); metric.querySelector('.metric-bottom>span').textContent = limit ? `/ ${(limit / 1e9).toFixed(0)} GB` : '/ 未设限额'; const bar = metric.querySelector('.mini-progress i'); if (bar) bar.style.width = `${limit && total !== null ? Math.min(100, total / limit * 100) : 0}%`; }
    const signal = finite(c.signal_percent);
    const quality = this.applySignal(signal);
    $('.signal-meta>div:nth-child(2) strong').textContent = text(c.operator, '未知');
    $('.signal-meta>div:first-child strong').textContent = Array.isArray(c.access_technologies) ? c.access_technologies.join(' / ').toUpperCase() : '—';
    const frequencies=servingFrequencies(cell);
    const values = { simDownlink:frequencies.downlink??'—',simUplink:frequencies.uplink??'—',simBandwidth:frequencies.bandwidth??'—',simOperator:text(c.operator), simTech:Array.isArray(c.access_technologies) ? c.access_technologies.join(' / ').toUpperCase() : '—', simRegistration:({home:'已注册',roaming:'漫游',searching:'搜索中',denied:'注册被拒绝'})[c.registration] || text(c.registration), simQuality:quality, simRsrp:finite(cell.rsrp) === null ? '—' : `${cell.rsrp} dBm`, simRsrq:finite(cell.rsrq) === null ? '—' : `${cell.rsrq} dB`, simSinr:finite(cell.sinr) === null ? '—' : `${cell.sinr} dB`, simBand:Number.isInteger(cell.channel_derived?.band) ? `Band ${cell.channel_derived.band}` : '—', simEarfcn:Number.isInteger(cell.earfcn) ? String(cell.earfcn) : '—', simPci:cell.physical_cell_id == null ? '—' : String(cell.physical_cell_id), simCell:/^[0-9a-f]+$/i.test(String(cell.cell_id ?? '')) ? `0x${cell.cell_id}` : '—', simTac:/^[0-9a-f]+$/i.test(String(cell.tracking_area_code ?? '')) ? `0x${cell.tracking_area_code}` : '—', simReg:text(c.registration), simModem:text(c.state), simPlmn:text(c.operator_code), simPercent:signal === null ? '—' : `${signal}%`, simBands:Array.isArray(c.configured_bands) ? c.configured_bands.join(', ') : '—', simData:sample.available===true ? (modem?'已连接':'未连接') : '状态未确认' };
    Object.entries(values).forEach(([id, value]) => { if ($(id)) $(id).textContent = value; });
    const summary = $('.usage-summary');
    summary.querySelector('strong').textContent = total === null ? '—' : bytes(total);
    summary.querySelector(':scope > span').textContent = limit === null ? '—' : `/ ${bytes(limit)}`;
    $('.network-side .progress-track i').style.width = `${limit && total !== null ? Math.min(100, total / limit * 100) : 0}%`;
  }

  mapMessage(m) {
    const preview=text(m.display?.preview,'（正文为空）'), time=smsTime(m.display?.timestamp);
    return {id:m.id,from:text(m.display?.sender,'未知发件人'),preview,body:preview,time:time.short,date:time.full,
      code:otpOf(preview),read:this.smsRead.has(m.id)||m.read===true?true:m.read===false?false:null,color:'green',real:true};
  }
  mapCall(c) {
    const view=callView(c);
    return {id:view.id,number:view.number,label:view.label,ended:view.ended,live:view.live};
  }
  applyInbox(page,force = false) {
    const rows=this.getMessages(),list=Array.isArray(page.messages)?page.messages.map(message=>this.mapMessage(message)):[];
    const latestIds=new Set(list.map(message=>message.id));
    const preserve=!force && rows.length>16 && list.length===16 && typeof page.visibility_seq==='string' &&
      page.visibility_seq===this.inboxVisibility && typeof page.cursor?.db_epoch==='string' &&
      page.cursor.db_epoch===this.inboxCursor?.db_epoch &&
      rows.some(row=>latestIds.has(row.id));
    const combined=preserve?[...list,...rows.filter(row=>!latestIds.has(row.id))]:list;
    rows.splice(0,rows.length,...combined);
    this.inboxVisibility=page.visibility_seq;
    if (!preserve) this.inboxCursor=page.cursor;
    this.inboxTotal=page.total;
    this.renderRecordActions();
    $('moreMessages').hidden=!this.inboxCursor || rows.length>=Number(this.inboxTotal);
    $('#page-overview .metric-card:first-child .metric-bottom strong').textContent=Number.isSafeInteger(page.total)?String(page.total):'—';
  }
  markSmsRead(id) {
    if (this.smsRead.size>=1024) this.smsRead.delete(this.smsRead.values().next().value);
    this.smsRead.add(id);
    const message=this.getMessages().find(row=>row.id===id);
    if (message && message.read!==true) {
      message.read=true;
      this.renderMessages();
    }
  }
  appendInbox(page) {
    const ids = new Set(this.getMessages().map(m => m.id));
    this.getMessages().push(...(page.messages || []).filter(m => !ids.has(m.id)).map(m => this.mapMessage(m)));
    this.renderRecordActions();
  }
  applyCalls(page,force = false) {
    const list = Array.isArray(page.calls) ? page.calls : [];
    if (!force && this.getCalls().length > 16) return;
    this.getCalls().splice(0, this.getCalls().length, ...list.map(c => this.mapCall(c)));
    this.callsCursor = page.cursor; this.callsTotal = page.total;
    this.renderRecordActions();
    $('moreCalls').hidden = !page.cursor || this.getCalls().length >= Number(page.total);
    $('allCalls').disabled = $('moreCalls').hidden;
  }
  appendCalls(page) {
    const ids = new Set(this.getCalls().map(c => c.id));
    this.getCalls().push(...(page.calls || []).filter(c => !ids.has(c.id)).map(c => this.mapCall(c)));
    this.renderRecordActions();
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
    } catch (error) {
      if (this.current(epoch) && generation === this.messageDetailGeneration) panel.querySelector('[role="status"]').textContent = error.message;
      return;
    }
    if (!this.current(epoch) || generation !== this.messageDetailGeneration) return;
    const message = this.getMessages().find(m => m.id === id);
    const body = typeof detail.text==='string'&&detail.text ? detail.text : '（没有文字正文）';
    const date = smsTime(detail.timestamp).full;
    const sender = text(detail.sender, message?.from || '短信');
    if (message) Object.assign(message, { body, date, from:sender });
    const status = panel.querySelector('[role="status"]');
    const header = panel.querySelector('.detail-top');
    if (!status || !header) return;
    header.insertAdjacentHTML('beforeend', `<div class="detail-person"><span class="avatar ${message?.color || 'green'}" aria-hidden="true">${escapeHtml(sender.slice(0,1))}</span><div><h2>${escapeHtml(sender)}</h2><p>设备 SIM 1 · 收件箱</p></div></div><span class="detail-date">${escapeHtml(date)}</span>`);
    status.outerHTML = `<div class="message-body">${escapeHtml(body)}</div><div class="message-meta"><span>${icon('sim')} SIM 1</span><span>${icon('check')} 已保存到设备</span><span>本地存储</span></div><div class="detail-actions"><button class="button primary" data-detail-action="reply">${icon('message')}回复</button></div>`;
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
    const epoch=this.viewEpoch;
    check();
    if (!op || this.pendingOperation!==op || op.state!=='prepared' || op.submit_started || !this.reviewableSms())
      throw Error('应先核对原操作，不能再次提交');
    const line=await this.api.auth({op:'line_status'});
    this.requireCurrent(epoch); check();
    if (line.status!=='ready'||line.line!==op.line) throw Error('SIM 线路已变化，尚未发送。请放弃后重新准备。');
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
  async openTrash() {
    this.requireLogin();
    if (this.records.job) return;
    this.recordsViewEpoch++;
    this.records.reset();
    this.messageDetailGeneration++;
    this.smsManager.select(null);
    this.clearMessage();
    $('messagesWorkspace').hidden = true;
    $('trashCard').hidden = false;
    $('sms-management-state').textContent = '正在核对短信管理权限…';
    const ready = await this.smsManager.permissions();
    if ($('trashCard').hidden) return;
    if (!ready) {
      $('sms-management-state').textContent = '当前会话无法读取回收站，请验证所有者身份。';
      return;
    }
    await this.smsManager.loadTrash(true);
  }
  closeTrash(returnFocus = true) {
    const wasVisible = !$('trashCard').hidden;
    $('trashCard').hidden = true;
    $('messagesWorkspace').hidden = false;
    this.smsManager.preview++;
    $('trash-detail').textContent = '';
    if (wasVisible) { this.recordsViewEpoch++; this.records.reset(); }
    if (wasVisible && returnFocus) $('trashButton').focus();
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
      const locked=!!state.job || state.needsReview(kind);
      $(kind+'Select').disabled=locked || (!state.modes[kind] && !records.size);
      $(kind+'Batch').hidden=!state.modes[kind];
      $(kind+'Batch').disabled=locked || !state.selected[kind].size;
      $(kind+'Clear').disabled=locked;
      $(kind+'Reconcile').hidden=!state.needsReview(kind);
      $(kind+'Reconcile').disabled=!!state.job;
      $(kind+'AllShown').hidden=!state.modes[kind];
    };
    update('sms',new Set(this.getMessages().map(row=>row.id)));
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
    $('otpClear').disabled=!!state.job || state.needsReview('sms') || !this.getMessages().some(message=>message.code);
    this.renderMessages();
    this.renderCalls();
    for (const kind of ['sms','trash','call']) {
      const shown=this.visibleRecordIds(kind), button=$(kind+'AllShown');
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
    if (this.smsManager.active || this.smsManager.loading || this.smsManager.uncertain || this.phoneBusy() || this.callTest.running)
      throw Error('请先结束或核对正在进行的操作');
    const epoch=this.viewEpoch, view=this.recordsViewEpoch;
    $(kind+'RecordsState').textContent='正在核对操作范围…';
    const message=await this.records.execute(kind,all,ids);
    if (this.current(epoch) && view===this.recordsViewEpoch) $(kind+'RecordsState').textContent=message;
  }
  closeCallDetail() {
    this.callDetailView=(this.callDetailView || 0)+1;
    $('callDetailCard').hidden=true;
    $('callDetailOutput').textContent='';
  }
  async openCallDetail(id) {
    this.requireLogin();
    const epoch=this.viewEpoch, generation=++this.callDetailView;
    const current=()=>this.current(epoch) && generation===this.callDetailView && this.activePage==='phone';
    $('callDetailCard').hidden=false;
    $('callDetailOutput').textContent='正在读取通话详情…';
    try {
      const reply=await this.api.auth({op:'call_detail',call_id:id});
      if (!current()) return;
      if (reply?.id!==id) throw Error('通话详情与所选记录不匹配');
      const view=callView(reply);
      $('callDetailOutput').textContent=[text(reply.number,'号码未知'),view.label].join('\n');
      try { await this.api.auth({op:'notification_read',entity:'calls',record_id:id}); }
      catch (error) { if (current()) this.toast('通话提示未能标为已读：'+error.message,'info'); }
    } catch (error) { if (current()) $('callDetailOutput').textContent=error.message; }
  }

  async scanWifi() {
    this.requireLogin();
    if (this.wifiScanBusy || this.wifiBusy || this.wifiReceipt()) return;
    const epoch = this.viewEpoch, button = $('scanWifi');
    this.wifiScanBusy = button.disabled = true;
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
      const networks = this.getWifiNetworks();
      networks.splice(0,networks.length,...result.networks.map(n => ({
        name:n.ssid, detail:`${n.frequency_mhz} MHz · 信号 ${n.strength}% · ${({wpa2_personal:'WPA2',open:'开放网络',unsupported:'不支持此加密'})[n.security]}`,
        selectable:n.selectable && !n.connected, connected:n.connected
      })));
      this.renderWifi();
      $('.wifi-card .pill').textContent = !result.wifi_enabled ? 'Wi-Fi 已关闭' : result.scan_requested ? `本次发现 ${networks.length} 个` : `缓存 ${networks.length} 个`;
    } finally {
      this.wifiScanBusy = button.disabled = false;
    }
  }
  wifiReceipt() {
    try {
      const entry = JSON.parse(sessionStorage.getItem('rsh-station-wifi'));
      return entry?.pin === this.api.pin && /^[a-f0-9-]{36}$/.test(entry.key) &&
        Number.isSafeInteger(entry.started) && entry.started <= Date.now() && Date.now() - entry.started < 300000 ? entry : null;
    } catch { return null; }
  }
  openWifi(ssid = '') {
    this.requireLogin();
    $('wifiSsid').value = ssid;
    $('wifiPassphrase').value = '';
    $('wifiSaveWhenReady').checked = false;
    this.wifiTrial = null;
    const receipt = this.wifiReceipt();
    $('wifiTrialState').textContent = receipt ? '发现上次试连回执，可查询原进度。' : '切换网络可能使当前页面暂时断开，请准备备用维护连接。';
    $('wifiBegin').disabled = !!receipt;
    $('wifiTrialQuery').disabled = !receipt;
    $('wifiConfirm').hidden = $('wifiCancelTrial').hidden = true;
    this.openModal('wifiModal');
  }
  async beginWifi() {
    this.requireLogin();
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
    $('wifiBegin').disabled = true;
    $('wifiTrialQuery').disabled = false;
    try {
      const result = await this.api.auth({op:'wifi_begin',idempotency_key:receipt.key,ssid,passphrase,save_when_ready:autoSave});
      this.requireCurrent(epoch);
      this.renderWifiTrial(result,receipt);
    } catch (error) {
      if (this.current(epoch)) $('wifiTrialState').textContent = '连接结果未确认，请查询原进度。';
      throw error;
    } finally { this.wifiBusy = false; }
  }
  async wifiAction(op) {
    this.requireLogin();
    if (this.wifiBusy || this.phoneBusy() || this.callTest.running) return;
    const receipt = this.wifiReceipt(), epoch = this.viewEpoch;
    if (!receipt) throw Error('试连回执已到期，请重新打开配网窗口');
    const reads = op === 'wifi_status', state = this.wifiTrial?.state;
    if (!reads && (!this.wifiTrial || (op === 'wifi_confirm' && (state !== 'ready' || receipt.autoSave)) ||
        (op === 'wifi_cancel' && !['starting','connecting','ready'].includes(state)))) return;
    this.wifiBusy = true;
    try {
      const command = reads ? {op:'wifi_connect_status',idempotency_key:receipt.key} : {op,trial_id:this.wifiTrial.trial_id};
      const result = await this.api.auth(command);
      this.requireCurrent(epoch);
      this.renderWifiTrial(result,receipt);
    } finally { this.wifiBusy = false; }
  }
  renderWifiTrial(result,receipt) {
    const names = {starting:'正在开始',connecting:'正在连接',ready:'已连接，等待确认',saving:'正在保存',saved:'已保存',rolled_back:'已恢复原连接',unknown:'结果待确认'};
    if (!/^[a-f0-9]{64}$/.test(result?.trial_id) || !Object.hasOwn(names,result.state) ||
        (this.wifiTrial && this.wifiTrial.trial_id !== result.trial_id)) throw Error('试连回执不匹配，请查询原进度');
    if (this.wifiReceipt()?.key !== receipt.key) return;
    this.wifiTrial = result;
    if (['saved','rolled_back'].includes(result.state)) {
      sessionStorage.removeItem('rsh-station-wifi');
      this.wifiTrial = null;
      $('wifiBegin').disabled = false;
      $('wifiTrialQuery').disabled = true;
    }
    $('wifiTrialState').textContent = `${receipt.autoSave && result.state === 'ready' ? '连接成功，正在保存' : names[result.state]} · 剩余 ${finite(result.expires_in_seconds) || 0} 秒`;
    $('wifiConfirm').hidden = result.state !== 'ready' || receipt.autoSave === true;
    $('wifiCancelTrial').hidden = !['starting','connecting','ready'].includes(result.state);
  }

  openPolicy() {
    this.requireLogin();
    this.networkPolicy.show();
  }

  renderCallStatus(status) {
    const metric = $('#page-overview .metric-card:nth-child(2)');
    const calls = Array.isArray(status.live_calls) ? status.live_calls.filter(call => call.modem_state !== 7) : [];
    const incoming = calls.some(call => call.modem_state === 3 && call.state === 'ringing_in');
    const active = calls.length > 0;
    const label = incoming ? '有来电' : active ? '通话中' : this.line?.status === 'ready' ? '可接听' : LINE[this.line?.status] || '状态未知';
    metric.querySelector('.metric-bottom strong').textContent = label;
    metric.querySelector('.pill').textContent = active ? '活动通话' : '当前空闲';
    $('phoneActivity').hidden = !active || this.callTest.running;
    $('phoneActivity').textContent = label+' · 打开电话';
  }

  renderNetworkTestLinks(sample) {
    const links = sample?.available === true && Array.isArray(sample.devices) ?
      sample.devices.slice(0,16).filter(isNetworkTestLink) : [];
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

  updateNetworkTestControls() {
    const link = this.selectedNetworkTestLink(), busy = !!this.networkTestJob;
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
    if (this.networkTestJob || !link || this.activePage !== 'network') return;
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

  async loadSecurityPage() {
    await Promise.allSettled([this.clientsPanel.refresh(), this.readAirsim()]);
  }

  async requestPairing() {
    if ($('requestPairing').disabled || this.real) return;
    const result = $('pairResult'), pin = $('pairPin').value.trim().toLowerCase();
    const scopes = ['status.read','sms.read','calls.read'];
    if ($('pairWriteScope').checked) scopes.push('sms.send','calls.control','media.use');
    this.updateLoginButtons(true);
    result.textContent = '正在提交配对申请…';
    try {
      const receipt = await this.api.pair(scopes,pin);
      result.textContent = '已提交，请由所有者核对申请编号与浏览器公钥后批准。申请编号 '+receipt.pairing_id;
    } catch (error) { result.textContent = error.message; }
    finally { this.updateLoginButtons(false); }
  }
  async copyClientKey() { await this.copyText($('clientPublicKey').textContent, '浏览器公钥已复制'); }

  resetAirsim() {
    this.airsimView++;
    this.airsimStatus = null;
    this.clearAirsimTicket();
    $('airsimPairs').replaceChildren();
    $('airsimState').textContent = '未读取';
    $('airsimFeedback').textContent = '';
    this.updateAirsimControls();
  }

  updateAirsimControls() {
    const status = this.airsimStatus, busy = !!this.airsimJob;
    $('airsimRead').disabled = busy;
    $('airsimRate').disabled = busy || !status;
    $('airsimEnable').hidden = status?.enabled !== false;
    $('airsimEnable').disabled = busy;
    for (const id of ['airsimSaveRate','airsimPair','airsimDisable']) {
      $(id).hidden = status?.enabled !== true;
      $(id).disabled = busy;
    }
    $('airsimPair').disabled = busy || !!this.airsimPairing;
    $('airsimClosePairing').disabled = busy;
    $$('[data-airsim-revoke]').forEach(button => { button.disabled = busy || !status; });
  }

  renderAirsim(value, keepRate = false) {
    const status = checkedAirsimStatus(value), rate = $('airsimRate');
    if (!keepRate || !this.airsimStatus || rate.value === String(this.airsimStatus.pcm_rate)) {
      rate.value = String(status.pcm_rate);
    }
    this.airsimStatus = status;
    $('airsimState').textContent = status.enabled ? '已启用' : '未启用';
    if (!status.enabled || !(status.window_seconds > 0)) this.clearAirsimTicket();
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
    if (this.airsimJob || !this.real || this.activePage !== 'security') return;
    const view = this.airsimView, epoch = this.viewEpoch;
    const current = () => this.current(epoch) && this.airsimView === view && this.activePage === 'security';
    this.airsimJob = true;
    this.updateAirsimControls();
    $('airsimFeedback').textContent = reading ? '正在读取配对状态…' : '正在核对操作结果…';
    try {
      await action(current);
    } catch (error) {
      if (!current()) return;
      this.airsimStatus = null;
      $('airsimState').textContent = '状态待确认';
      $('airsimFeedback').textContent = error.coreCode === 'owner_reauthentication_required' ?
        '请重新登录管理员账号，再读取 AirSIM 状态。' :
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
    this.airsimPairing = null;
    $('airsimPairingCode').textContent = '—';
    $('airsimPairingTicket').hidden = true;
  }

  openAirsimPairing() {
    if (this.airsimStatus?.enabled !== true || this.airsimPairing) return;
    return this.runAirsim(false, async current => {
      const ticket = await this.api.auth({op:'airsim_open_pairing'});
      if (!current()) return;
      if (!/^[0-9]{6}$/.test(ticket?.code) || !Number.isSafeInteger(ticket.expires_at) ||
          ticket.expires_at * 1000 <= Date.now() || !Number.isInteger(ticket.pairing_port) ||
          ticket.pairing_port < 1 || ticket.pairing_port > 65535) {
        throw Error('配对码响应无效');
      }
      this.airsimPairing = ticket;
      $('airsimPairingTicket').hidden = false;
      $('airsimPairingCode').textContent = ticket.code;
      $('airsimFeedback').textContent = '配对窗口已打开。';
      let nextRead = Date.now() + 5000;
      const tick = () => {
        const now = Date.now();
        const seconds = Math.ceil((ticket.expires_at * 1000 - now) / 1000);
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
    this.events.unshift({ message, tone, at:new Date() }); this.events = this.events.slice(0, this.logLimit); this.renderEvents();
  }
  saveLogLimit() {
    const limit = $('sessionLogLimit').valueAsNumber;
    if (!Number.isInteger(limit) || limit < 1 || limit > 500) throw Error('请输入 1 至 500 之间的整数');
    if (limit < this.events.length && !confirm('降低上限会移除较早的会话日志，继续保存？')) return;
    localStorage.setItem('rustsimhub-log-limit', String(limit));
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
    const items = batch.map(event => {
      if (typeof event.kind !== 'string' || !event.kind || event.kind.length > 128) throw Error('设备事件类型无效');
      return { seq:event.seq, kind:event.kind };
    });
    this.deviceEvents[stream] = items.reverse().concat(this.deviceEvents[stream]).slice(0,256);
    this.renderDeviceEvents();
  }
  renderDeviceEvents() {
    const names = { sms_received:'收到短信', sms_deleted:'删除短信', sms_restored:'恢复短信', observed:'发现通话', changed:'通话状态变化', unavailable:'通话状态不可用' };
    for (const stream of ['sms','calls']) {
      const list = $(stream+'DeviceEvents');
      list.replaceChildren(...this.deviceEvents[stream].map(entry => {
        const row = document.createElement('li'), sequence = document.createElement('span');
        row.textContent = Object.hasOwn(names,entry.kind) ? names[entry.kind] : entry.kind;
        sequence.textContent = '#'+entry.seq;row.append(sequence);return row;
      }));
      list.hidden = !list.children.length;
      $(stream+'DeviceEventsEmpty').hidden = !list.hidden;
    }
  }
  async readDeviceEvents() {
    if (!this.real || this.eventSync.active) return;
    const epoch = this.viewEpoch;
    $('eventsRefresh').disabled = $('eventsRestart').disabled = true;
    $('eventSyncState').textContent = '正在读取设备事件…';
    try {
      const {sms,calls} = await this.eventSync.run();
      this.requireCurrent(epoch);
      $('eventSyncState').textContent = `本次读取 ${sms.count} 条短信事件、${calls.count} 条通话事件。`+
        (sms.more || calls.more ? '可继续读取下一批。' : '已读到当前末尾。');
    } catch (error) {
      if (this.current(epoch)) $('eventSyncState').textContent = `读取未完成：${error.message}。可继续读取；设备事件库变更后请从头读取。`;
    } finally {
      if (this.current(epoch)) $('eventsRefresh').disabled = $('eventsRestart').disabled = false;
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
  updateTestButtons() {
    for (const button of $$('[data-test]')) {
      const kind=button.dataset.test, phone=['outgoing','incoming'].includes(kind);
      const hold=phone||kind==='sms'?this.communicationHold():'';
      button.disabled=this.testRunning || !!hold || (phone&&!this.mediaAvailable);
      if (phone||kind==='sms') button.title=hold||(phone&&!this.mediaAvailable?'设备暂未提供浏览器通话音频':'');
    }
    $('testStop').disabled = !['outgoing','incoming'].includes(this.testTask);
  }
  async readTestCapabilities() {
    const epoch = this.viewEpoch;
    this.updateTestButtons();
    let available = false;
    try {
      const response = await fetch('/api/media/capabilities',{credentials:'omit',cache:'no-store',redirect:'error'});
      const result = await response.json();
      available = response.ok && result.protocol === 1 && result.enabled === true;
    } catch {}
    if (!this.current(epoch)) return;
    this.mediaAvailable = available;
    $('phone-media').textContent = available ? '拨号或接听前需允许麦克风。' : '设备暂未提供浏览器通话音频。';
    $('testMediaState').textContent = available ? '设备支持浏览器通话音频' : '设备暂未提供浏览器通话音频，拨出和来电测试不可用。';
    this.updateTestButtons();
  }
  async runTest(kind) {
    this.requireLogin();
    if (this.testRunning) return;
    const phone = ['outgoing','incoming'].includes(kind);
    if (phone && !this.mediaAvailable) throw Error('设备暂未提供浏览器通话音频');
    if (kind !== 'check' && (this.phoneBusy() || this.phone.calls.length || this.smsBusy ||
        this.apWifi.working || this.apWifi.managing || this.wifiBusy || this.wifiReceipt())) throw Error('请先结束正在进行的通话或配网操作');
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
    try {
      if (kind === 'check') {
        const health = await this.api.auth({op:'health'});
        const line = await this.api.auth({op:'line_status'});
        const system = await this.api.auth({op:'system_status'});
        this.requireCurrent(epoch);
        $('testReport').textContent = [health.ok === true ? '设备健康检查通过' : '设备健康状态未确认',
          'SIM：'+(LINE[line.status] || '状态未知'),'固件：'+(system.firmware_version || '未知')].join('\n');
      } else if (kind === 'forwarding') {
        await this.quickTest.run();
      } else if (kind === 'sms' || phone) {
        await this.restorePendingOperation();
        this.requireCurrent(epoch);
        if (this.pendingOperation && !['submitted','cancelled','failed'].includes(this.pendingOperation.state))
          throw Error('请先在下方核对原操作，确认后再开始新测试');
        if (phone && this.stopTestRequested) $('testReport').textContent = '已停止通话测试。';
        else if (phone) await this.callTest.start(kind);
        else {
          await this.sendSms('10010','CXYE',true);
          this.requireCurrent(epoch);
          $('testReport').textContent = '测试短信已提交一次。运营商回复可在短信页查看。';
          await this.refreshLists();
        }
      }
      if (this.current(epoch)) $('testState').textContent = '已结束';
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

  async copyDiagnostics() {
    this.requireLogin();
    const report = diagnosticText({
      origin:location.origin, device_pin:this.api.pin, session:'authenticated',
      business:this.systemPrev ? 'available' : 'unknown', operation:this.pendingOperation
    });
    await this.copyText(report, '脱敏诊断已复制');
  }

  async requestUsageCounts(signal) {
    if (!this.usageRequest && this.recentUsage?.expires > Date.now()) return this.recentUsage.response.clone();
    if (!this.usageRequest) {
      this.usageRequest = fetch('/api/usage-count/v1', {
        method:'POST', headers:{ 'Content-Type':'application/json', 'X-RustSimHub-Request':'2' },
        credentials:'omit', cache:'no-store', redirect:'error', body:'{}', signal
      }).then(response => {
        if (response.ok) this.recentUsage={response,expires:Date.now()+5000};
        return response;
      }).finally(() => { this.usageRequest=null; });
    }
    return (await this.usageRequest).clone();
  }

  async copyText(value, message) { try { await navigator.clipboard.writeText(value); this.toast(message); } catch { this.toast('复制失败，请手动选择文本', 'info'); } }
}
