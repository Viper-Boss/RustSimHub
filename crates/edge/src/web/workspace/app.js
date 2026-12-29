import { RustSimHubAPI } from './api-client.js';
import { bindComposeTools } from './compose-tools.js';
import { bindCallLibrary, callDate } from './call-library.js';
import { bindLinkCheck } from './link-check.js';
import { bindContacts } from './contacts.js';
import { contactNumber } from './contact-data.js';
import { bindInboxSearch } from './inbox-search.js';
import { bindFeatureFinder } from './feature-finder.js';
import { DeviceIntegration, smsByteLength, smsDraftIssue, SMS_MAX_BYTES } from './integration.js';

(async () => {
  'use strict';
  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
  const narrowLayout = matchMedia('(max-width: 760px)');
  // Keep the actions reachable while long forms scroll. Reuse the same
  // controls so rotating a tablet cannot duplicate a toggle or its request.
  const stackedStatus = matchMedia('(max-width: 1720px)');
  const bar = $('header.topbar');
  const insights = $('.topbar-insights');
  function placeStatus() {
    if (!bar || !insights || !bar.parentElement) return;
    const stacked = stackedStatus.matches;
    if (stacked === (bar.nextElementSibling === insights)) return;
    const focused = insights.contains(document.activeElement) ? document.activeElement : null;
    if (stacked) bar.after(insights);
    else bar.insertBefore(insights, $('.topbar-right', bar));
    focused?.focus({preventScroll:true});
  }
  placeStatus();
  stackedStatus.addEventListener?.('change', placeStatus);
  const icon = (name, cls = '') => `<svg class="i ${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;

  const messages = [], calls = [], wifiNetworks = [];
  let activeMessageId = null;
  let messageFilter = 'all';
  let summaryFilter = 'sms';
  let composerGeneration = 0;

  function escapeHtml(value) {
    return String(value).replace(/[&<>'"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', "'": '&#39;', '"': '&quot;' }[c]));
  }

  // The newest result replaces the previous one in the same channel.
  // Unrelated warnings keep their own lifetime and dismissal control.
  const notices = new Map();
  function toast(message, type = 'success', channel = type + ':' + message) {
    toast.dismiss(channel);
    const container = $('#toastContainer');
    const item = document.createElement('button');
    item.type = 'button';
    item.title = '关闭提示';
    item.className = 'toast';
    item.innerHTML = `${icon(type === 'success' ? 'check' : 'shield')}<span></span>`;
    $('span',item).textContent = message;
    let timeout;
    const remove = () => {
      clearTimeout(timeout);
      if (notices.get(channel) === remove) notices.delete(channel);
      item.remove();
    };
    notices.set(channel, remove);
    container.appendChild(item);
    const delay = Math.min(12000, Math.max(3200, 1500 + String(message).length * 120));
    const schedule = () => {
      clearTimeout(timeout);
      timeout = setTimeout(() => {
        item.classList.add('removing');
        timeout = setTimeout(remove, 260);
      }, delay);
    };
    item.addEventListener('focus', () => {
      clearTimeout(timeout);
      item.classList.remove('removing');
    });
    item.addEventListener('blur', schedule);
    item.addEventListener('click', remove);
    schedule();
  }
  toast.dismiss = channel => notices.get(channel)?.();
  toast.clear = () => { for (const remove of notices.values()) remove(); };
  window.addEventListener('pagehide', toast.clear);

  // The on-screen keyboard covers the page without resizing it. Its height is
  // passed on so that dialogs and messages stay above it.
  const viewport = window.visualViewport;
  function keepAboveKeyboard() {
    // Mobile browsers may pan the visual viewport to the focused input.
    // Account for both hidden edges, even when nearly all the gap is above.
    const gap = window.innerHeight - viewport.height;
    const open = viewport.scale < 1.1 && gap > 100;
    const top = open ? Math.min(gap, Math.max(0, viewport.offsetTop)) : 0;
    document.documentElement.style.setProperty('--viewport-top', Math.round(top) + 'px');
    document.documentElement.style.setProperty('--keyboard', (open ? Math.round(gap - top) : 0) + 'px');
    document.documentElement.classList.toggle('keyboard-open', open);
  }
  viewport?.addEventListener('resize', keepAboveKeyboard);
  viewport?.addEventListener('scroll', keepAboveKeyboard);

  const integration = new DeviceIntegration({
    api: new RustSimHubAPI(), toast, openModal, closeModal, onAuthenticated: () => navigate(false), onSmsChange:renderSmsComposer, clearMessage, renderMessages, renderCalls, renderWifi,
    getMessages: () => messages, getCalls: () => calls, getWifiNetworks: () => wifiNetworks
  });

  function messageRow(message, compact = false) {
    const selected = !compact && message.id === activeMessageId;
    const alias = integration.book?.find(message.from)?.name;
    const avatar = alias || compact ? escapeHtml(Array.from(alias || message.from)[0] || '·') : icon('message');
    return `<button class="message-row ${selected ? 'selected' : ''}" data-message="${escapeHtml(message.id)}" type="button" ${selected ? 'aria-current="true"' : ''}>
      <span class="avatar ${message.color}" aria-hidden="true">${avatar}</span>
      <span class="message-main">
        <span class="message-title-line">
          <span class="message-from">${escapeHtml(alias ? alias+' · '+message.from : message.from)}</span>
          ${message.read===false?'<i class="unread-dot" role="img" aria-label="未读"></i>':''}
          <time class="message-time">${escapeHtml(message.time)}</time>
        </span>
        <span class="message-preview">${escapeHtml(message.preview)}</span>
      </span>
    </button>`;
  }

  function clearMessage() {
    activeMessageId = null;
    $('#smsSelectionActions').hidden = true;
    $('#messagesWorkspace').classList.remove('show-detail','otp-detail');
    renderMessages();
  }

  function showListNotice(node,kind) {
    const notice=integration.listNotice[kind];
    if (!notice) return;
    const message=document.createElement('div');
    message.className='record-state list-notice';
    message.setAttribute('role','status');
    message.textContent=notice;
    if (node.querySelector('[data-message],[data-call-detail],[data-summary-call],.record-choice')) node.prepend(message);
    else node.replaceChildren(message);
  }

  function renderMessages() {
    // A refresh can remove the open row while its detail is loading.
    // closeMessage invalidates that request and redraws with no selection.
    if (activeMessageId !== null && !messages.some(m => m.id === activeMessageId) &&
        !integration.smsOtp?.rows.some(m => m.id === activeMessageId)) {
      return integration.closeMessage();
    }
    const query=$('#messageSearch').value.trim().toLowerCase();
    const matchesSearch=m=>!query || `${m.from} ${m.body} ${integration.book?.find(m.from)?.name || ''}`.toLowerCase().includes(query);
    const otpRows=(integration.smsOtp?.rows ?? messages.filter(m=>m.code)).filter(matchesSearch);
    const filtered=messageFilter==='otp' ? otpRows : messages.filter(m=>
      (messageFilter!=='unread'||m.read===false) && matchesSearch(m));
    const selection=integration.records;
    const selectionEnabled=selection?.modes.sms === true;
    const workspace=$('#messagesWorkspace');
    workspace.classList.toggle('show-otp',messageFilter==='otp');
    workspace.classList.toggle('sms-selecting',selectionEnabled);
    workspace.classList.toggle('otp-api',integration.smsManager?.otpFolderApi===true);
    $('#messageList').innerHTML = filtered.length ? filtered.map(m=>selectionEnabled
      ? `<label class="record-choice"><input type="checkbox" data-sms-select="${escapeHtml(m.id)}" ${selection.selected.sms.has(m.id)?'checked':''} ${selection.job || selection.needsReview('sms')?'disabled':''}><span><strong>${displayNumber(m.from)}</strong><small>${escapeHtml(m.preview)}</small></span></label>`
      : messageRow(m)).join('')
      : `<div class="empty-state">${messageFilter==='otp'?'当前已加载短信中没有匹配的验证码': messageFilter==='unread' ?
          (messages.some(message=>message.read!==null)?'已加载短信中没有匹配的未读记录':'暂未读到短信的已读状态'):'没有找到匹配的短信'}</div>`;
    renderOtpColumn(otpRows,selectionEnabled);
    if (activeMessageId === null) {
      $('#messageDetail').innerHTML = '<div class="empty-state">请选择一条短信</div>';
      $('#smsSelectionActions').hidden = true;
    }
    const unread=messages.filter(message=>message.read===false).length;
    const nav=$('[data-page="messages"] .nav-count');
    nav.hidden=!unread;
    nav.textContent=String(unread);
    nav.title='已加载短信中的未读数';
    $('#page-overview .metric-card:first-child .metric-change').textContent=integration.listNotice.sms ?
      (messages.length ? '上次读取' : integration.listNotice.sms.startsWith('无权') ? '无读取权限' : '等待读取') : unread?
      '已加载 '+unread+' 条未读':messages.some(message=>message.read!==null)?'已加载短信无未读':'本机收件箱';
    renderSummary();
    showListNotice($('#messageList'),'sms');
    bindMessageRows($('#messageList'));
  }

  function renderOtpColumn(rows,selecting) {
    const node=$('#smsOtpList');
    node.innerHTML=rows.length ? rows.map(m=>`<div class="sms-otp-row">
      <button class="sms-otp-source" type="button" data-message="${escapeHtml(m.id)}" ${selecting?'disabled':''}>
        <strong>${displayNumber(m.from)}</strong><small>${escapeHtml(m.time)} · 查看原短信</small>
      </button>
      <button class="button secondary otp-copy" type="button" data-otp="${escapeHtml(m.id)}" aria-label="复制验证码 ${escapeHtml(m.code)}">${escapeHtml(m.code)}</button>
    </div>`).join('') : '<p class="sms-otp-empty">没有匹配的验证码</p>';
    $('#smsOtpStatus').textContent=integration.smsOtpIssue ||
      (integration.smsOtp ? '来自设备收件箱' : '来自已加载短信');
    showListNotice(node,'sms');
    bindMessageRows(node);
  }

  function bindMessageRows(list) {
    list.querySelectorAll('[data-message]').forEach(row => {
      const open = () => {
        if (row.closest('#recentMessages')) {
          location.hash = 'messages';
          setPage('messages');
        }
        activeMessageId = row.dataset.message;
        $('#messagesWorkspace').classList.toggle('otp-detail',list.id==='smsOtpList');
        $('#messagesWorkspace').classList.add('show-detail');
        renderMessages();
        integration.openMessage(activeMessageId).catch(error => toast(error.message, 'info'));
        $('[data-message-back]')?.focus();
      };
      row.addEventListener('click', open);

    });
  }

  function displayNumber(raw) {
    const name = integration.book?.find(raw)?.name;
    return escapeHtml(name ? name+' · '+raw : raw);
  }

  function renderSummary() {
    const node=$('#recentMessages');
    $('#summaryLink').setAttribute('href',summaryFilter==='call'?'#phone':'#messages');
    if (summaryFilter==='call') {
      node.innerHTML=calls.slice(0,4).map(call=>`<button class="history-row history-detail-button" type="button" data-summary-call="${escapeHtml(call.id)}"><span class="history-icon ${call.live?'live':''}">${icon('phone')}</span><span><strong>${displayNumber(call.number)}</strong><small>${escapeHtml(call.label)}</small></span></button>`).join('') ||
        '<div class="empty-state">暂无通话记录</div>';
      showListNotice(node,'call');
      return;
    }
    const rows=summaryFilter==='otp'?messages.filter(message=>message.code):messages;
    node.innerHTML=rows.slice(0,4).map(message=>summaryFilter==='otp'?
      `<div class="otp-message">${messageRow(message,true)}<button class="button secondary otp-copy" type="button" data-otp="${escapeHtml(message.id)}" aria-label="复制验证码">${escapeHtml(message.code)}</button></div>`:
      messageRow(message,true)).join('') || `<div class="empty-state">${summaryFilter==='otp'?'已加载短信中没有验证码':'暂无短信'}</div>`;
    showListNotice(node,'sms');
    bindMessageRows(node);
  }

  function renderCalls() {
    const selection=integration.records;
    const visible=integration.library?.filter(calls) ?? calls;
    $('#callHistory').innerHTML = calls.length ? visible.map(c => {
      const date=callDate(c);
      const body=`<span class="history-icon ${c.live?'live':c.missed?'missed':''}">${icon('phone')}</span><span><strong>${displayNumber(c.number)}</strong><small>${escapeHtml(c.label)}${date ? ' · '+escapeHtml(date) : ''}</small></span>`;
      if (selection?.modes.call && c.ended) return `<label class="history-row record-choice"><input type="checkbox" data-call-select="${escapeHtml(c.id)}" ${selection.selected.call.has(c.id)?'checked':''} ${selection.job || selection.needsReview('call')?'disabled':''}>${body}</label>`;
      return `<button class="history-row history-detail-button" type="button" data-call-detail="${escapeHtml(c.id)}">${body}</button>`;
    }).join('') : '<p class="muted-copy">没有通话记录</p>';
    showListNotice($('#callHistory'),'call');
    if (summaryFilter==='call') renderSummary();
  }

  const password = $('#loginPassword');
  const reveal = $('#revealLoginPassword');
  function showPassword(visible) {
    password.type = visible ? 'text' : 'password';
    reveal.textContent = visible ? '隐藏' : '显示';
    reveal.setAttribute('aria-label', reveal.textContent + '密码');
  }
  reveal.addEventListener('click', () => showPassword(password.type === 'password'));
  const caps = $('#loginCaps');
  const updateCaps = event => { caps.hidden = !event.getModifierState('CapsLock'); };
  password.addEventListener('keydown', updateCaps);
  password.addEventListener('keyup', updateCaps);
  password.addEventListener('blur', () => { caps.hidden = true; });
  function maskLogin() {
    showPassword(false);
    caps.hidden = true;
  }
  $('#deviceLoginForm').addEventListener('submit', maskLogin, true);
  document.addEventListener('visibilitychange', () => { if (document.hidden) maskLogin(); });
  window.addEventListener('pagehide', maskLogin);

  function renderWifi(empty = '点击「扫描网络」查找附近的 Wi-Fi。') {
    $('#wifiEmpty').hidden = wifiNetworks.length !== 0;
    $('#wifiEmptyText').textContent = empty;
    $('#wifiList').innerHTML = wifiNetworks.map((w, i) => `<div class="wifi-row ${w.connected ? 'connected' : ''}" data-wifi="${i}" tabindex="${w.selectable ? 0 : -1}" aria-disabled="${!w.selectable}" role="button">${icon('wifi')}<div><strong>${escapeHtml(w.name)}</strong><small>${escapeHtml(w.detail)}</small></div>${w.connected ? '<span class="pill success">已连接</span>' : w.open ? '' : icon('lock')}</div>`).join('');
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
    if (page === 'phone' && !$('#phoneActivity').hidden) integration.revealCallControls();
    finder.arrive(page);
  }

  // An anchor pointing to the current route produces no hashchange.
  $('#phoneActivity').addEventListener('click', event => {
    if (location.hash !== '#phone' || !integration.real || event.defaultPrevented ||
        event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
    event.preventDefault();
    $('#page-phone .live-phone-card').focus({preventScroll:true});
    integration.revealCallControls();
  });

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
  function keepTabWithin(event, container) {
    if (event.key !== 'Tab') return;
    const elements = focusableIn(container, 'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), a[href], summary, [tabindex="0"]');
    const first = elements[0], last = elements.at(-1), active = document.activeElement;
    if (!first || active === container || !container.contains(active) || active === (event.shiftKey ? first : last)) {
      event.preventDefault();
      (event.shiftKey ? last : first)?.focus();
    }
  }
  function updateOverlays() {
    const top = topOverlay();
    updateSidebarAccess();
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
    if (['mobileDataModal','finderModal','archiveSearch','contactsModal'].includes(id)) overlay.dispatchEvent(new Event('dismiss'));
    if (id === 'composeModal') { composerGeneration++; integration.composeTools?.reset(); }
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
      keepTabWithin(e, overlay);
      return;
    }
    const sidebar = $('#sidebar.open');
    if (sidebar) {
      if (e.key === 'Escape') {
        e.preventDefault();
        closeSidebar(true);
      }
      keepTabWithin(e, sidebar);
      return;
    }
    if (e.defaultPrevented || e.isComposing || (e.key === 'Enter' && e.repeat) ||
        e.target.closest('input, textarea, select, [contenteditable="true"]') || e.ctrlKey || e.metaKey || e.altKey) return;
    if (!$('#page-phone').classList.contains('active')) return;
    if (/^[0-9ABCD*#+]$/i.test(e.key)) { e.preventDefault(); pressDialKey(e.key.toUpperCase()); }
    else if (e.key === 'Backspace') { e.preventDefault(); $('#c-ph-back').click(); }
    else if (e.key === 'Delete') { e.preventDefault(); $('#dialClear').click(); }
    else if (e.key === 'Enter' && !e.target.closest('button, a, summary, [role="button"]')) { e.preventDefault(); $('#phone-dial').click(); }
  });

  function renderSmsComposer() {
    const recipient=$('#smsRecipient'), body=$('#smsBody');
    const size=smsByteLength(body.value);
    $('#smsCount').textContent=String(size);
    const review=integration.reviewableSms(), busy=!!integration.smsBusy;
    const unresolved=!integration.canStartSms();
    const hold=integration.smsHold();
    recipient.readOnly=body.readOnly=!!review || busy;
    integration.book?.composeHints(!review && !busy && !unresolved);
    integration.composeTools?.render();
    const issue=smsDraftIssue(recipient.value.trim(),body.value);
    $('#prepareSmsReview').disabled=!!hold || !!issue || unresolved || busy;
    $('#prepareSmsReview').hidden=!!review;
    $('#sendSms').disabled=!!hold || busy || (!review && (!!issue || unresolved));
    $('#sendSmsLabel').textContent=review?'确认提交一次':'发送短信';
    $('#composeModeNote').textContent=busy?'正在核对设备操作…':hold?
      hold+(review?'，已准备的短信已保留，可在工具与诊断中查询或放弃。':'，可继续编辑草稿。'):review?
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
    void integration.readSmsCapability();
    renderSmsComposer();
    openModal('composeModal');
  }

  function composeTo(raw) {
    if (!integration.real || document.hidden) return false;
    const input=$('#smsRecipient'), content=$('#smsBody'), number=contactNumber(raw);
    if (!number) { toast('这个发件人没有可回复的电话号码','info'); return false; }
    if (integration.smsBusy || integration.reviewableSms() || !integration.canStartSms()) {
      toast('请先核对已有操作，原短信和收件人已保留','info');
      return false;
    }
    const changing = contactNumber(input.value) !== number;
    if (changing && content.value && !confirm('编辑器里还有未发出的正文。保留这段正文，并将收件人改为 '+number+'？')) return false;
    input.value=number;
    if ($('#composeModal').classList.contains('open')) renderSmsComposer();
    else openSmsComposer();
    queueMicrotask(()=>{ if (topOverlay()?.id==='composeModal') content.focus(); });
    return true;
  }
  function dialTo(raw) {
    const number=contactNumber(raw);
    if (!number || !integration.real || document.hidden) return false;
    if (numberInput.readOnly || numberInput.disabled || keypad.dataset.mode==='call' || integration.phoneBusy()) {
      toast('当前有通话操作，拨号盘保持不变','info');
      return false;
    }
    if (numberInput.value && numberInput.value!==number && !confirm('将拨号盘中的号码换为 '+number+'？')) return false;
    integration.smsSearch.reset();
    if (integration.activePage!=='phone') { location.hash='phone'; setPage('phone'); }
    numberInput.value=number;
    numberInput.dispatchEvent(new Event('input'));
    queueMicrotask(()=>numberInput.focus());
    return true;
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
    const message=button && (integration.smsOtp?.rows.find(row=>row.id===button.dataset.otp) ||
      messages.find(row=>row.id===button.dataset.otp));
    if (message?.code) void integration.copyText(message.code,'验证码已复制');
  }
  $('#smsOtpList').addEventListener('click',copyOtp);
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
      const previousId = activeMessageId;
      const list = $('#messagesWorkspace').classList.contains('otp-detail') ? '#smsOtpList' : '#messageList';
      integration.closeMessage();
      const selected = $$(list+' [data-message]').find(row => row.dataset.message === String(previousId));
      (selected || $('#messageSearch')).focus();
      return;
    }
    const action = e.target.closest('[data-detail-action]')?.dataset.detailAction;
    if (!action) return;
    if (action === 'reply') {
      const original=messages.find(m=>m.id===activeMessageId) || integration.smsOtp?.rows.find(m=>m.id===activeMessageId);
      composeTo(original?.from);
    }
  });

  $$('[data-open-nkn]').forEach(link => link.addEventListener('click', () => {
    window.addEventListener('hashchange', () => $('#nknControls').focus(), { once:true });
  }));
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
    $('#themeCurrent').textContent = '当前使用 · ' + themeNames[name];
    if (persist) {
      try {
        localStorage.setItem('rustsimhub-theme', light ? 'light' : name);
        $('#themeStorage').textContent = '已保存到当前浏览器';
      } catch {
        $('#themeStorage').textContent = '浏览器无法保存，仅本次生效';
      }
    }
  }
  let savedTheme = 'porcelain'; try { savedTheme = localStorage.getItem('rustsimhub-theme') || 'porcelain'; } catch {}
  applyTheme(savedTheme, false);
  $('#themeButton').addEventListener('click', () => openModal('themeModal'));
  $$('[data-theme-choice]').forEach(button => button.addEventListener('click', () => applyTheme(button.dataset.themeChoice)));
  $('#refreshButton').addEventListener('click', () => integration.refreshAll());

  $('#notificationButton').addEventListener('click', () => {
    integration.renderNotifications();
    openModal('notificationDrawer');
    if (integration.real) void integration.health.refresh(true);
  });
  $('#deviceNotices').addEventListener('click', event => { if (event.target.closest('a[href^="#"]')) closeModal('notificationDrawer'); });
  $('#ownerButton').addEventListener('click', () => {
    if (integration.real) location.hash = 'account';
    else integration.openLogin();
  });
  $('#menuButton').addEventListener('click', () => {
    $('#sidebar').classList.add('open');
    $('#sidebarScrim').classList.add('open');
    $('#menuButton').setAttribute('aria-expanded', 'true');
    updateSidebarAccess();
    ($('#sidebar [aria-current="page"]') || $('#sidebarClose')).focus();
  });
  function updateSidebarAccess() {
    const sidebar = $('#sidebar'), open = narrowLayout.matches && sidebar.classList.contains('open');
    const overlay = Boolean(topOverlay());
    sidebar.inert = narrowLayout.matches && !open;
    $('.main').inert = open;
    $('.app-shell').inert = overlay;
    $('.mobile-nav').inert = open || overlay;
    document.body.style.overflow = open || overlay ? 'hidden' : '';
  }
  function closeSidebar(restoreFocus = false) {
    const wasOpen = $('#sidebar').classList.contains('open');
    $('#sidebar').classList.remove('open');
    $('#sidebarScrim').classList.remove('open');
    $('#menuButton').setAttribute('aria-expanded', 'false');
    updateSidebarAccess();
    if (wasOpen && restoreFocus) $('#menuButton').focus();
  }
  narrowLayout.addEventListener('change', () => closeSidebar());
  $('#sidebarClose').addEventListener('click', () => closeSidebar(true));
  $('#sidebarScrim').addEventListener('click', () => closeSidebar(true));
  $('#sidebar').addEventListener('click', e => {
    if (!$('#sidebar').classList.contains('open') || !e.target.closest('a[href^="#"]')) return;
    const link = e.target.closest('a');
    if (link.hash === location.hash) closeSidebar(true);
  });

  integration.book = bindContacts(integration, {
    compose:composeTo, dial:dialTo, search:tel=>integration.smsSearch.open(tel,true),
    changed:()=>{
      renderMessages(); renderCalls(); renderSmsComposer();
      integration.smsSearch?.aliases();
    }
  });
  integration.smsSearch = bindInboxSearch(integration,{compose:composeTo});
  integration.composeTools = bindComposeTools(integration,SMS_MAX_BYTES);
  integration.library = bindCallLibrary(integration);
  integration.linkCheck = bindLinkCheck(integration);
  const finder = bindFeatureFinder({
    available: () => integration.real && !topOverlay() && !document.querySelector('dialog[open]'),
    openModal, closeModal, closeSidebar, icon
  });
  function renderEventsSafe(){ integration.renderEvents(); }
  renderMessages(); renderCalls(); renderWifi(); renderEventsSafe(); navigate();
  await integration.init();

})();
