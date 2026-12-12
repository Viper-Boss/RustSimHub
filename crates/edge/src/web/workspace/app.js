import { RustSimHubAPI } from './api-client.js';
import { DeviceIntegration, smsByteLength, smsDraftIssue, SMS_MAX_BYTES } from './integration.js';

(async () => {
  'use strict';
  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
  const narrowLayout = matchMedia('(max-width: 760px)');
  const icon = (name, cls = '') => `<svg class="i ${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;

  const messages = [], calls = [], wifiNetworks = [];
  let activeMessageId = null;
  let messageFilter = 'all';
  let summaryFilter = 'sms';
  let composerGeneration = 0;

  function escapeHtml(value) {
    return String(value).replace(/[&<>'"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', "'": '&#39;', '"': '&quot;' }[c]));
  }

  function toast(message, type = 'success') {
    const container = $('#toastContainer');
    const item = document.createElement('div');
    item.className = 'toast';
    item.innerHTML = `${icon(type === 'success' ? 'check' : 'shield')}<span>${escapeHtml(message)}</span>`;
    container.appendChild(item);
    setTimeout(() => { item.classList.add('removing'); setTimeout(() => item.remove(), 260); }, 3200);
  }

  const integration = new DeviceIntegration({
    api: new RustSimHubAPI(), toast, openModal, closeModal, onAuthenticated: () => navigate(false), onSmsChange:renderSmsComposer, clearMessage, renderMessages, renderCalls, renderWifi,
    getMessages: () => messages, getCalls: () => calls, getWifiNetworks: () => wifiNetworks
  });

  function messageRow(message, compact = false) {
    return `<div class="message-row ${!compact && message.id === activeMessageId ? 'selected' : ''}" data-message="${escapeHtml(message.id)}" tabindex="0" role="button">
      <span class="avatar ${message.color}" aria-hidden="true">${escapeHtml(message.from.slice(0, 1))}</span>
      <div class="message-main"><div class="message-title-line"><span class="message-from">${escapeHtml(message.from)}</span>${message.read===false?'<i class="unread-dot" role="img" aria-label="未读"></i>':''}</div><div class="message-preview">${escapeHtml(message.preview)}</div></div>
      <time class="message-time">${escapeHtml(message.time)}</time>
    </div>`;
  }

  function clearMessage() {
    activeMessageId = null;
    $('#smsSelectionActions').hidden = true;
    $('#messagesWorkspace').classList.remove('show-detail');
    renderMessages();
  }

  function renderMessages() {
    const query=$('#messageSearch').value.toLowerCase();
    const filtered=messages.filter(m => (messageFilter==='all' || (messageFilter==='otp' ? m.code : m.read===false)) && (!query || `${m.from} ${m.body}`.toLowerCase().includes(query)));
    const selection=integration.records;
    const selectionEnabled=selection?.modes.sms === true;
    $('#messageList').innerHTML = filtered.length ? filtered.map(m=>selectionEnabled
      ? `<label class="record-choice"><input type="checkbox" data-sms-select="${escapeHtml(m.id)}" ${selection.selected.sms.has(m.id)?'checked':''} ${selection.job || selection.needsReview('sms')?'disabled':''}><span><strong>${escapeHtml(m.from)}</strong><small>${escapeHtml(m.preview)}</small></span></label>`
      : (messageFilter==='otp' ? `<div class="otp-message">${messageRow(m)}<button class="button secondary otp-copy" data-otp="${escapeHtml(m.id)}" aria-label="复制验证码">${escapeHtml(m.code)}</button></div>` : messageRow(m))).join('')
      : `<div class="empty-state">${messageFilter==='otp'?'当前已加载短信中没有匹配的验证码': messageFilter==='unread' ?
          (messages.some(message=>message.read!==null)?'已加载短信中没有匹配的未读记录':'暂未读到短信的已读状态'):'没有找到匹配的短信'}</div>`;
    $('#otpClear').hidden = messageFilter!=='otp';
    const active = messages.find(m => m.id === activeMessageId);
    if (!active) {
      $('#messageDetail').innerHTML = '<div class="empty-state">请选择一条短信</div>';
      $('#smsSelectionActions').hidden = true;
    }
    const unread=messages.filter(message=>message.read===false).length;
    const nav=$('[data-page="messages"] .nav-count');
    nav.hidden=!unread;
    nav.textContent=String(unread);
    nav.title='已加载短信中的未读数';
    $('#page-overview .metric-card:first-child .metric-change').textContent=unread?
      '已加载 '+unread+' 条未读':messages.some(message=>message.read!==null)?'已加载短信无未读':'本机收件箱';
    renderSummary();
    bindMessageRows($('#messageList'));
  }

  function bindMessageRows(list) {
    list.querySelectorAll('[data-message]').forEach(row => {
      const open = () => {
        if (row.closest('#recentMessages')) {
          location.hash = 'messages';
          setPage('messages');
        }
        activeMessageId = row.dataset.message;
        $('#messagesWorkspace').classList.add('show-detail');
        renderMessages();
        integration.openMessage(activeMessageId).catch(error => toast(error.message, 'info'));
        $('[data-message-back]')?.focus();
      };
      row.addEventListener('click', open);
      row.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(); } });
    });
  }

  function renderSummary() {
    const node=$('#recentMessages');
    $('#summaryLink').setAttribute('href',summaryFilter==='call'?'#phone':'#messages');
    if (summaryFilter==='call') {
      node.innerHTML=calls.slice(0,4).map(call=>`<button class="history-row history-detail-button" type="button" data-summary-call="${escapeHtml(call.id)}"><span class="history-icon ${call.live?'live':''}">${icon('phone')}</span><span><strong>${escapeHtml(call.number)}</strong><small>${escapeHtml(call.label)}</small></span></button>`).join('') ||
        '<div class="empty-state">暂无通话记录</div>';
      return;
    }
    const rows=summaryFilter==='otp'?messages.filter(message=>message.code):messages;
    node.innerHTML=rows.slice(0,4).map(message=>summaryFilter==='otp'?
      `<div class="otp-message">${messageRow(message,true)}<button class="button secondary otp-copy" type="button" data-otp="${escapeHtml(message.id)}" aria-label="复制验证码">${escapeHtml(message.code)}</button></div>`:
      messageRow(message,true)).join('') || `<div class="empty-state">${summaryFilter==='otp'?'已加载短信中没有验证码':'暂无短信'}</div>`;
    bindMessageRows(node);
  }

  function renderCalls() {
    const selection=integration.records;
    $('#callHistory').innerHTML = calls.length ? calls.map(c => {
      const body=`<span class="history-icon ${c.live?'live':''}">${icon('phone')}</span><span><strong>${escapeHtml(c.number)}</strong><small>${escapeHtml(c.label)}</small></span>`;
      if (selection?.modes.call && c.ended) return `<label class="history-row record-choice"><input type="checkbox" data-call-select="${escapeHtml(c.id)}" ${selection.selected.call.has(c.id)?'checked':''} ${selection.job || selection.needsReview('call')?'disabled':''}>${body}</label>`;
      return `<button class="history-row history-detail-button" type="button" data-call-detail="${escapeHtml(c.id)}">${body}</button>`;
    }).join('') : '<p class="muted-copy">没有通话记录</p>';
    if (summaryFilter==='call') renderSummary();
  }

  function renderWifi() {
    $('#wifiList').innerHTML = wifiNetworks.map((w, i) => `<div class="wifi-row ${w.connected ? 'connected' : ''}" data-wifi="${i}" tabindex="${w.selectable ? 0 : -1}" aria-disabled="${!w.selectable}" role="button">${icon('wifi')}<div><strong>${escapeHtml(w.name)}</strong><small>${escapeHtml(w.detail)}</small></div>${w.connected ? '<span class="pill success">已连接</span>' : icon('lock')}</div>`).join('');
    $$('[data-wifi]').forEach(row => {
      if (row.getAttribute('aria-disabled') === 'true') return;
      const choose = () => {
        const network = wifiNetworks[Number(row.dataset.wifi)];
        if (!network) return;
        try { integration.openWifi(network.name); } catch (error) { toast(error.message, 'info'); }
      };
      row.addEventListener('click', choose);
      row.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); choose(); } });
    });
  }

  const valid = ['overview', 'messages', 'phone', 'network', 'hardware', 'sim', 'bluetooth', 'wifi-setup', 'gnss', 'forwarding', 'security', 'processes', 'events', 'tools', 'history', 'account', 'settings'];
  function setPage(page, refresh = true) {
    if (!valid.includes(page)) page = 'overview';
    $$('.page').forEach(p => p.classList.toggle('active', p.id === `page-${page}`));
    $$('[data-page]').forEach(a => {
      const active = a.dataset.page === (page === 'wifi-setup' ? 'bluetooth' : page === 'history' ? 'tools' : page === 'account' ? 'settings' : page);
      a.classList.toggle('active', active);
      if (active) a.setAttribute('aria-current', 'page');
      else a.removeAttribute('aria-current');
    });
    const names = { overview: '总览', messages: '短信', phone: '电话', network: '网络', hardware: '硬件状态', sim: 'SIM 与调制解调器', bluetooth: '蓝牙与配网', 'wifi-setup':'Wi-Fi 热点配网', gnss: 'GNSS 定位', forwarding: '短信转发', security: '访问与安全', processes: '进程管理', events: '事件记录', tools: '工具与诊断', history:'历史记录', account:'账户与设备身份', settings: '系统设置' };
    $('#breadcrumbCurrent').textContent = names[page];
    document.title = `${names[page]} · RustSimHub`;
    const sidebarWasOpen = $('#sidebar').classList.contains('open');
    closeSidebar();
    if (sidebarWasOpen) {
      const heading = $(`#page-${page} h1`);
      heading.tabIndex = -1;
      heading.focus({ preventScroll:true });
    }
    window.scrollTo({ top: 0, behavior: 'instant' });
    if (page === 'messages') renderMessages();
    if (page !== 'messages') $('#messagesWorkspace').classList.remove('show-detail');
    if (refresh) integration.onPage(page);
  }

  function navigate(refresh = true) {
    const route = location.hash.slice(1);
    const loginRoute = route === 'login' || route.startsWith('login?');
    const requested = loginRoute ? new URLSearchParams(route.split('?')[1]).get('next') : route;
    const apEntry = requested === 'ap-wifi-panel' || (!requested && !loginRoute && location.hostname === '192.168.100.1');
    const page = apEntry ? 'wifi-setup' : valid.includes(requested) ? requested : 'overview';
    if (!integration.real) {
      const hash = page === 'overview' ? '#login' : '#login?next=' + page;
      if (location.hash !== hash) history.replaceState(null, '', hash);
      document.title = '登录设备 · RustSimHub';
      return;
    }
    if (loginRoute || apEntry) history.replaceState(null, '', '#' + page);
    setPage(page, refresh);
  }
  window.addEventListener('hashchange', event => {
    // A second navigation can update location before this event is dispatched.
    if (new URL(event.oldURL).hash === '#wifi-setup' &&
        new URL(event.newURL).hash !== '#wifi-setup' &&
        event.newURL !== location.href) integration.apWifi.suspend();
    navigate();
  });

  const overlays = new Map();
  const topOverlay = () => [...overlays.keys()].at(-1);
  function focusableIn(overlay, selector) {
    return $$(selector, overlay).filter(el => el.getClientRects().length && getComputedStyle(el).visibility === 'visible');
  }
  function updateOverlays() {
    const top = topOverlay();
    $('.app-shell').inert = $('.mobile-nav').inert = Boolean(top);
    document.body.style.overflow = top ? 'hidden' : '';
    for (const overlay of overlays.keys()) overlay.inert = overlay !== top;
  }
  function openModal(id) {
    const overlay = document.getElementById(id);
    if (!overlay || overlays.has(overlay)) return;
    overlays.set(overlay, document.activeElement);
    overlay.classList.add('open');
    updateOverlays();
    if (topOverlay() !== overlay) return;
    overlay.tabIndex = -1;
    const [field] = focusableIn(overlay, 'input:not(:disabled), textarea:not(:disabled), select:not(:disabled)');
    const [button] = focusableIn(overlay, 'button:not(:disabled)');
    (field || button || overlay).focus();
  }
  function closeModal(id) {
    const overlay = document.getElementById(id);
    if (!overlays.has(overlay)) return;
    const wasTop = overlay === topOverlay();
    const trigger = overlays.get(overlay);
    overlays.delete(overlay);
    for (const [openOverlay, previousFocus] of overlays) {
      if (overlay.contains(previousFocus)) overlays.set(openOverlay, trigger);
    }
    overlay.classList.remove('open');
    if (id === 'composeModal') composerGeneration++;
    if (id === 'wifiModal') $('#wifiPassphrase').value = '';
    overlay.inert = false;
    updateOverlays();
    if (wasTop) {
      const top = topOverlay();
      if (trigger?.isConnected && (!top || top.contains(trigger))) trigger.focus();
      else top?.focus();
    }
  }
  $$('[data-close]').forEach(btn => btn.addEventListener('click', () => closeModal(btn.dataset.close)));
  $$('.modal-backdrop, .drawer-backdrop').forEach(backdrop => backdrop.addEventListener('click', e => { if (e.target === backdrop) closeModal(backdrop.id); }));

  const numberInput = $('#phone-number');
  const keypad = $('#c-ph-keys');
  function pressDialKey(key) {
    if (keypad.dataset.mode === 'call') {
      if ($('#phone-tone-send').disabled || !/^[0-9ABCD*#]$/.test(key)) return;
      $('#phone-tone').value = key;
      $('#phone-tone-send').click();
      return;
    }
    if (!/^[0-9+]$/.test(key) || key === '+' && numberInput.value || numberInput.value.length >= numberInput.maxLength) return;
    numberInput.value += key;
  }
  keypad.addEventListener('click', event => {
    const key = event.target.closest('[data-key]')?.dataset.key;
    if (key) pressDialKey(key);
  });
  $('#c-ph-back').addEventListener('click', () => { if (!numberInput.readOnly) numberInput.value = numberInput.value.slice(0,-1); });
  $('#dialClear').addEventListener('click', () => { if (!numberInput.readOnly) numberInput.value = ''; });
  numberInput.addEventListener('keydown', event => {
    if (event.key === 'Enter') { event.preventDefault(); $('#phone-dial').click(); }
  });
  document.addEventListener('keydown', e => {
    const overlay = topOverlay();
    if (overlay) {
      if (e.key === 'Escape') {
        e.preventDefault();
        closeModal(overlay.id);
      }
      if (e.key === 'Tab') {
        const focusable = focusableIn(overlay, 'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), a[href], summary, [tabindex="0"]');
        if (!focusable.length) { e.preventDefault(); return; }
        const first = focusable[0], last = focusable.at(-1);
        const active = document.activeElement;
        if (e.shiftKey && (active === first || active === overlay || !overlay.contains(active))) { e.preventDefault(); last.focus(); }
        else if (!e.shiftKey && (active === last || active === overlay || !overlay.contains(active))) { e.preventDefault(); first.focus(); }
      }
      return;
    }
    if (e.key === 'Escape') closeSidebar(true);
    if (e.target.closest('input, textarea, select, [contenteditable="true"]') || e.ctrlKey || e.metaKey || e.altKey) return;
    if (!$('#page-phone').classList.contains('active')) return;
    if (/^[0-9ABCD*#+]$/i.test(e.key)) { e.preventDefault(); pressDialKey(e.key.toUpperCase()); }
    else if (e.key === 'Backspace') { e.preventDefault(); $('#c-ph-back').click(); }
    else if (e.key === 'Delete') { e.preventDefault(); $('#dialClear').click(); }
    else if (e.key === 'Enter' && !e.target.closest('button, a, [role="button"]')) { e.preventDefault(); $('#phone-dial').click(); }
  });

  function renderSmsComposer() {
    const recipient=$('#smsRecipient'), body=$('#smsBody');
    const size=smsByteLength(body.value);
    $('#smsCount').textContent=String(size);
    const review=integration.reviewableSms(), busy=!!integration.smsBusy;
    const unresolved=!integration.canStartSms();
    const hold=integration.communicationHold();
    recipient.readOnly=body.readOnly=!!review || busy;
    const issue=smsDraftIssue(recipient.value.trim(),body.value);
    $('#prepareSmsReview').disabled=!!hold || !!issue || unresolved || busy;
    $('#prepareSmsReview').hidden=!!review;
    $('#sendSms').disabled=!!hold || busy || (!review && (!!issue || unresolved));
    $('#sendSmsLabel').textContent=review?'确认提交一次':'发送短信';
    $('#composeModeNote').textContent=busy?'正在核对设备操作…':hold?hold+'，可继续编辑草稿。':review?
      '设备已准备这条短信。核对号码与正文后，可确认提交一次。':unresolved?
      '请到工具与诊断查询或关闭当前操作。':size>SMS_MAX_BYTES?
      '短信超过设备支持的 4096 字节。':'短信将由已连接的设备发送。';
  }

  function openSmsComposer() {
    const review=integration.reviewableSms();
    if (review) {
      $('#smsRecipient').value=review.recipient;
      $('#smsBody').value=review.body;
    }
    renderSmsComposer();
    openModal('composeModal');
  }

  $('#composeButton').addEventListener('click',openSmsComposer);
  $('#quickSmsButton').addEventListener('click',openSmsComposer);
  $('#pendingSmsReview').addEventListener('click',openSmsComposer);
  for (const id of ['smsRecipient','smsBody']) $('#'+id).addEventListener('input',renderSmsComposer);
  async function composeSubmit(prepareOnly) {
    if (!integration.real) { integration.openLogin(); return; }
    const generation=composerGeneration;
    const recipient=$('#smsRecipient').value.trim(), body=$('#smsBody').value, review=integration.reviewableSms();
    const check=()=>{
      if (document.hidden || topOverlay()?.id!=='composeModal' || generation!==composerGeneration ||
          $('#smsRecipient').value.trim()!==recipient || $('#smsBody').value!==body)
        throw Error('短信编辑器已变化，请核对原操作');
    };
    try {
      if (prepareOnly) {
        await integration.reviewSms(recipient,body,check);
        if (topOverlay()?.id==='composeModal') $('#sendSms').focus();
        return;
      }
      if (!confirm('确认向 '+recipient+' 提交这条短信？')) return;
      if (review) {
        if (recipient!==review.recipient || body!==review.body) throw Error('请重新打开编辑器核对已准备的短信');
        await integration.sendReviewedSms(check);
      } else await integration.sendSms(recipient,body,false,check);
      if (generation===composerGeneration && topOverlay()?.id==='composeModal') {
        closeModal('composeModal');
        $('#smsRecipient').value='';
        $('#smsBody').value='';
      }
    } catch (error) { toast(error.message,'info'); }
    finally { renderSmsComposer(); }
  }
  $('#prepareSmsReview').addEventListener('click',() => { void composeSubmit(true); });
  $('#sendSms').addEventListener('click',() => { void composeSubmit(false); });
  $('#messageSearch').addEventListener('input', () => { integration.records.selected.sms.clear(); integration.renderRecordActions(); });
  $$('[data-filter]').forEach(button => button.addEventListener('click', () => {
    if (integration.records.job) return;
    messageFilter=button.dataset.filter;
    integration.records.selected.sms.clear();
    $$('[data-filter]').forEach(option => {
      const active=option===button;
      option.classList.toggle('active',active);
      option.setAttribute('aria-pressed',String(active));
    });
    integration.renderRecordActions();
  }));
  $('#messageList').addEventListener('change', event => {
    const input=event.target.closest('[data-sms-select]');
    if (input) {
      integration.records.choose('sms',input.dataset.smsSelect,input.checked);
      $(`[data-sms-select="${CSS.escape(input.dataset.smsSelect)}"]`)?.focus();
    }
  });
  $$('.summary-tabs [data-summary]').forEach(button=>button.addEventListener('click',()=>{
    summaryFilter=button.dataset.summary;
    $$('.summary-tabs [data-summary]').forEach(option=>{
      option.classList.toggle('active',option===button);
      option.setAttribute('aria-pressed',String(option===button));
    });
    renderSummary();
  }));
  $('#summaryLink').addEventListener('click',()=>{
    if (summaryFilter==='otp') $('[data-filter="otp"]').click();
  });
  function copyOtp(event) {
    const button=event.target.closest('[data-otp]');
    const message=button && messages.find(row=>row.id===button.dataset.otp);
    if (message?.code) void integration.copyText(message.code,'验证码已复制');
  }
  $('#messageList').addEventListener('click',copyOtp);
  $('#recentMessages').addEventListener('click', event=>{
    copyOtp(event);
    const button=event.target.closest('[data-summary-call]');
    if (button) {
      location.hash='phone';
      setPage('phone');
      void integration.openCallDetail(button.dataset.summaryCall).catch(error=>toast(error.message,'info'));
    }
  });
  $('#callHistory').addEventListener('change', event => {
    const input=event.target.closest('[data-call-select]');
    if (input) {
      integration.records.choose('call',input.dataset.callSelect,input.checked);
      $(`[data-call-select="${CSS.escape(input.dataset.callSelect)}"]`)?.focus();
    }
  });
  $('#callHistory').addEventListener('click', event => {
    const button=event.target.closest('[data-call-detail]');
    if (button) void integration.openCallDetail(button.dataset.callDetail).catch(error=>toast(error.message,'info'));
  });
  $('#messageDetail').addEventListener('click', e => {
    if (e.target.closest('[data-message-back]')) {
      $('#messagesWorkspace').classList.remove('show-detail');
      const selected = $$('#messageList [data-message]').find(row => row.dataset.message === String(activeMessageId));
      (selected || $('#messageSearch')).focus();
      return;
    }
    const action = e.target.closest('[data-detail-action]')?.dataset.detailAction;
    if (!action) return;
    if (action === 'reply') {
      if (!integration.reviewableSms()) $('#smsRecipient').value=messages.find(m=>m.id===activeMessageId)?.from || '';
      openSmsComposer();
      $('#smsBody').focus();
    }
  });

  $$('[data-open-nkn]').forEach(link => link.addEventListener('click', () => {
    window.addEventListener('hashchange', () => $('#nknControls').focus(), { once:true });
  }));
  $('#reviewClients').addEventListener('click', () => $('#clients-refresh').focus());
  $('#scanWifi').addEventListener('click', () => integration.scanWifi().catch(error => toast(error.message, 'info')));
  $('#limitButton').addEventListener('click', () => { try { integration.openPolicy(); } catch (error) { toast(error.message, 'info'); } });
  $('#allCalls').addEventListener('click', () => integration.loadMoreCalls().catch(error => toast(error.message, 'info')));

  const themeNames = { dark:'酸性青柠', arctic:'极地冰蓝', ember:'余烬琥珀', violet:'紫外幻影', rose:'玫瑰石英', porcelain:'白瓷青绿' };
  const themeColors = { dark:'#090c0d', arctic:'#071015', ember:'#120d09', violet:'#0c0a14', rose:'#120c10', porcelain:'#eef2f1' };
  function applyTheme(name, persist = true) {
    if (name === 'light') name = 'porcelain';
    if (!Object.hasOwn(themeNames, name)) name = 'dark';
    document.documentElement.dataset.theme = name;
    $('meta[name="theme-color"]').setAttribute('content', themeColors[name]);
    $$('[data-theme-choice]').forEach(button => { const selected = button.dataset.themeChoice === name; button.classList.toggle('selected', selected); button.setAttribute('aria-pressed', String(selected)); });
    const light = name === 'porcelain';
    $('#themeButton').innerHTML = icon(light ? 'sun' : 'moon');
    $('#themeButton').setAttribute('aria-label', '选择配色主题');
    $('#themeButton').title = `配色主题 · ${themeNames[name]}`;
    if (persist) { try { localStorage.setItem('rustsimhub-theme', name === 'porcelain' ? 'light' : name); } catch {} }
  }
  let savedTheme = 'porcelain'; try { savedTheme = localStorage.getItem('rustsimhub-theme') || 'porcelain'; } catch {}
  applyTheme(savedTheme, false);
  $('#themeButton').addEventListener('click', () => openModal('themeModal'));
  $$('[data-theme-choice]').forEach(button => button.addEventListener('click', () => { applyTheme(button.dataset.themeChoice); toast(`已切换至「${themeNames[button.dataset.themeChoice]}」`, 'n'); }));
  $('#refreshButton').addEventListener('click', () => integration.refreshAll());

  $('#notificationButton').addEventListener('click', () => { integration.renderNotifications(); openModal('notificationDrawer'); });
  $('#ownerButton').addEventListener('click', () => {
    if (integration.real) location.hash = 'account';
    else integration.openLogin();
  });
  $('#menuButton').addEventListener('click', () => {
    $('#sidebar').classList.add('open');
    $('#sidebarScrim').classList.add('open');
    $('#menuButton').setAttribute('aria-expanded', 'true');
    updateSidebarAccess();
    $('#sidebar [aria-current="page"]').focus();
  });
  function updateSidebarAccess() {
    $('#sidebar').inert = narrowLayout.matches && !$('#sidebar').classList.contains('open');
  }
  function closeSidebar(restoreFocus = false) {
    const wasOpen = $('#sidebar').classList.contains('open');
    $('#sidebar').classList.remove('open');
    $('#sidebarScrim').classList.remove('open');
    $('#menuButton').setAttribute('aria-expanded', 'false');
    if (wasOpen && restoreFocus) $('#menuButton').focus();
    updateSidebarAccess();
  }
  narrowLayout.addEventListener('change', () => closeSidebar());
  $('#sidebarScrim').addEventListener('click', () => closeSidebar(true));
  $('#sidebar').addEventListener('click', e => {
    if (!$('#sidebar').classList.contains('open') || !e.target.closest('a[href^="#"]')) return;
    const link = e.target.closest('a');
    if (link.hash === location.hash) closeSidebar(true);
  });

  $('#diagnosticsButton').addEventListener('click', () => { location.hash = 'tools'; });

  function renderEventsSafe(){ integration.renderEvents(); }
  renderMessages(); renderCalls(); renderWifi(); renderEventsSafe(); navigate();
  await integration.init();

})();
