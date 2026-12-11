// SPDX-License-Identifier: AGPL-3.0-only
// Protocol-2 signing uses the existing IndexedDB identity and tab-scoped session.
import { prove, hex, unhex } from '/proof.js';
import { deriveSeed, importKeyPair, publicKey as seedPublicKey, tryIdentity } from '/password.js';

import { forgetTabSession, readTabSession, saveTabSession, SessionKeeper } from '/session.js';

const DB_NAME = 'rustsimhub-client-v1';
const STORE = 'state';
const idbRequest = request => new Promise((resolve, reject) => {
  request.onsuccess = () => resolve(request.result);
  request.onerror = () => reject(new Error('浏览器存储不可用'));
});

export class RustSimHubAPI {
  constructor() {
    this.token = null;
    this.key = null;
    this.publicKey = null;
    this.pin = '';
    this.db = null;
    this.available = false;
    this.identity = null;
    this.renewTimer = null;
    this.session = new SessionKeeper({
      token: () => this.token,
      renew: async (token, current) => {
        const challenge = await this.request({ op:'session_challenge', token });
        current();
        const signature = await prove(challenge, unhex(this.pin), this.publicKey, this.key.privateKey, 'session_renew', undefined, this.transcriptKind(challenge), token);
        current();
        return this.request({ op:'renew_session', token, challenge_id:challenge.id, signature });
      },
      apply: (old, token, remaining) => {
        this.token = token;
        this.saveTab(remaining);
        this.onSessionChange?.(true, old, token);
      }
    });
    this.onSessionChange = null;
  }

  async init() {
    this.db = await new Promise((resolve, reject) => {
      const opening = indexedDB.open(DB_NAME, 1);
      opening.onupgradeneeded = () => opening.result.createObjectStore(STORE);
      opening.onsuccess = () => resolve(opening.result);
      opening.onerror = () => reject(new Error('浏览器存储不可用'));
    });
    this.key = await this.stored('key');
    if (!this.key) {
      this.key = await crypto.subtle.generateKey({ name: 'Ed25519' }, false, ['sign', 'verify']);
      await this.save('key', this.key);
    }
    this.publicKey = new Uint8Array(await crypto.subtle.exportKey('raw', this.key.publicKey));
    this.pin = await this.stored('pin') || '';
    await this.discover();
    return true;
  }

  async discover() {
    const identity = await this.request({ op:'identity' }, false);
    if (!Array.isArray(identity.public_key) || identity.public_key.length !== 32 ||
        !identity.public_key.every(byte => Number.isInteger(byte) && byte >= 0 && byte <= 255)) {
      throw new Error('设备身份无效');
    }
    const pin = hex(new Uint8Array(identity.public_key));
    if (this.pin && this.pin !== pin) {
      forgetTabSession();
      throw new Error('设备身份与浏览器已保存的公钥不一致');
    }
    // The challenge proof must verify against this key before it is persisted.
    this.pin = pin;
    this.identity = identity;
  }

  saveTab(remaining = this.session.remaining()) {
    saveTabSession({ token:this.token, pin:this.pin, clientKey:hex(this.publicKey), remaining });
  }

  async restoreSession() {
    const entry = readTabSession(this.pin, hex(this.publicKey));
    if (!entry) return false;
    const health = await this.request({ op:'health', token:entry.token }, false);
    const remaining = entry.expiresAt - Date.now();
    if (health?.ok !== true || remaining <= 0) return false;
    this.session.resume(entry.token, remaining);
    this.token = entry.token;
    this.startRenewal();
    return true;
  }

  atomicStored(name, change) {
    return new Promise((resolve, reject) => {
      const tx = this.db.transaction(STORE, 'readwrite');
      const table = tx.objectStore(STORE);
      const read = table.get(name);
      let failure;
      read.onsuccess = () => {
        try { table.put(change(read.result), name); }
        catch (error) { failure = error; tx.abort(); }
      };
      tx.oncomplete = resolve;
      tx.onabort = tx.onerror = () => reject(failure || Error('浏览器存储不可用'));
    });
  }

  stored(name) { return idbRequest(this.db.transaction(STORE, 'readonly').objectStore(STORE).get(name)); }
  // Operation receipts contain no session token, passphrase or message body.
  // They are written before submission so a lost response can be queried later.
  async saveOperation(name, value) {
    if (!this.db) throw new Error('浏览器存储尚未就绪');
    await this.save(`operation:${name}`, value);
  }
  async loadOperation(name) { return this.db ? this.stored(`operation:${name}`) : null; }
  async clearOperation(name) {
    if (!this.db) return;
    const tx = this.db.transaction(STORE, 'readwrite');
    tx.objectStore(STORE).delete(`operation:${name}`);
    await new Promise((resolve, reject) => { tx.oncomplete = resolve; tx.onerror = tx.onabort = () => reject(new Error('浏览器存储不可用')); });
  }
  async save(name, value) {
    const tx = this.db.transaction(STORE, 'readwrite');
    tx.objectStore(STORE).put(value, name);
    await new Promise((resolve, reject) => { tx.oncomplete = resolve; tx.onerror = tx.onabort = () => reject(new Error('浏览器存储不可用')); });
  }

  async request(command, authenticated = true, timeout = 18000) {
    const requestToken = this.token;
    const id = crypto.randomUUID();
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeout);
    try {
      const response = await fetch('/api/v2', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-RustSimHub-Request': '2' },
        body: JSON.stringify({ protocol: 2, id, command: authenticated ? { ...command, token: requestToken } : command }),
        credentials: 'omit', cache: 'no-store', redirect: 'error', signal: controller.signal
      });
      if (!response.ok) {
        const error = new Error(response.status === 401 || response.status === 403 ? '登录已失效或权限不足，请重新登录' : `设备请求失败（HTTP ${response.status}）`);
        error.status = error.httpStatus = response.status;
        if (authenticated && requestToken === this.token && response.status === 401 && !this.awaitingUpdate?.()) this.logout();
        throw error;
      }
      const value = await response.json();
      if (value.protocol !== 2 || value.id !== id) throw new Error('设备响应不匹配');
      if (value.result?.error) {
        const problem = value.result.error;
        const code = typeof problem === 'string' ? problem : problem.code;
        const error = new Error(problem.message || ({denied:'设备拒绝此操作或当前模块不可用', busy:'设备忙，请稍后读取', invalid:'设备未接受此请求'})[code] || '设备请求未获确认');
        error.coreCode = code;
        throw error;
      }
      return value.result;
    } catch (error) {
      if (error.name === 'AbortError') throw new Error('设备响应超时；请查询原操作，不要重复提交');
      if (error instanceof TypeError) throw new Error('无法连接设备；请确认当前页面来自棒子或已配置的维护地址');
      throw error;
    } finally { clearTimeout(timer); }
  }

  auth(command, timeout) {
    if (!this.token) return Promise.reject(new Error('请先连接并登录设备'));
    return this.request(command, true, timeout);
  }

  transcriptKind(challenge) {
    try {
      const value = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array(challenge.transcript)));
      return value.kind;
    } catch { throw new Error('登录挑战格式无效'); }
  }

  async authenticateWith(key, publicKey) {
    await this.discover();
    const challenge = await this.request({ op: 'challenge', public_key: Array.from(publicKey) }, false);
    const signature = await prove(challenge, unhex(this.pin), publicKey, key.privateKey, 'login', undefined, this.transcriptKind(challenge));
    const result = await this.request({ op: 'authenticate', challenge_id: challenge.id, signature }, false);
    if (!/^[a-f0-9]{64}$/.test(result.token)) throw new Error('登录响应无效');
    this.session.start(result.token, result.expires_in_seconds);
    await this.save('pin', this.pin);
    this.key = key; this.publicKey = publicKey; this.token = result.token;
    this.startRenewal();
    this.onSessionChange?.(true);
    return result;
  }

  async loginApproved() {
    if (!this.pin) throw new Error('这个浏览器还没有登录过这台设备，请使用用户名密码登录');
    const result = await this.authenticateWith(this.key, this.publicKey);
    this.saveTab();
    return result;
  }

  async loginPassword(username, password) {
    await this.discover();
    const pin = unhex(this.pin);
    const seed = deriveSeed(pin, username, password);
    const pair = await importKeyPair(seed);
    const derived = seedPublicKey(seed);
    seed.fill(0);
    const previous = { key: this.key, publicKey: this.publicKey };
    await tryIdentity({
      use: () => {},
      login: () => this.authenticateWith(pair, derived),
      loggedIn: () => !!this.token,
      commit: async () => {
        if (!await this.stored('key-before-password')) await this.save('key-before-password', previous.key);
        await this.save('key', pair);
        await this.save('pin', this.pin);
      },
      rollback: () => { this.key = previous.key; this.publicKey = previous.publicKey; }
    });
    this.saveTab();
    return this.token;
  }

  async pair(scopes, expectedPin) {
    if (!/^[a-f0-9]{64}$/.test(expectedPin || '')) throw Error('请填写通过可信渠道取得的设备公钥');
    await this.discover();
    if (expectedPin !== this.pin) throw Error('设备公钥与输入值不一致，未申请配对');
    const key = this.key, publicKey = this.publicKey;
    const challenge = await this.request({op:'pair_challenge',public_key:Array.from(publicKey),kind:'client',scopes},false);
    const signature = await prove(challenge,unhex(expectedPin),publicKey,key.privateKey,'pair',scopes,'client');
    if (key !== this.key || expectedPin !== this.pin || this.token) throw Error('浏览器登录状态已变化，未提交申请');
    const receipt = await this.request({op:'pair_proof',challenge_id:challenge.id,signature},false);
    if (!/^[a-f0-9]{64}$/.test(receipt?.pairing_id)) throw Error('设备返回的配对申请编号无效');
    return receipt;
  }

  async setupOwner(setupCode) {
    if (!/^[a-f0-9]{64}$/.test(setupCode)) throw new Error('请填写可信维护入口提供的临时设置码');
    const challenge = await this.request({ op: 'setup_challenge', setup_code: setupCode, public_key: Array.from(this.publicKey) }, false);
    const signature = await prove(challenge, unhex(this.pin), this.publicKey, this.key.privateKey, 'bootstrap', undefined, 'owner');
    const result = await this.request({ op: 'setup_finish', setup_code: setupCode, challenge_id: challenge.id, signature }, false);
    if (result.owner_initialized !== true) throw new Error('首次设置结果尚未确认，请尝试正常登录；不要重复初始化');
    return this.loginApproved();
  }

  startRenewal() {
    clearInterval(this.renewTimer);
    this.renewTimer = setInterval(() => {
      if (!this.token || document.hidden) return;
      const current = this.token;
      this.session.ensure().catch(() => { if (current === this.token && this.session.remaining() <= 0 && !this.awaitingUpdate?.()) this.logout(); });
    }, 30000);
  }

  logout() {
    clearInterval(this.renewTimer);
    this.session.reset();
    forgetTabSession();
    this.token = null;
    this.onSessionChange?.(false);
  }
}
