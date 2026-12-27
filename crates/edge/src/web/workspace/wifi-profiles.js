// SPDX-License-Identifier: AGPL-3.0-only
// Stored station preferences are separate from live scans and Wi-Fi trials.
const tiers = [
  ['preferred', '优先', 100],
  ['normal', '常用', 50],
  ['backup', '备用', 10]
];
const outcome = new Set(['read', 'saved', 'observed', 'unchanged', 'stale', 'unconfirmed']);
const digest = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value);
const matches = (p, tier) => p?.priority === tier[2] && p.retries === 2 && p.auto_connect === true;
const tierFor = profile => tiers.find(([, , level]) => profile.priority === level);

export function checkedProfiles(report, write = false) {
  const entries = report?.profiles;
  if (report?.schema !== 1 || !Array.isArray(entries) || entries.length > 64 ||
      !outcome.has(report.outcome) || (report.outcome === 'read') === write) throw Error();
  const ids = new Set();
  let active = 0;
  for (const p of entries) {
    if (!digest(p?.profile_id) || ids.has(p.profile_id) ||
        !(p.revision === null || (digest(p.revision) && p.auto_connect === true)) ||
        typeof p.ssid !== 'string' || !p.ssid || new TextEncoder().encode(p.ssid).length > 32 ||
        /[\x00-\x1f\x7f-\x9f]/.test(p.ssid) ||
        !['active','hidden','auto_connect'].every(k => typeof p[k] === 'boolean') ||
        !Number.isInteger(p.priority) || Math.abs(p.priority) > 999 ||
        !Number.isInteger(p.retries) || p.retries < -1 || p.retries > 2147483647) throw Error();
    ids.add(p.profile_id);
    if (p.active && ++active > 1) throw Error();
  }
  return entries;
}

export class WifiProfiles {
  constructor({document, request, current, blocked}) {
    Object.assign(this, {document, request, current, blocked});
    const find = name => document.getElementById('wifiBook' + name);
    this.panel = find('');
    this.list = find('List');
    this.status = find('State');
    this.refresh = find('Refresh');
    this.count = find('Count');
    this.refresh.onclick = () => this.read();
    this.reset();
  }

  reset() {
    this.panel.hidden = true;
    this.job = this.edit = null;
    this.list.replaceChildren();
    this.count.textContent = '';
    this.tell('');
    this.loading(false);
  }

  enter(available) {
    if (!available || !this.current()) {
      this.reset();
      return;
    }
    if (this.panel.hidden) {
      this.panel.hidden = false;
      void this.read();
    }
  }

  tell(text, tone = '') {
    this.status.textContent = text;
    this.status.dataset.tone = tone;
  }

  loading(on) {
    this.panel.setAttribute('aria-busy', String(on));
    this.refresh.disabled = on;
    for (const input of this.list.querySelectorAll('select,button')) input.disabled = on;
  }

  async read() {
    if (!this.current() || this.panel.hidden || this.job) return;
    const ticket = this.job = {};
    this.loading(true);
    this.tell('正在读取已保存的网络…');
    try {
      const report = await this.request({op:'wifi_profiles'});
      if (this.job !== ticket || !this.current()) return;
      const entries = checkedProfiles(report);
      this.draw(entries);
      this.tell(entries.length ? '' : '尚未保存 Wi-Fi。选择下方网络试连，保存后就能在这里调整顺序。');
    } catch (error) {
      if (this.job !== ticket || !this.current()) return;
      this.list.replaceChildren();
      this.count.textContent = '';
      this.edit = null;
      this.tell(error?.coreCode === 'busy' ? '设备正忙，稍后刷新已保存网络。'
        : ['denied','reauth_required'].includes(error?.coreCode) ? '当前会话无权管理已保存的网络，请验证所有者身份。'
        : '暂时读不到已保存的网络，请刷新列表。', 'warn');
    } finally {
      if (this.job === ticket) {
        this.job = null;
        this.loading(false);
      }
    }
  }

  async save(profile, tier) {
    if (!this.current() || this.panel.hidden || this.job || this.edit?.profile !== profile || !profile.revision ||
        !tiers.includes(tier) || matches(profile, tier)) return;
    if (this.blocked()) {
      this.tell('请先结束通话、网络测试或试连，再调整回连顺序。', 'warn');
      return;
    }
    const ticket = this.job = {};
    this.loading(true);
    this.tell('正在保存回连顺序…');
    const here = () => this.job === ticket && this.current();
    let report;
    try {
      try {
        report = await this.request({op:'set_wifi_preference', profile_id:profile.profile_id,
          revision:profile.revision, preference:tier[0]});
        if (!here()) return;
        checkedProfiles(report, true);
      } catch (error) {
        if (!here()) return;
        if (error?.coreCode === 'busy') {
          // Even a timeout can look busy. Never re-send the edit automatically.
          this.tell('设备正忙，正在核对原请求…');
        }
        report = await this.request({op:'wifi_profiles'});
        if (!here()) return;
        checkedProfiles(report);
      }
      const actual = report.profiles.find(p => p.profile_id === profile.profile_id);
      this.draw(report.profiles);
      if (report.outcome === 'stale') {
        this.tell('设置已在别处更改，列表已更新。请核对后再选择。', 'warn');
      } else if (actual?.revision && matches(actual, tier) &&
                 (actual.revision !== profile.revision || report.outcome === 'unchanged')) {
        const explanation = report.outcome === 'saved' ? '已保存' : '已核对';
        this.tell(explanation + ' · ' + actual.ssid + ' 设为' + tier[1] + '，下次回连时生效。', 'ok');
      } else {
        this.tell('尚未确认修改，已读取设备当前设置。请核对后再操作。', 'warn');
      }
      const next = this.list.querySelectorAll('li');
      const index = report.profiles.indexOf(actual);
      (next[index]?.querySelector('select') || this.refresh).focus({preventScroll:true});
    } catch {
      if (!here()) return;
      this.edit = null;
      this.count.textContent = '';
      this.list.replaceChildren();
      this.tell('保存结果待核对。请刷新已保存网络，不会重复提交。', 'warn');
    } finally {
      if (this.job === ticket) {
        this.job = null;
        this.loading(false);
      }
    }
  }

  node(tag, text, css) {
    const n = this.document.createElement(tag);
    if (css) n.className = css;
    if (text !== undefined) n.textContent = text;
    return n;
  }

  draw(entries) {
    this.edit = null;
    this.count.textContent = entries.length + ' 个';
    this.list.replaceChildren(...entries.map((profile, i) => {
      const row = this.node('li');
      row.dataset.active = String(profile.active);
      const identity = this.node('div', undefined, 'wifi-book-identity');
      const name = this.node('bdi', profile.ssid);
      const info = [];
      if (profile.active) info.push('已连接');
      if (profile.hidden) info.push('隐藏网络');
      if (!profile.auto_connect) info.push('未开启自动连接');
      else if (profile.retries === 0) info.push('持续重试');
      else if (profile.retries === -1) info.push('系统默认重试');
      else info.push('最多尝试 ' + profile.retries + ' 次');
      if (entries.some((p, j) => p.ssid === profile.ssid && j !== i)) {
        info.push('同名网络 ' + entries.slice(0, i + 1).filter(p => p.ssid === profile.ssid).length);
      }
      identity.append(name, this.node('small', info.join(' · ')));
      row.append(this.node('span', String(i + 1).padStart(2,'0'), 'wifi-book-order'), identity);
      const level = tierFor(profile);
      const label = level?.[1] || '自定义 ' + profile.priority;
      if (!profile.revision) {
        row.append(this.node('span', profile.auto_connect ? label + ' · 只读' : '只读', 'wifi-book-fixed'));
        return row;
      }
      const select = this.node('select');
      select.setAttribute('aria-label', profile.ssid + ' 的回连优先级');
      const initial = level && matches(profile, level) ? level[0] : '';
      if (!initial) {
        const current = this.node('option', label + '（原设置）');
        current.value = '';
        select.append(current);
      }
      for (const [key, title] of tiers) {
        const option = this.node('option', title);
        option.value = key;
        select.append(option);
      }
      select.value = initial;
      const controls = this.node('div', undefined, 'wifi-book-actions');
      const cancel = this.node('button','取消','button secondary');
      const commit = this.node('button','保存','button primary');
      cancel.type = commit.type = 'button';
      controls.append(this.node('small', '保存后最多尝试 2 次，再试其他可用网络。'), cancel, commit);
      controls.hidden = true;
      row.append(select, controls);
      const revert = () => { select.value = initial; controls.hidden = true; this.edit = null; };
      select.onchange = () => {
        if (this.edit && this.edit.profile !== profile) this.edit.revert();
        this.tell('');
        if (select.value === initial) return revert();
        this.edit = {profile, revert};
        controls.hidden = false;
      };
      commit.onclick = () => this.save(profile, tiers.find(t => t[0] === select.value));
      cancel.onclick = () => { revert(); this.tell(''); select.focus(); };
      return row;
    }));
  }
}
