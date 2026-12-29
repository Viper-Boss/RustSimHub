// SPDX-License-Identifier: AGPL-3.0-only
import {firmwareNumber} from './console.js';
const MAX_BYTES = 24 * 1024 * 1024 + 8192 + 76;
const RECHECK_MS = 3000;
const WATCH_MS = 480000;
const HASH = /^[0-9a-f]{64}$/;
const REQUEST = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const messages = {
  400: '更新包读取失败，请重新选择文件。',
  401: '请以所有者身份登录。',
  403: '请以所有者身份登录。',
  408: '传输超时，请重试。',
  410: '下载好的更新包已失效，请重新检查更新。',
  413: '更新包超过大小限制。',
  422: '更新包验证失败，请核对文件和设备型号。',
  429: '设备正在处理另一个请求，请稍后重试。',
  507: '设备的上传暂存空间不足，请刷新状态核对。'
};

function denied(error) {
  return [401,403].includes(error?.httpStatus) || ['denied','reauth_required'].includes(error?.coreCode);
}

function statusProblem(error) {
  if (denied(error)) return '当前会话没有更新权限，请以所有者身份登录后刷新状态。';
  if (error?.coreCode === 'unsupported' || error?.httpStatus === 404)
    return '设备未启用网页安装服务。可选择更新包进行签名检查。';
  if (error?.coreCode === 'update_pending') return '另有更新请求正在处理，请稍后刷新状态。';
  if (error?.coreCode === 'busy') return '设备忙，请稍后刷新状态。';
  return '尚未确认安装能力，请刷新状态。';
}

function validReference(value) {
  return validVersion(value) && typeof value.request_id === 'string' && REQUEST.test(value.request_id);
}

function sameUpdate(left, right) {
  return left?.request_id === right.request_id && left.epoch === right.epoch &&
    left.manifest_sha256 === right.manifest_sha256;
}

function terminal(receipt) {
  return receipt?.phase === 'confirmed' || receipt?.phase === 'restored';
}

function receiptText(receipt) {
  const name = '固件 ' + firmwareNumber(receipt.epoch);
  if (receipt.phase === 'confirmed') return name + ' 已安装并通过健康检查。';
  if (receipt.phase === 'restored') return name + ' 未完成安装，设备已恢复原版本。';
  if (receipt.phase === 'running') return '正在安装' + name + '，网页可能暂时断开。';
  return '已受理' + name + '，正在等待设备安装。';
}

function validFile(file) {
  return file && file.size > 0 && file.size <= MAX_BYTES && /\.rshapp$/i.test(file.name);
}

function validVersion(value) {
  return Number.isSafeInteger(value?.epoch) && value.epoch > 0 && typeof value.manifest_sha256 === 'string' && HASH.test(value.manifest_sha256);
}

function checkedUploadSpace(value) {
  const available = value?.available_bytes, reserve = value?.reserve_bytes;
  return Number.isSafeInteger(available) && available >= 0 &&
    Number.isSafeInteger(reserve) && reserve >= 0 && reserve <= Number.MAX_SAFE_INTEGER - MAX_BYTES
    ? {available,reserve} : null;
}

// A trial report belongs to exactly one upload sample. Never combine readings
// from different moments or volumes, or count the same reserve twice.
function checkedTrialSpace(value, upload) {
  const databases = value?.database_bytes;
  return upload && value?.format === 1 && value.same_volume === true &&
    value.available_bytes === upload.available && value.reserve_bytes === upload.reserve &&
    upload.reserve === 16 * 1024 * 1024 && Number.isSafeInteger(databases) && databases >= 0 &&
    databases <= Number.MAX_SAFE_INTEGER - 2 * MAX_BYTES - upload.reserve
    ? {databases} : null;
}

function checkedCleanup(value, retention) {
  const slot = item => validVersion(item?.version) && Number.isSafeInteger(item.bytes) && item.bytes >= 0;
  if (value?.format !== 1 || !validVersion(value.current) ||
      value.current.epoch !== retention.current.epoch || value.current.manifest_sha256 !== retention.current.manifest_sha256 ||
      ![value.reclaimable,value.unlisted].every(list => Array.isArray(list) && list.length <= 6 && list.every(slot)) ||
      (value.rotates_out !== null && !slot(value.rotates_out)) ||
      !Number.isSafeInteger(value.omitted) || value.omitted < 0 || value.omitted > 65535) return null;
  const bytes = value.reclaimable.reduce((sum, item) => sum + item.bytes, value.rotates_out?.bytes ?? 0);
  if (!Number.isSafeInteger(bytes)) return null;
  const kept = [retention.current, ...retention.backups].map(item => item.manifest_sha256);
  const listed = [...value.reclaimable, ...value.unlisted].map(item => item.version.manifest_sha256);
  if (new Set([...kept, ...listed]).size !== kept.length + listed.length) return null;
  const oldest = value.rotates_out?.version;
  // Two backups are full: the next version replaces the older one. Without its
  // size the forecast would be wrong, so show none.
  return oldest?.manifest_sha256 === retention.backups[1]?.manifest_sha256 &&
    oldest?.epoch === retention.backups[1]?.epoch ? value : null;
}

function names(versions) {
  return '固件 ' + versions.map(version => firmwareNumber(version.epoch)).join('、');
}

function spaceLabel(value) {
  if (value > 0 && value < 1024) return value + ' B';
  return value < 1024 * 1024 ? Math.ceil(value / 1024) + ' KiB' : (value / (1024 * 1024)).toFixed(2) + ' MiB';
}

export class UpdatePackage {
  constructor({
    document, getToken, request, reconnect, getDevicePin = () => null, storage = () => globalThis.sessionStorage,
    confirm = message => globalThis.confirm(message),
    fetch = (url, options) => globalThis.fetch(url, options),
    now = Date.now,
    schedule = (callback, delay) => globalThis.setTimeout(callback, delay),
    cancel = timer => globalThis.clearTimeout(timer)
  }) {
    const find = name => document.getElementById('update-package' + name);
    this.file = find('');
    this.previewButton = find('-preview');
    this.status = find('-state');
    this.result = find('-result');
    this.epoch = find('-epoch');
    this.schema = find('-schema');
    this.space = find('-space');
    this.submitButton = find('-submit');
    this.queryButton = find('-query');
    this.progress = find('-progress');
    this.receiptLine = find('-receipt');
    this.activity = document.querySelector?.('#firmwareModal #firmwareActivity');
    this.currentVersion = find('-current');
    this.retentionPanel = find('-retention');
    this.retentionState = find('-retention-state');
    this.backupList = find('-backups');
    this.cleanupLine = find('-cleanup');
    this.freeLine = find('-free');
    this.fallbackLine = find('-fallback');
    this.scopeLine = find('-scope');
    this.unlistedState = find('-unlisted-state');
    this.unlistedList = find('-unlisted');
    this.document = document;
    this.token = getToken;
    this.devicePin = getDevicePin;
    this.storage = storage;
    this.request = request;
    this.reconnect = reconnect;
    this.confirm = confirm;
    this.fetch = fetch;
    this.now = now;
    this.schedule = schedule;
    this.cancel = cancel;
    this.file.onchange = () => {
      this.candidate = null;
      this.message = '';
      this.render();
      return this.preview();
    };
    this.previewButton.onclick = () => this.preview();
    this.submitButton.onclick = () => this.submit();
    this.queryButton.onclick = () => this.query();
    this.reset();
  }

  reset() {
    this.action?.controller.abort();
    this.cancel(this.pollTimer);
    this.pollTimer = null;
    this.action = this.lookup = this.candidate = this.pending = this.receipt = null;
    this.retention = this.cleanup = this.backupDeletion = this.uploadSpace = this.trialSpace = null;
    this.seenTrialSpace = false;
    this.uploadSpaceRejected = false;
    this.file.value = '';
    this.message = '';
    this.watchUntil = 0;
    this.reconnected = false;
    this.canSubmit = this.unauthorized = false;
    this.installStatus = '等待设备确认安装能力。';
    this.journalKey = this.journalError = '';
    if (this.token()) this.restoreSubmission();
    this.render();
  }

  // Keep only the operation reference across reloads of this tab. No file,
  // token or installation authority is restored from browser storage.
  restoreSubmission() {
    this.journalError = '';
    const pin = this.devicePin();
    if (typeof pin !== 'string' || !HASH.test(pin)) {
      this.journalError = '未核实设备身份，无法核对上次安装请求。';
      return;
    }
    const key = 'rsh-update-v1:' + pin;
    if (this.journalKey && this.journalKey !== key) {
      this.journalError = '设备身份已变化，请重新登录后核对更新状态。';
      return;
    }
    this.journalKey = key;
    let raw;
    try { raw = this.storage().getItem(key); }
    catch { this.journalError = '无法读取当前标签页的安装记录，已暂停提交。'; return; }
    if (raw === null && !this.pending) return;
    try {
      const record = JSON.parse(raw);
      if (!validReference(record) || Object.keys(record).length !== 3 ||
          (this.pending && !sameUpdate(record,this.pending))) throw Error();
      if (!this.pending) {
        this.pending = record;
        this.watchUntil = this.now() + WATCH_MS;
      }
    } catch {
      this.journalError = '当前标签页的安装记录损坏或已变化，请核对设备版本，勿重复提交。';
    }
  }

  saveSubmission(reference) {
    this.restoreSubmission();
    if (this.journalError || this.pending) return false;
    try {
      const storage = this.storage(), raw = JSON.stringify(reference);
      storage.setItem(this.journalKey,raw);
      if (storage.getItem(this.journalKey) !== raw) throw Error();
      this.pending = reference;
      return true;
    } catch {
      this.journalError = '无法保存当前标签页的安装记录，已停止提交。请检查浏览器存储后刷新状态。';
      return false;
    }
  }

  clearSubmission() {
    if (!this.pending) return;
    this.restoreSubmission();
    if (this.journalError) return;
    try {
      const storage = this.storage();
      storage.removeItem(this.journalKey);
      if (storage.getItem(this.journalKey) !== null) throw Error();
      this.pending = null;
    } catch { this.journalError = '安装记录未能清除，请刷新状态核对。'; }
  }

  waiting() {
    return !!this.pending || (!!this.receipt && !terminal(this.receipt));
  }

  syncingRetention() {
    return this.now() < this.watchUntil && this.receipt?.phase === 'confirmed'
      && (!this.retention || this.retention.current.epoch < this.receipt.epoch);
  }

  // What the device will do once this version passes its health check. The
  // updater decides again at that moment; this never changes what it may remove.
  forecast() {
    if (!this.candidate || !this.retention) return null;
    const keeps = [this.retention.current, ...this.retention.backups.slice(0, 1)];
    if (!this.cleanup) return {keeps, removes:null, free:null};
    const removes = [...this.cleanup.reclaimable, ...(this.cleanup.rotates_out ? [this.cleanup.rotates_out] : [])]
      .sort((left, right) => left.version.epoch - right.version.epoch);
    const bytes = removes.reduce((sum, slot) => sum + slot.bytes, 0);
    const available = this.uploadSpace?.available;
    return {keeps, removes:removes.map(slot => slot.version), bytes,
      free:available === undefined ? null : Math.max(0, available - this.candidate.file.size + bytes)};
  }

  renderForecast() {
    const plan = this.forecast();
    this.fallbackLine.textContent = plan ? names(plan.keeps) : '设备尚未报告';
    this.cleanupLine.textContent = !plan?.removes ? '设备尚未报告'
      : plan.removes.length ? names(plan.removes) + '，约 ' + spaceLabel(plan.bytes) : '无需清理';
    this.freeLine.textContent = !plan || plan.free === null ? '设备尚未报告' : '约 ' + spaceLabel(plan.free);
  }

  confirmation(epoch) {
    const plan = this.forecast();
    return '安装固件 ' + firmwareNumber(epoch) + '？安装期间网页会短暂断开。' + (!plan ? ''
      : '\n安装成功后保留' + names(plan.keeps) + '供回退'
        + (!plan.removes ? '。设备未报告清理范围，较旧的固件可能被清理。'
          : plan.removes.length ? '，清理' + names(plan.removes) + '。' : '，不清理其他固件。'));
  }

  capacity(size) {
    const result = {blocked:this.uploadSpaceRejected, message:this.uploadSpaceRejected ? messages[507] : '',
      label:'设备尚未报告'};
    if (this.seenTrialSpace && !this.trialSpace) {
      result.blocked = true;
      result.message = '无法复核试用空间，请刷新状态后再安装。';
      return result;
    }
    if (!this.uploadSpace || !Number.isSafeInteger(size) || size <= 0 || size > MAX_BYTES) return result;
    const {available,reserve} = this.uploadSpace;
    const upload = size + reserve;
    const trial = this.trialSpace ? upload + size + this.trialSpace.databases : null;
    result.label = '可用 ' + spaceLabel(available) + ' / 上传需要 ' + spaceLabel(upload) +
      (trial === null ? ' · 试用空间未报告' : ' · 试用合计需要 ' + spaceLabel(trial) +
        '（含数据库及 WAL ' + spaceLabel(this.trialSpace.databases) + '，预留 ' + spaceLabel(reserve) + '）');
    if (available < upload) {
      result.blocked = true;
      result.message = '签名验证通过。上传暂存空间还差 ' + spaceLabel(upload - available) + '，请刷新状态核对。';
    } else if (trial !== null && available < trial) {
      // Only an explicitly listed, unprotected slot may be reclaimed before
      // trial. Rotation happens later, after the new firmware is confirmed.
      const reclaim = this.cleanup?.reclaimable.reduce((sum, slot) => sum + slot.bytes, 0) ?? 0;
      result.blocked = reclaim < trial - available;
      result.message = '试用空间还差 ' + spaceLabel(trial - available) +
        (result.blocked ? '，请腾出空间后刷新。' : '，提交后由设备尝试自动回收并复检，仍不足时不会开始安装。');
    }
    return result;
  }

  render() {
    const signedIn = !!this.token();
    const waiting = this.waiting();
    const busy = waiting || !!this.action || !!this.lookup || !!this.backupDeletion;
    const chosen = this.file.files?.[0];
    const version = this.candidate?.epoch;
    const floor = Math.max(this.retention?.current.epoch ?? 0, this.receipt?.epoch ?? 0);
    const tooOld = !!version && version <= floor;
    const space = this.capacity(this.candidate?.file.size);
    this.file.disabled = !signedIn || busy || this.unauthorized;
    this.previewButton.hidden = !validFile(chosen) || !!version || busy;
    this.previewButton.disabled = this.file.disabled;
    this.submitButton.disabled = !signedIn || busy || !version || tooOld || !this.canSubmit ||
      space.blocked || !!this.journalError;
    this.submitButton.textContent = version && !tooOld ? '安装固件 ' + firmwareNumber(version) : '安装更新';
    this.queryButton.disabled = !signedIn || !!this.action || !!this.lookup;
    this.progress.hidden = !signedIn || !busy || (waiting && !this.lookup && this.now() >= this.watchUntil);
    this.result.hidden = !version;
    this.epoch.textContent = version ? '固件 ' + firmwareNumber(version) : '';
    this.schema.textContent = version ? this.candidate.schema_min + '–' + this.candidate.schema_max : '';
    this.space.textContent = space.label;
    this.status.textContent = !signedIn ? '以所有者身份登录后即可更新。'
      : this.journalError || this.message || (waiting ? '设备正在处理更新，页面会自动查看结果。'
      : !this.canSubmit ? (version ? '固件 ' + firmwareNumber(version) + ' 已验证。' : '') + (this.installStatus || '当前会话没有更新权限。')
      : tooOld ? '请选择版本高于 ' + firmwareNumber(floor) + ' 的更新包。'
      : space.message ? space.message
      : version ? '固件 ' + firmwareNumber(version) + ' 已验证。安装时设备将核对剩余空间和回退条件。'
      : chosen && !validFile(chosen) ? '请选择有效的 .rshapp 更新包。'
      : '选择更新包后自动检查。');
    this.renderForecast();
    this.receiptLine.hidden = !signedIn || !this.receipt || !!this.journalError;
    this.receiptLine.textContent = signedIn && this.receipt ? receiptText(this.receipt) : '';
    if (this.activity) {
      // Keep errors and feedback visible. Don't repeat a normal preview or
      // the default polling text when the progress strip already shows it.
      this.status.hidden = signedIn && !this.journalError && !this.message &&
        (waiting || !!version && !tooOld && this.canSubmit && !space.message);
      this.status.dataset.tone = this.journalError || version && space.blocked ? 'warn' : '';
      this.renderActivity(signedIn, tooOld);
    }
    this.renderRetention();
  }

  renderActivity(signedIn, tooOld) {
    const pending = this.pending;
    const receipt = pending && !sameUpdate(this.receipt, pending) ? null : this.receipt;
    const preview = !pending && !this.waiting() && this.candidate && !tooOld;
    const target = pending || (preview ? this.candidate : receipt);
    this.activity.hidden = !signedIn || !target || !!this.journalError;
    const task = this.document.getElementById('firmwareTask');
    const stage = this.document.getElementById('firmwareStage');
    const advice = this.document.getElementById('firmwareAdvice');
    if (this.activity.hidden) {
      task.textContent = stage.textContent = advice.textContent = '';
      return;
    }
    // A stale receipt from a different update cannot acknowledge this one.
    if ((pending && !receipt) || preview) this.receiptLine.hidden = true;
    const finished = !preview && terminal(receipt);
    const phase = preview ? 'verified' : !receipt ? 'pending' : receipt.phase || 'received';
    const [done, label, hint] = {
      verified: [1, '签名有效', '请核对版本和可用空间。点击安装后，设备会再次检查更新条件。'],
      pending: [1, '等待回执', '正在核对本次请求。即使网页短暂断开，也请勿重复提交。'],
      received: [2, '等待安装', '请保持供电并结束通话。设备空闲且预检通过后才会开始安装。'],
      running: [2, '安装中', '设备正在处理更新。服务重启时页面可能断开，请保持供电。'],
      restored: [2, '已回退', '请在版本与恢复中确认当前固件。可在系统日志查看更新服务的记录。'],
      confirmed: [4, '已通过', '']
    }[phase];
    this.activity.dataset.phase = phase;
    task.textContent = (finished ? '上次更新 · ' : '目标固件 · ') + firmwareNumber(target.epoch);
    stage.textContent = label;
    advice.textContent = hint;
    advice.hidden = !hint;
    const steps = this.activity.querySelectorAll('li');
    steps.forEach((step, index) => {
      const current = !finished && !preview && done === index;
      step.dataset.status = index < done ? 'done' : current ? 'current' : 'future';
      if (current) step.setAttribute('aria-current', 'step');
      else step.removeAttribute('aria-current');
    });
  }

  setRetention(value) {
    const retention = value?.retention;
    if (retention?.format !== 1 || !validVersion(retention.current) || !Array.isArray(retention.backups)
      || retention.backups.length > 2 || !retention.backups.every((backup, index) => validVersion(backup)
        && backup.epoch < (index ? retention.backups[index - 1].epoch : retention.current.epoch)
        && backup.manifest_sha256 !== retention.current.manifest_sha256
        && (!index || backup.manifest_sha256 !== retention.backups[index - 1].manifest_sha256))) {
      this.retention = this.cleanup = null;
      return;
    }
    this.cleanup = checkedCleanup(value.cleanup, retention);
    if (this.backupDeletion) {
      const {epoch, manifest_sha256, expires, unlisted} = this.backupDeletion;
      const listed = unlisted ? this.cleanup?.unlisted.map(slot => slot.version) : retention.backups;
      // A missing cleanup report does not prove that the slot is gone.
      const present = !listed || listed.some(backup => backup.manifest_sha256 === manifest_sha256);
      if (!present || this.now() >= expires) {
        this.backupDeletion = null;
        this.message = present ? `尚未确认固件 ${firmwareNumber(epoch)} 已删除，请刷新状态。` : `已删除固件 ${firmwareNumber(epoch)}。`;
      }
    }
    this.retention = {...retention, canDelete: value.can_delete_backup === true};
  }

  renderRetention() {
    if (this.token() && this.syncingRetention()) {
      this.currentVersion.hidden = false;
      this.currentVersion.textContent = '正在核对固件版本';
      this.retentionPanel.hidden = true;
      return;
    }
    const show = !!this.retention && !!this.token();
    this.currentVersion.hidden = this.retentionPanel.hidden = !show;
    if (!show) return;
    const {current, backups, canDelete} = this.retention;
    const unlisted = this.cleanup?.unlisted ?? [], reclaimable = this.cleanup?.reclaimable ?? [];
    this.currentVersion.textContent = '当前固件 ' + firmwareNumber(current.epoch);
    const pending = this.backupDeletion;
    this.retentionState.textContent = pending ? '正在核对固件 ' + firmwareNumber(pending.epoch) + ' 的删除结果。'
      : !backups.length ? '暂无备用固件。'
      : !canDelete ? '备用固件 · 当前仅可查看' : '备用固件';
    this.scopeLine.textContent = !this.cleanup ? '设备未报告自动清理范围。'
      : '自动保留当前版本和最近两个已确认的回退版本。'
        + (reclaimable.length ? '可自动清理：' + names(reclaimable.map(slot => slot.version)) + '。' : '没有待自动清理的固件。')
        + (this.cleanup.omitted ? '另有 ' + this.cleanup.omitted + ' 个目录未列出。' : '');
    this.unlistedState.hidden = this.unlistedList.hidden = !unlisted.length;
    this.unlistedState.textContent = '以下旧固件不在自动清理范围内，会一直保留。确认不再需要后可逐个删除。';
    const sizes = new Map(unlisted.map(slot => [slot.version, slot.bytes]));
    const entry = backup => {
      const row = this.document.createElement('li');
      row.textContent = '固件 ' + firmwareNumber(backup.epoch) + (sizes.has(backup) ? '，约 ' + spaceLabel(sizes.get(backup)) : '');
      const remove = this.document.createElement('button');
      remove.type = 'button';
      remove.className = 'pg-btn danger';
      remove.textContent = '删除固件 ' + firmwareNumber(backup.epoch);
      remove.disabled = !canDelete || !!this.journalError || !!this.lookup || !!this.action || this.waiting() || !!pending;
      remove.onclick = () => this.removeBackup(backup);
      row.append(remove);
      return row;
    };
    this.backupList.replaceChildren(...backups.map(entry));
    this.unlistedList.replaceChildren(...[...sizes.keys()].map(entry));
  }

  begin(message) {
    const action = {token: this.token(), controller: new AbortController()};
    this.action = action;
    this.lookup = null;
    this.message = message;
    this.render();
    return action;
  }

  async upload(endpoint, action, file, headers = {}) {
    const timer = globalThis.setTimeout(() => action.controller.abort(), 85000);
    try {
      return await this.fetch('/api/update/v1/' + endpoint, {
        method: 'POST', body: file, credentials: 'omit', cache: 'no-store', redirect: 'error',
        signal: action.controller.signal,
        headers: {'Content-Type': 'application/octet-stream', 'X-RustSimHub-Request': '2',
          Authorization: 'Bearer ' + action.token, ...headers}
      });
    } finally {
      globalThis.clearTimeout(timer);
    }
  }

  revokeCapabilities(error) {
    this.canSubmit = false;
    this.retention = this.cleanup = this.uploadSpace = this.trialSpace = null;
    if (denied(error)) this.unauthorized = true;
    this.installStatus = statusProblem(error);
  }

  async preview() {
    const file = this.file.files?.[0];
    if (!this.token() || this.file.disabled || !validFile(file)) return;
    const action = this.begin('正在检查固件包…');
    try {
      const response = await this.upload('preview', action, file);
      if (this.action !== action) return;
      if ([401,403].includes(response.status)) this.revokeCapabilities({httpStatus:response.status});
      if (!response.ok) throw Error(messages[response.status] || '暂时无法检查更新包，请重试。');
      const value = await response.json();
      if (value?.verified !== true || !validVersion(value) ||
          !Number.isSafeInteger(value.schema_min) || !Number.isSafeInteger(value.schema_max) ||
          value.schema_min < 0 || value.schema_max < value.schema_min) {
        throw Error('设备返回的更新包信息无效。');
      }
      if (this.action === action) {
        this.candidate = {...value, file};
        this.message = '';
      }
    } catch (error) {
      if (this.action === action) this.message = error.name === 'AbortError' ? '检查超时，请重试。'
        : error instanceof TypeError || error instanceof SyntaxError ? '暂时无法检查更新包，请重试。'
        : error.message;
    } finally {
      if (this.action === action) {
        this.action = null;
        this.render();
      }
    }
  }

  /** Install the package this device downloaded and verified by itself. */
  async installDownloaded(candidate, stillAllowed = () => true) {
    const owner = this.token();
    if (!owner || !validVersion(candidate) || this.action || this.waiting()) return;
    await this.query();
    if (owner !== this.token() || !this.canSubmit || this.action || this.lookup || this.waiting() || this.backupDeletion || this.journalError) return;
    const floor = Math.max(this.retention?.current.epoch ?? 0, this.receipt?.epoch ?? 0);
    if (candidate.epoch <= floor) return;
    if (!stillAllowed()) {
      this.message = '页面状态已改变，未提交自动安装。请在前台确认更新。';
      this.render();
      return;
    }
    const space = this.capacity(candidate.size);
    if (space.blocked) {
      this.message = space.message;
      this.render();
      return;
    }
    await this.send(candidate);
  }

  async submit() {
    const owner = this.token(), candidate = this.candidate;
    if (!owner || !this.canSubmit || this.submitButton.disabled || this.action || !candidate) return;
    // Space and the live WALs can change after preview. Keep the old synchronous
    // path for firmware without trial telemetry. The device still checks both.
    if (this.trialSpace) {
      await this.query();
      if (owner !== this.token() || candidate !== this.candidate || this.submitButton.disabled) return;
    }
    await this.send(candidate);
  }

  async send({file, epoch, manifest_sha256: manifest}) {
    // The update button names one verified version, so its click is the confirmation.
    if (file && !this.confirm(this.confirmation(epoch))) return;
    const id = crypto.randomUUID();
    if (!this.saveSubmission({request_id:id, epoch, manifest_sha256:manifest})) {
      this.render();
      return;
    }
    const action = this.begin('正在提交固件 ' + firmwareNumber(epoch) + '…');
    this.reconnected = false;
    try {
      const response = file ? await this.upload('submit', action, file, {
        'X-RustSimHub-Update-Request': id, 'X-RustSimHub-Update-Manifest': manifest
      }) : await this.upload('auto', action, JSON.stringify({action: 'install', request_id: id, manifest_sha256: manifest}),
        {'Content-Type': 'application/json'});
      if (this.action !== action) return;
      if (response.status === 202) {
        const receipt = await response.json();
        if (this.action !== action) return;
        if (receipt.state !== 'received' || ![undefined,'running'].includes(receipt.phase) || receipt.request_id !== id ||
            receipt.manifest_sha256 !== manifest || receipt.epoch !== epoch) throw Error();
        this.receipt = receipt;
        this.watchUntil = this.now() + WATCH_MS;
        this.message = '';
      } else if (response.status === 409) {
        this.clearSubmission();
        this.candidate = null;
        this.message = '设备有其他请求或包已变化，正在刷新状态。';
      } else if (messages[response.status]) {
        this.clearSubmission();
        if ([401,403].includes(response.status)) this.revokeCapabilities({httpStatus:response.status});
        if (response.status === 507) {
          this.uploadSpace = this.trialSpace = null;
          this.uploadSpaceRejected = true;
        }
        this.message = messages[response.status];
      } else {
        throw Error();
      }
    } catch {
      if (this.action === action) {
        this.receipt = null;
        this.watchUntil = this.now() + WATCH_MS;
        this.message = '提交结果待确认，正在自动核对。';
      }
    } finally {
      if (this.action === action) {
        this.action = null;
        this.render();
        if (this.waiting() || this.message.includes('正在刷新')) void this.query();
      }
    }
  }

  async query() {
    if (!this.token() || this.lookup || this.action) return;
    this.restoreSubmission();
    const lookup = {};
    this.lookup = lookup;
    this.cancel(this.pollTimer);
    this.pollTimer = null;
    this.render();
    try {
      let value;
      try {
        value = await this.request({op: 'update_upload_status'});
      } catch (error) {
        if (this.lookup !== lookup || !denied(error) || !this.waiting() || this.reconnected || !this.reconnect) throw error;
        this.reconnected = true;
        await this.reconnect();
        if (this.lookup !== lookup) return;
        value = await this.request({op: 'update_upload_status'});
      }
      if (this.lookup !== lookup) return;
      if (value?.available === false) throw Object.assign(Error(), {coreCode:'unsupported'});
      if (value?.available !== true) throw Error();
      const receipt = value.receipt;
      if (receipt !== null && (receipt?.state !== 'received' || !validReference(receipt) ||
          ![undefined,'running','confirmed','restored'].includes(receipt.phase))) throw Error();
      this.unauthorized = false;
      this.canSubmit = value.can_submit === true;
      this.uploadSpace = checkedUploadSpace(value.upload_space);
      this.trialSpace = checkedTrialSpace(value.trial_space, this.uploadSpace);
      if (this.trialSpace) this.seenTrialSpace = true;
      if (this.uploadSpace) this.uploadSpaceRejected = false;
      this.installStatus = this.canSubmit ? '' : '设备未授权网页安装，仅可检查更新包。';
      // A missing or unrelated receipt cannot resolve the operation being watched.
      // Keep the original reference even after automatic polling stops.
      if (this.waiting() && !sameUpdate(receipt, this.pending || this.receipt)) {
        this.message = '尚未收到本次更新的匹配回执，请刷新状态核对。';
        this.retention = this.cleanup = null;
        return;
      }
      if (terminal(receipt)) this.clearSubmission();
      const firstReceipt = receipt && this.receipt?.request_id !== receipt.request_id;
      this.receipt = receipt;
      this.message = '';
      this.setRetention(value);
      if (firstReceipt && !terminal(receipt)) this.watchUntil = this.now() + WATCH_MS;
      if (receipt?.phase === 'confirmed' && this.retention?.current.epoch >= receipt.epoch) this.watchUntil = 0;

      if (receipt?.phase === 'confirmed' && this.candidate?.manifest_sha256 === receipt.manifest_sha256) {
        this.candidate = null;
        this.file.value = '';
      }
    } catch (error) {
      if (this.lookup === lookup) {
        this.revokeCapabilities(error);
        this.message = this.waiting() ? '安装结果待核对。' + this.installStatus : '';
      }
    } finally {
      if (this.lookup === lookup) {
        this.lookup = null;
        if (this.backupDeletion && this.now() >= this.backupDeletion.expires) {
          this.message = `固件 ${firmwareNumber(this.backupDeletion.epoch)} 的删除结果待核对，请刷新状态。`;
          this.backupDeletion = null;
        }
        if ((this.waiting() && this.now() < this.watchUntil) || this.syncingRetention() || this.backupDeletion) {
          this.pollTimer = this.schedule(() => void this.query(), RECHECK_MS);
        } else if (this.waiting()) {
          this.message = '设备尚未返回最终结果。请在「版本与恢复」里刷新状态，核对当前版本和设备更新服务日志，勿重复提交。';
        }
        this.render();
      }
    }
  }

  async removeBackup(backup) {
    const unlisted = !!this.cleanup?.unlisted.some(slot => slot.version === backup);
    if (!this.token() || this.journalError || this.lookup || this.action || this.waiting() || this.syncingRetention() || this.backupDeletion || !this.retention?.canDelete
      || !(unlisted || this.retention.backups.includes(backup))) return;
    const label = (unlisted ? '旧固件 ' : '备用固件 ') + firmwareNumber(backup.epoch);
    if (!this.confirm('永久删除' + label + '？')) return;
    const action = this.begin('正在请求删除' + label + '…');
    this.backupDeletion = {...backup, unlisted, expires: this.now() + 91000};
    this.render();
    try {
      const value = await this.request({op: 'delete_update_backup', backup});
      if (this.action === action && value?.deletion_queued === true && value.epoch === backup.epoch) {
        this.message = label + ' 的删除请求已受理。';
      }
    } catch (error) {
      if (this.action === action) {
        if (error?.coreCode || denied(error)) {
          this.backupDeletion = null;
          this.revokeCapabilities(error);
          this.message = denied(error) ? '请以所有者身份登录后删除固件。'
            : '设备未受理删除，请刷新版本列表后再试。';
        } else {
          this.message = '正在核对' + label + '的删除结果。';
        }
      }
    } finally {
      if (this.action === action) {
        this.action = null;
        this.render();
        this.pollTimer = this.schedule(() => void this.query(), RECHECK_MS);
      }
    }
  }
}
