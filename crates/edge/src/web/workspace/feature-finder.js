// SPDX-License-Identifier: AGPL-3.0-only
// Deliberately static. Don't index rendered text, session state, favourites or user input.
const groups = {
  network: ['网络', 'wifi'], phone: ['电话', 'phone'], settings: ['系统设置', 'settings'],
  messages: ['短信', 'message'], forwarding: ['短信转发', 'forward'],
  sim: ['SIM 与调制解调器', 'sim'], hardware: ['硬件状态', 'cpu'], tools: ['工具与诊断', 'tool'],
  bluetooth: ['蓝牙与配网', 'bt'], gnss: ['GNSS 定位', 'globe'], overview: ['总览', 'grid'],
  security: ['访问与安全', 'shield'], processes: ['进程管理', 'list'], events: ['事件记录', 'list'],
  account: ['账户与设备身份', 'shield'], history: ['历史记录', 'list']
};

// A destination is a route with an optional landmark. Only theme opens a dialog.
// No deep link can press a provisioning, test, download or other action button.
const catalogue = [
  ['network', 'Wi-Fi 连接与优先级', '.wifi-card', '无线 局域网 wifi 扫描 附近 保存 自动回连 排序 首选'],
  ['settings', '固件更新与恢复', '#checkUpdate', '升级 回退 回滚 历史版本 签名包 OTA firmware', 'download'],
  ['settings', '家庭座机 · SIP', '#sip-title', '分机 座机 固话 响铃 外呼 电话 注册 sip', 'phone'],
  ['settings', 'USB 供网', '#usb-share-heading', '共享 网络 DNS USB IPv6 飞牛 OECT', 'globe'],
  ['settings', '设备标识', '#badgeCard', '改名 设备名 名称 颜色 识别色 别名 标签 备注', 'sim'],
  ['phone', '拨号与通话', '', '电话 键盘 接听 VoLTE DTMF dial'],
  ['tools', '一键诊断', '#diagnoseState', '排查 断网 故障 报告', 'shield'],
  ['hardware', '设备健康', '.device-health-card', 'eMMC 寿命 存储 储存 温度 重启 闪存', 'disk'],
  ['hardware', '性能趋势', '.health-trend-card', 'CPU 内存 磁盘 采样 导出 CSV 历史'],
  ['network', '蜂窝数据与流量限额', '#limitButton', '4G LTE 流量 套餐 上限', 'data'],
  ['network', '网络测试与测速', '.network-test-card', 'DNS HTTPS speed 下载'],
  ['network', '网络接口', '.network-details-card', '网卡 速率 IP 地址'],
  ['sim', 'SIM 卡与安全', '', 'PIN 自动解锁 IMS 注册 调制解调器', 'lock'],
  ['sim', '信号质量与小区', '#simRsrp', 'RSRP RSRQ SINR 频段 PCI LTE 信号', 'signal'],
  ['sim', '数据漫游', '#roaming-heading', 'roaming 国外 出国', 'globe'],
  ['settings', '预付费卡到期提醒', '#prepaidSettingsCard', '激活 倒计时 充值 保号', 'clock'],
  ['settings', '系统资源与设备信息', '#settingsResourceTitle', '型号 温度 CPU 内存 磁盘', 'cpu'],
  ['settings', '维护与诊断', '#diagnosticsButton', '诊断 脱敏 下载', 'tool'],
  ['overview', '配色主题', '@theme', '外观 深色 浅色 颜色 夜间 皮肤 theme', 'sun'],
  ['overview', '设备总览', '', '首页 仪表盘 仪表板'],
  ['phone', '常用联系人', '#quickContacts', '通讯录 收藏'],
  ['phone', '最近通话', '#phoneRecordTools', '电话记录 未接 历史', 'history'],
  ['phone', '通话录音', '#recordingCard', '播放 audio', 'mic'],
  ['messages', '收发短信', '', '收件箱 短信 验证码 回收站 SMS'],
  ['forwarding', '转发通道与规则', '', 'Bark 推送 通知 渠道 补发 发送 记录'],
  ['security', 'AirSIM 手机直连', '#airsimState', '配对 iPhone VoWLAN 通话', 'phone'],
  ['security', '客户端授权', '#clients-refresh', '权限 配对 撤销'],
  ['security', 'NAS 只读接入', '#nas-bridge-panel', 'NasSimHub 绑定 导出', 'nas'],
  ['bluetooth', '蓝牙模式与配网', '', '热点 首次设置 WiFi 蓝牙 Bluetooth'],
  ['bluetooth', 'NasSimHub 绑定', '#bt-nas-toggle', 'NAS 配对 绑定码', 'nas'],
  ['gnss', '卫星定位', '', 'GPS 经纬度 坐标 GNSS'],
  ['tools', '一键测试', '#testState', '测试 媒体 自检'],
  ['tools', '服务状态', '#serviceHealthCard', '服务健康'],
  ['tools', '回执与诊断', '#receiptType', '操作 结果 核对 导出 日志'],
  ['tools', 'NKNGuard 远程接入', '#nknControls', 'NKN 外网 远程控制', 'globe'],
  ['tools', 'NKN 活跃安装估计', '#nknToolsCounts', '在线 统计 签到'],
  ['processes', '系统进程', '', '任务管理 PID CPU 内存占用'],
  ['events', '设备事件与日志', '', '本次会话 日志'],
  ['account', '账户与设备身份', '', '当前会话 用户名 登录 管理员 浏览器 公钥'],
  ['history', '导入的历史记录', '', '迁移 归档']
];

const fold = value => value.normalize('NFKC').toLowerCase().replace(/[\s‐‑–—·._/-]+/gu, '');
const features = catalogue.map(([page, title, selector, keywords, customIcon], index) => {
  const [group, defaultIcon] = groups[page];
  const glyph = customIcon || defaultIcon;
  return { page, title, selector, glyph, group, index, name: fold(title),
    tags: keywords.split(' ').map(fold), category: fold(group) };
});

// Use the same landmarks and focus logic for touch shortcuts and search.
// The first card (system resources) already sits directly below the shortcuts.
export const shortcuts = [
  ['#badgeCard', '设备标识'], ['#prepaidSettingsCard', '到期提醒'], ['#checkUpdate', '固件更新'],
  ['#sip-title', '家庭座机'], ['#usb-share-heading', 'USB 供网'], ['#diagnosticsButton', '维护诊断']
].map(([selector, label]) => ({
  item: features.find(f => f.page === 'settings' && f.selector === selector), label
}));

export function findFeatures(text) {
  const terms = text.slice(0, 64).trim().split(/\s+/u).map(fold).filter(Boolean);
  if (!terms.length) return features;
  const matches = [];
  for (const feature of features) {
    let score = 0;
    for (const term of terms) {
      const {name, tags, category} = feature;
      if (name === term) score += 10;
      else if (name.startsWith(term)) score += 8;
      else if (name.includes(term)) score += 6;
      else if (tags.includes(term)) score += 5;
      else if (tags.some(tag => tag.includes(term))) score += 3;
      else if (category.includes(term)) score++;
      else { score = -1; break; }
    }
    if (score > 0) matches.push({feature, score});
  }
  return matches.sort((a, b) => b.score - a.score).map(match => match.feature);
}

export function bindFeatureFinder({available, openModal, closeModal, closeSidebar, icon}) {
  const byId = id => document.getElementById(id);
  const trigger = byId('findFeature'), modal = byId('finderModal'), input = byId('finderQuery');
  const list = byId('finderResults'), count = byId('finderCount'), empty = byId('finderEmpty');
  let items = [], selected = 0, pending, highlight, timer;
  if (/Mac|iPhone|iPad/.test(navigator.platform)) trigger.querySelector('kbd').textContent = '⌘ K';

  function select(index) {
    list.children[selected]?.setAttribute('aria-selected', 'false');
    if (!items.length) {
      input.removeAttribute('aria-activedescendant');
      return;
    }
    selected = (index + items.length) % items.length;
    const row = list.children[selected];
    row.setAttribute('aria-selected', 'true');
    input.setAttribute('aria-activedescendant', row.id);
    row.scrollIntoView({block:'nearest', behavior:'instant'});
  }

  function render() {
    items = findFeatures(input.value);
    empty.hidden = Boolean(items.length);
    count.textContent = (input.value.trim() ? '匹配结果' : '全部功能') + ' · ' + items.length;
    list.replaceChildren(...items.map(({title, group, glyph, index}, n) => {
      const row = document.createElement('div');
      row.id = 'find-option-' + index;
      row.setAttribute('role', 'option');
      row.innerHTML = '<span class="finder-icon">' + icon(glyph) + '</span><strong></strong><small></small>' + icon('arrow');
      row.querySelector('strong').textContent = title;
      row.querySelector('small').textContent = group;
      row.addEventListener('click', () => visit(n));
      return row;
    }));
    list.scrollTop = 0;
    select(0);
  }

  function clearMark() {
    clearTimeout(timer);
    highlight?.classList.remove('finder-highlight');
    highlight = null;
  }

  function arrive(page) {
    const item = pending;
    pending = null;
    clearMark();
    if (item?.page !== page || !available()) return;
    const section = byId('page-' + page);
    const element = item.selector ? section.querySelector(item.selector) : null;
    const card = element && (element.closest('.card') || element);
    const target = card?.getClientRects().length ? card : section.querySelector('h1');
    if (!target || !section.classList.contains('active')) return;
    if (!target.hasAttribute('tabindex')) target.tabIndex = -1;
    target.focus({preventScroll:true});
    // The mobile header is temporarily static until the keyboard retracts.
    // The hash can change before that resize, even on a scrolled settings page.
    const header = document.querySelector('header.topbar');
    const rect = header.getBoundingClientRect();
    const pinned = ['sticky','fixed'].includes(getComputedStyle(header).position);
    const offset = pinned ? rect.bottom : document.documentElement.classList.contains('keyboard-open') ? rect.height : 0;
    window.scrollBy({top:target.getBoundingClientRect().top - offset - 18, behavior:'instant'});
    highlight = target;
    highlight.classList.add('finder-highlight');
    timer = setTimeout(clearMark, 2100);
  }

  const nav = byId('settingsShortcuts');
  for (const {item, label} of shortcuts) {
    if (!nav || !item) continue;
    const button = document.createElement('button');
    button.type = 'button';
    button.innerHTML = icon(item.glyph) + '<span></span>';
    button.lastElementChild.textContent = label;
    button.title = item.title;
    button.addEventListener('click', () => {
      if (!available() || !byId('page-settings').classList.contains('active')) return;
      pending = item;
      arrive('settings');
    });
    nav.append(button);
  }

  function visit(index) {
    const item = items[index];
    if (!item || modal.inert || !modal.classList.contains('open')) return;
    closeModal('finderModal');
    if (!available()) return;
    closeSidebar(true);
    if (item.selector === '@theme') return openModal('themeModal');
    pending = item;
    if (location.hash === '#' + item.page || (item.page === 'overview' && !location.hash)) arrive(item.page);
    else location.hash = item.page;
  }

  function open() {
    if (!available()) return;
    clearMark();
    pending = null;
    openModal('finderModal');
    render();
  }
  trigger.addEventListener('click', open);
  modal.addEventListener('dismiss', () => {
    input.value = '';
    items = [];
    list.replaceChildren();
    input.removeAttribute('aria-activedescendant');
  });
  window.addEventListener('hashchange', () => closeModal('finderModal'));
  input.addEventListener('input', render);
  input.addEventListener('keydown', event => {
    if (event.isComposing || event.keyCode === 229 || event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      if (!event.repeat) visit(selected);
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      select(selected + (event.key === 'ArrowDown' ? 1 : -1));
    }
  });
  document.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.repeat || event.isComposing || event.altKey || event.shiftKey ||
        !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== 'k' ||
        event.target.closest?.('input, textarea, select, [contenteditable]') || !available()) return;
    event.preventDefault();
    open();
  });
  return {arrive};
}
