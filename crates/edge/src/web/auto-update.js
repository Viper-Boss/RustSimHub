// SPDX-License-Identifier: AGPL-3.0-only
import {firmwareNumber} from './console.js';
const ENDPOINT = '/api/update/v1/auto';
const BUSY_MS = 4000;
const IDLE_MS = 60000;
const LENGTH = 2 * Math.PI * 9;
const HASH = /^[0-9a-f]{64}$/;
const WORKING = ['checking', 'downloading', 'verifying'];
const PHASES = [...WORKING, 'idle', 'available', 'ready', 'error'];
const errors = {
  unavailable: '无法核验当前安装版本，请检查发布公钥和已安装清单。',
  download: '下载失败，稍后会自动重试。',
  signature: '签名验证未通过，已丢弃下载的文件。',
  space: '设备剩余空间不足，未下载更新。'
};

const size = bytes => (bytes / 1048576).toFixed(1) + ' MB';
const count = value => Number.isSafeInteger(value) && value >= 0;

function valid(value) {
  return PHASES.includes(value?.phase) && count(value.done) && count(value.total) &&
    (value.epoch === null || count(value.epoch)) &&
    (value.settings === null || ['auto','beta','p2p'].every(key => typeof value.settings?.[key] === 'boolean')) &&
    (value.phase !== 'ready' || (value.epoch > 0 && typeof value.manifest_sha256 === 'string' &&
      HASH.test(value.manifest_sha256) && count(value.schema_min) && count(value.schema_max) &&
      value.schema_max >= value.schema_min && value.total > 0 && value.done <= value.total));
}

function describe(status) {
  if (status.error === 'unavailable') return errors.unavailable;
  if (!status.settings) return '正在读取更新设置…';
  if (status.phase === 'ready') return '已下载并通过签名验证，点击更新即可安装。';
  if (status.phase === 'downloading') return `正在下载 ${size(status.done)} / ${size(status.total)}，来自${status.via === 'bt' ? ' BT 网络' : ' GitHub'}`;
  if (status.phase === 'verifying') return '正在验证签名…';
  if (status.phase === 'checking') return '正在检查新版本…';
  if (status.phase === 'error') return errors[status.error] || errors.download;
  if (status.phase === 'available') return '发现新版本，尚未下载。';
  if (!status.wifi) return '连接 Wi-Fi 后检查更新，不会使用蜂窝流量。';
  if (status.failed) return '暂时连不上更新来源，稍后会自动重试。';
  if (status.preview_only) return `没有新的正式版。测试版 ${firmwareNumber(status.preview_only)} 可在设置中选择接收。`;
  return status.checked ? '当前发布渠道已是最新版本。' : '开机后会自动检查更新。';
}

/** An owner can arm one installation for this visible session only. */
export class AutoUpdate {
  constructor({
    document, getToken, installer, open = () => {},
    fetch = (url, options) => globalThis.fetch(url, options),
    schedule = (callback, delay) => globalThis.setTimeout(callback, delay),
    cancel = timer => globalThis.clearTimeout(timer)
  }) {
    const find = name => document.getElementById('auto-update' + name);
    this.panel = find('');
    this.options = find('-options');
    this.title = find('-title');
    this.state = find('-state');
    this.meter = document.querySelector?.('#firmwareModal #firmwareDownload');
    this.installButton = find('-install');
    // A cached pre-upgrade page only supports manual installation.
    this.once = find('-once') || {};
    this.once.onchange = () => {
      this.arm = this.once.checked && !this.once.disabled && this.token() ? {
        owner: this.token(), current: this.status.current, epoch: this.status.epoch,
        beta: this.status.settings.beta
      } : null;
      this.render();
      if (this.arm) void this.poll();
    };
    this.checkButton = find('-check');
    this.share = find('-share');
    // The classic console has a second header for phones.
    this.badges = ['-badge', '-phone-badge'].filter(find).map(name => ({button: find(name), label: find(name + '-label')}));
    this.rings = ['', '-badge', '-phone-badge'].filter(find).map(name => [find(name + '-ring'), find(name + '-arc')]);
    this.switches = {auto: find('-auto'), p2p: find('-p2p'), beta: find('-beta')};
    Object.assign(this, {document, token: getToken, installer, open, fetch, schedule, cancel});
    this.generation = 0;
    this.installButton.onclick = () => this.install();
    this.checkButton.onclick = () => this.act({action: 'check', download: this.status?.phase === 'available' || this.status?.phase === 'error'});
    for (const {button} of this.badges) button.onclick = () => {
      this.open();
      return this.status?.phase === 'ready' ? this.install() : undefined;
    };
    for (const input of Object.values(this.switches)) input.onchange = () => this.save();
    this.reset();
  }

  /** Forget everything of the previous session and start again when signed in. */
  reset() {
    this.arm = null;
    this.generation++;
    this.cancel(this.timer);
    this.status = null;
    this.message = '';
    this.working = false;
    this.render();
    if (this.token()) void this.poll();
  }

  alreadyAttempted() {
    return this.status.epoch <= Math.max(this.status.current ?? 0, this.installer.receipt?.epoch ?? 0);
  }

  render() {
    const status = this.status;
    const visible = !!status && !!this.token();
    if (!visible || this.arm && (this.arm.owner !== this.token() ||
        this.arm.current !== status.current || this.arm.beta !== status.settings?.beta ||
        !status.settings?.auto || status.phase === 'error' ||
        this.arm.epoch && status.epoch && this.arm.epoch !== status.epoch)) this.arm = null;
    this.once.checked = !!this.arm;
    this.once.disabled = !visible || this.working || this.installer.waiting() ||
      !status.settings?.auto || !count(status.current) || !status.current;
    this.panel.hidden = this.options.hidden = !visible;
    if (this.meter) {
      this.meter.hidden = !visible || this.installer.waiting() || status.phase !== 'downloading';
      if (!this.meter.hidden && status.total > 0) {
        this.meter.max = status.total;
        this.meter.value = Math.min(status.done, status.total);
      } else {
        this.meter.removeAttribute('value');
      }
    }
    const installing = visible && this.installer.waiting();
    const downloading = visible && ['downloading', 'verifying'].includes(status.phase);
    const blocked = visible && status.phase === 'ready' && this.alreadyAttempted();
    const ready = visible && status.phase === 'ready' && !installing && !blocked;
    const active = installing || downloading;
    for (const {button} of this.badges) button.hidden = !(active || ready);
    if (!visible) return;
    // Always leave a visible arc, so the turning ring shows work before the first byte.
    const part = ready ? 1 : active && status.total ? Math.max(0.08, Math.min(1, status.done / status.total)) : active ? 0.25 : 0;
    for (const [ring, arc] of this.rings) {
      ring.classList.toggle('active', active);
      ring.classList.toggle('ready', ready);
      arc.setAttribute('stroke-dasharray', `${(installing ? 0.3 : part) * LENGTH} ${LENGTH}`);
    }
    const percent = status.total ? Math.min(100, Math.floor(status.done / status.total * 100)) : null;
    const label = installing ? '正在核对安装进度' : status.phase === 'verifying' ? '正在验证签名'
      : downloading ? '正在下载更新' + (percent === null ? '' : ' ' + percent + '%') : `更新到固件 ${firmwareNumber(status.epoch)}`;
    for (const badge of this.badges) {
      badge.label.textContent = ready ? '更新' : '';
      badge.button.setAttribute('aria-label', label);
      badge.button.setAttribute('title', label);
    }
    this.title.textContent = ['idle','checking'].includes(status.phase) || !status.epoch ? '在线更新' : '固件 ' + firmwareNumber(status.epoch);
    this.state.textContent = installing ? (this.installer.receipt?.phase === 'running' || !this.installer.pending && !this.installer.receipt
      ? '正在安装，网页可能暂时断开。' : '已提交更新，请在下方查看设备回执。') :
      blocked ? (this.installer.receipt?.phase === 'restored' ? '已回退到原版本，请等待更高版本。' : '此版本已处理，请检查更新。') :
      this.message || describe(status);
    this.installButton.hidden = !ready;
    this.installButton.disabled = this.working;
    this.checkButton.hidden = ready || active || status.error === 'unavailable';
    this.checkButton.disabled = this.working || WORKING.includes(status.phase) || !status.settings;
    this.checkButton.textContent = status.phase === 'available' ? '下载' : status.phase === 'error' ? '重新下载' : '检查更新';
    for (const [key, input] of Object.entries(this.switches)) {
      input.checked = status.settings?.[key] === true;
      input.disabled = this.working || installing || !status.settings;
    }
    this.share.textContent = status.settings?.p2p ? `BT 连接 ${status.peers || 0}，已分享 ${size(status.uploaded || 0)}` : '';
  }

  async call(input) {
    const generation = this.generation;
    const sequence = this.sequence = (this.sequence ?? 0) + 1;
    const controller = new AbortController();
    const timer = globalThis.setTimeout(() => controller.abort(), 20000);
    try {
      const response = await this.fetch(ENDPOINT, {
        method: 'POST', body: JSON.stringify(input), credentials: 'omit', cache: 'no-store', redirect: 'error',
        signal: controller.signal,
        headers: {'Content-Type': 'application/json', 'X-RustSimHub-Request': '2', Authorization: 'Bearer ' + this.token()}
      });
      if (!response.ok) throw Object.assign(Error(), {httpStatus: response.status});
      const status = await response.json();
      if (!valid(status)) throw Error();
      if (generation === this.generation && sequence === this.sequence) this.status = status;
    } finally {
      globalThis.clearTimeout(timer);
    }
  }

  async poll() {
    const generation = this.generation;
    this.cancel(this.timer);
    if (!this.token() || this.working) return;
    const seq = (this.sequence ?? 0) + 1;
    try {
      if (!this.document.hidden) {
        await this.call({action: 'status'});
        if (generation !== this.generation || seq !== this.sequence) return;
        this.render();
        if (this.arm && this.status.epoch && !this.arm.epoch) this.arm.epoch = this.status.epoch;
        if (this.arm && !this.document.hidden && !this.working && !this.installer.waiting() &&
            this.status.phase === 'ready' && this.status.wifi === true && !this.alreadyAttempted()) {
          return this.install(true);
        }
      }
    } catch (error) {
      if (generation !== this.generation || seq !== this.sequence) return;
      // Only the owner can update. Anything else may be a restart: keep trying.
      if ([401, 403, 404].includes(error?.httpStatus)) {
        this.status = null;
        this.render();
        return;
      }
    }
    if (generation !== this.generation) return;
    this.render();
    const busy = WORKING.includes(this.status?.phase) || this.installer.waiting();
    this.timer = this.schedule(() => void this.poll(), busy ? BUSY_MS : IDLE_MS);
  }

  async act(input) {
    if (this.working || !this.token() || this.installer.waiting()) return;
    const generation = this.generation;
    this.working = true;
    this.message = '';
    this.render();
    try {
      await this.call(input);
    } catch {
      if (generation === this.generation) this.message = input.action === 'settings' ? '设置未保存，请重试。' : '设备没有响应，请稍后重试。';
    }
    if (generation !== this.generation) return;
    this.working = false;
    this.render();
    this.cancel(this.timer);
    this.timer = this.schedule(() => void this.poll(), 1500);
  }

  save() {
    this.arm = null;
    const settings = Object.fromEntries(Object.entries(this.switches).map(([key, input]) => [key, input.checked === true]));
    return this.act({action: 'settings', settings});
  }

  async install(automatic = false) {
    if (this.working || !this.token() || this.installer.waiting() ||
        this.status?.phase !== 'ready' || this.alreadyAttempted()) return;
    const generation = this.generation;
    const {epoch, manifest_sha256, schema_min, schema_max} = this.status;
    const owner = this.token();
    // The read-only capacity query may outlive this foreground session.
    // Check the original intent again just before creating the request.
    const stillAllowed = () => generation === this.generation && this.token() === owner &&
      this.status?.phase === 'ready' && this.status.manifest_sha256 === manifest_sha256 &&
      this.status.epoch === epoch && (!automatic || (!this.document.hidden && this.status.wifi === true));
    this.arm = null;
    this.working = true;
    this.message = '';
    this.render();
    try {
      await this.installer.installDownloaded({epoch, manifest_sha256, schema_min, schema_max, size:this.status.total}, stillAllowed);
      if (generation === this.generation && !this.installer.waiting()) {
        this.message = this.installer.message || this.installer.installStatus || '未提交安装，请核对设备状态。';
      }
    } finally {
      if (generation === this.generation) {
        this.working = false;
        this.render();
        void this.poll();
      }
    }
  }
}
