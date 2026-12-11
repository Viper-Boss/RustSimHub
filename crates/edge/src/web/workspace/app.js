import { RustSimHubAPI } from './api-client.js';
import { DeviceIntegration } from './integration.js';

(async () => {
  'use strict';
  if (location.hostname === '192.168.100.1' || location.hash === '#ap-wifi-panel') {
    location.replace('/classic#ap-wifi-panel');
    return;
  }
  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
  const narrowLayout = matchMedia('(max-width: 760px)');
  const icon = (name, cls = '') => `<svg class="i ${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;

  const messages = [], calls = [], wifiNetworks = [], rules = [];
  let activeMessageId = null;
  let dialValue = '';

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
    api: new RustSimHubAPI(), toast, openModal, closeModal, onAuthenticated: () => navigate(false), renderMessages, renderCalls, renderWifi, renderRules, renderSessions,
    getMessages: () => messages, getCalls: () => calls, getWifiNetworks: () => wifiNetworks, getRules: () => rules
  });

  function messageRow(message, compact = false) {
    return `<div class="message-row ${!compact && message.id === activeMessageId ? 'selected' : ''}" data-message="${escapeHtml(message.id)}" tabindex="0" role="button">
      <span class="avatar ${message.color}" aria-hidden="true">${escapeHtml(message.from.slice(0, 1))}</span>
      <div class="message-main"><div class="message-title-line"><span class="message-from">${escapeHtml(message.from)}</span>${message.unread ? '<i class="unread-dot"></i>' : ''}</div><div class="message-preview">${escapeHtml(message.preview)}</div></div>
      <time class="message-time">${escapeHtml(message.time)}</time>
    </div>`;
  }

  function renderMessages() {
    const filtered = messages.filter(m => !$('#messageSearch').value || `${m.from} ${m.body}`.toLowerCase().includes($('#messageSearch').value.toLowerCase()));
    $('#recentMessages').innerHTML = messages.slice(0, 4).map(m => messageRow(m, true)).join('');
    $('#messageList').innerHTML = filtered.length ? filtered.map(m => messageRow(m)).join('') : '<div class="empty-state">没有找到匹配的短信</div>';
    const active = messages.find(m => m.id === activeMessageId);
    if (!active) $('#messageDetail').innerHTML = '<div class="empty-state">请选择一条短信</div>';
    if (!messages.length) $('#recentMessages').innerHTML = '<div class="empty-state">暂无短信</div>';
    bindMessageRows();
  }

  function bindMessageRows() {
    $$('[data-message]').forEach(row => {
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

  function renderCalls() {
    $('#callHistory').innerHTML = calls.map(c => `<div class="history-row"><span class="history-icon ${c.missed ? 'missed' : ''}">${icon('phone')}</span><div><strong>${escapeHtml(c.name)}</strong><small>${escapeHtml(c.number)} · ${escapeHtml(c.type)}</small></div><time>${escapeHtml(c.time)}</time></div>`).join('');
  }

  function renderWifi() {
    $('#wifiList').innerHTML = wifiNetworks.map((w, i) => `<div class="wifi-row ${w.connected ? 'connected' : ''}" data-wifi="${i}" tabindex="0" role="button">${icon('wifi')}<div><strong>${escapeHtml(w.name)}</strong><small>${escapeHtml(w.detail)}</small></div>${w.connected ? '<span class="pill success">已连接</span>' : icon('lock')}</div>`).join('');
    $$('[data-wifi]').forEach(row => {
      const choose = () => {
        const network = wifiNetworks[Number(row.dataset.wifi)];
        if (!network) return;
        try { integration.openWifi(network.name); } catch (error) { toast(error.message, 'info'); }
      };
      row.addEventListener('click', choose);
      row.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); choose(); } });
    });
  }

  function renderRules() {
    $('#rulesList').innerHTML = rules.map((r, i) => `<div class="rule-row"><span class="rule-number">${String(i + 1).padStart(2, '0')}</span><div class="rule-main"><strong>${escapeHtml(r.name)}</strong><p>${escapeHtml(r.match)} → ${escapeHtml(r.channel)}</p></div><span class="pill ${r.enabled ? 'success' : 'neutral'}">${r.enabled ? '已启用' : '已停用'}</span><button class="icon-button" data-rule="${i}" aria-label="规则设置">${icon('more')}</button></div>`).join('');
    $$('[data-rule]').forEach(btn => btn.addEventListener('click', () => {
      const r = rules[Number(btn.dataset.rule)];
      if (integration.real) {
        showChannelInfo(r.name, `${r.match} → ${r.channel}`, '现有规则可在设备控制台中管理。');
        return;
      }
      r.enabled = !r.enabled;
      renderRules();
      toast(`${r.name}已${r.enabled ? '启用' : '停用'}（预览）`);
    }));
  }

  function renderSessions() {
    $('#sessionList').textContent = '登录后读取客户端授权';
  }
  const valid = ['overview', 'messages', 'phone', 'network', 'hardware', 'sim', 'bluetooth', 'gnss', 'forwarding', 'security', 'processes', 'events', 'tools', 'settings'];
  function setPage(page, refresh = true) {
    if (!valid.includes(page)) page = 'overview';
    $$('.page').forEach(p => p.classList.toggle('active', p.id === `page-${page}`));
    $$('[data-page]').forEach(a => {
      const active = a.dataset.page === page;
      a.classList.toggle('active', active);
      if (active) a.setAttribute('aria-current', 'page');
      else a.removeAttribute('aria-current');
    });
    const names = { overview: '总览', messages: '短信', phone: '电话', network: '网络', hardware: '硬件状态', sim: 'SIM 与调制解调器', bluetooth: '蓝牙与配网', gnss: 'GNSS 定位', forwarding: '短信转发', security: '访问与安全', processes: '进程管理', events: '事件记录', tools: '工具与诊断', settings: '系统设置' };
    $('#breadcrumbCurrent').textContent = names[page];
    document.title = `${names[page]} · RustSimHub`;
    const sidebarWasOpen = $('#sidebar').classList.contains('open');
    closeSidebar();
    if (sidebarWasOpen) {
      const heading = $(`#page-${page} h1`);
      heading.tabIndex = -1;
      heading.focus({ preventScroll:true });
    }
    window.scrollTo({ top: 0, behavior: 'smooth' });
    if (page === 'messages') renderMessages();
    if (page !== 'messages') $('#messagesWorkspace').classList.remove('show-detail');
    if (refresh) integration.onPage(page);
  }

  function navigate(refresh = true) {
    const route = location.hash.slice(1);
    const loginRoute = route === 'login' || route.startsWith('login?');
    const requested = loginRoute ? new URLSearchParams(route.split('?')[1]).get('next') : route;
    const page = valid.includes(requested) ? requested : 'overview';
    if (!integration.real) {
      const hash = page === 'overview' ? '#login' : '#login?next=' + page;
      if (location.hash !== hash) history.replaceState(null, '', hash);
      document.title = '登录设备 · RustSimHub';
      return;
    }
    if (loginRoute) history.replaceState(null, '', '#' + page);
    setPage(page, refresh);
  }
  window.addEventListener('hashchange', () => navigate());

  const overlays = new Map();
  const topOverlay = () => $('#callOverlay.open') || [...overlays.keys()].at(-1);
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
    if (id === 'callOverlay') overlay.setAttribute('aria-hidden', 'false');
    updateOverlays();
    if (topOverlay() !== overlay) return;
    overlay.tabIndex = -1;
    const [field] = focusableIn(overlay, 'input:not(:disabled), textarea:not(:disabled), select:not(:disabled)');
    const [button] = focusableIn(overlay, 'button:not(:disabled)');
    (id === 'callOverlay' ? overlay : field || button || overlay).focus();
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
    overlay.inert = false;
    if (id === 'callOverlay') overlay.setAttribute('aria-hidden', 'true');
    updateOverlays();
    if (wasTop) {
      const top = topOverlay();
      if (trigger?.isConnected && (!top || top.contains(trigger))) trigger.focus();
      else top?.focus();
    }
  }
  $$('[data-close]').forEach(btn => btn.addEventListener('click', () => closeModal(btn.dataset.close)));
  $$('.modal-backdrop, .drawer-backdrop').forEach(backdrop => backdrop.addEventListener('click', e => { if (e.target === backdrop) closeModal(backdrop.id); }));

  function updateDial() {
    $('#dialNumber').textContent = dialValue || '—';
    $('#dialStatus').textContent = dialValue ? '准备拨号' : '输入电话号码';
  }
  function pressDialKey(key) {
    const button = $(`[data-key="${key}"]`);
    if (button) { button.classList.remove('key-pressed'); void button.offsetWidth; button.classList.add('key-pressed'); setTimeout(() => button.classList.remove('key-pressed'), 130); }
    if (!key || dialValue.length >= 16) return;
    dialValue += key;
    updateDial();
  }
  $('#dialerGrid').addEventListener('click', e => {
    const key = e.target.closest('[data-key]')?.dataset.key;
    if (key) pressDialKey(key);
  });
  $('#dialDelete').addEventListener('click', () => { dialValue = dialValue.slice(0, -1); updateDial(); });
  $('#dialClear').addEventListener('click', () => { dialValue = ''; updateDial(); });
  $('#callButton').addEventListener('click', () => {
    integration.dial(dialValue).catch(error => toast(error.message, 'info'));
  });
  function hangup() {
    integration.hangup();
  }
  $('#hangupButton').addEventListener('click', hangup);
  document.addEventListener('keydown', e => {
    const overlay = topOverlay();
    if (overlay) {
      if (e.key === 'Escape') {
        e.preventDefault();
        if (overlay.id !== 'callOverlay') closeModal(overlay.id);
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
    if (/^[0-9*#]$/.test(e.key)) { e.preventDefault(); pressDialKey(e.key); }
    else if (e.key === 'Backspace') { e.preventDefault(); dialValue = dialValue.slice(0, -1); updateDial(); }
    else if (e.key === 'Delete') { e.preventDefault(); dialValue = ''; updateDial(); }
    else if (e.key === 'Enter' && !e.target.closest('button, a, [role="button"]')) { e.preventDefault(); $('#callButton').click(); }
  });

  $('#composeButton').addEventListener('click', () => openModal('composeModal'));
  $('#quickSmsButton').addEventListener('click', () => openModal('composeModal'));
  $('#smsBody').addEventListener('input', e => { $('#smsCount').textContent = e.target.value.length; });
  $('#sendSms').addEventListener('click', async () => {
    const recipient = $('#smsRecipient').value.trim();
    const body = $('#smsBody').value.trim();
    if (!recipient || !body) { toast('请填写收件人和短信内容', 'info'); return; }
    if (!integration.real) { integration.openLogin(); return; }
    const button = $('#sendSms');
    button.disabled = true;
    try {
      await integration.sendSms(recipient, body);
      closeModal('composeModal');
      $('#smsRecipient').value = '';
      $('#smsBody').value = '';
      $('#smsCount').textContent = '0';
    } catch (error) { toast(error.message, 'info'); }
    finally { button.disabled = false; }
  });
  $('#messageSearch').addEventListener('input', renderMessages);
  $('#messageDetail').addEventListener('click', e => {
    if (e.target.closest('[data-message-back]')) {
      $('#messagesWorkspace').classList.remove('show-detail');
      const selected = $$('#messageList [data-message]').find(row => row.dataset.message === String(activeMessageId));
      (selected || $('#messageSearch')).focus();
      return;
    }
    const action = e.target.closest('[data-detail-action]')?.dataset.detailAction;
    if (!action) return;
    if (action === 'reply') { $('#smsRecipient').value = messages.find(m => m.id === activeMessageId)?.from || ''; openModal('composeModal'); $('#smsBody').focus(); }
    if (action === 'delete') integration.deleteSms(activeMessageId).catch(error => toast(error.message, 'info'));
  });

  $('[data-toggle="forwarding"]').addEventListener('click', () => integration.toggleForwarding().catch(error => toast(error.message, 'info')));
  $('[data-toggle="cellular"]').addEventListener('click', () => location.assign('/classic?view=network'));
  $('[data-toggle="remote"]').addEventListener('click', () => location.assign('/classic?view=network'));
  $('[data-toggle="ownerOnly"]').addEventListener('click', () => location.assign('/classic?view=security'));
  $('#enableForwarding').addEventListener('click', e => {
    if (e.currentTarget.dataset.action === 'read') return $('#forwardingRead').click();
    $('[data-toggle="forwarding"]').click();
  });
  function showChannelInfo(title, summary, note) {
    $('#channelTitle').textContent = title;
    $('#channelSummary').textContent = summary;
    $('#channelNote').textContent = note;
    $('#channelConnect').hidden = integration.real;
    openModal('channelModal');
  }
  function addForwarding(title) {
    if (integration.real) integration.openForwardingEditor();
    else showChannelInfo(title, '连接设备后可选择通知渠道、匹配条件和正文分享范围。', '转发配置保存在设备中。');
  }
  $('#addChannel').addEventListener('click', () => addForwarding('添加通知渠道'));
  $('#addRule').addEventListener('click', () => addForwarding('添加匹配规则'));
  $('#channelConnect').addEventListener('click', () => {
    closeModal('channelModal');
    integration.openLogin();
  });
  $('.channel-grid').addEventListener('click', e => {
    if (e.target.closest('[data-channel-action="add"]')) return addForwarding('添加通知渠道');
    if (e.target.closest('[data-channel-action="read"]')) return $('#forwardingRead').click();
    const button = e.target.closest('[data-channel-kind]');
    if (!button) return;
    const { channelKind, channelId } = button.dataset;
    const name = $('#forwardKind').querySelector(`option[value="${CSS.escape(channelKind)}"]`)?.textContent || channelKind;
    showChannelInfo(name, `目标 ID：${channelId}`, '设备已保存此渠道。凭据由设备保管。');
  });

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
    if (integration.real) location.hash = 'security';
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
  renderMessages(); renderCalls(); renderWifi(); renderRules(); renderSessions(); renderEventsSafe(); navigate();
  await integration.init();

})();
