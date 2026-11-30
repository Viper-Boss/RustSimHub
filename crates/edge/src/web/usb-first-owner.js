// SPDX-License-Identifier: AGPL-3.0-only
import {deriveSeed, normalizePassword, normalizeUsername, publicKey, sign} from './password.js';

const $ = id => document.getElementById(id);
const form = $('owner-setup');
const status = $('setup-status');
const submit = $('setup-submit');
const hex = bytes => Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('');
const keyArray = values => Array.isArray(values) && values.length === 32 &&
  values.every(byte => Number.isInteger(byte) && byte >= 0 && byte <= 255);

async function api(command) {
  const id = hex(crypto.getRandomValues(new Uint8Array(16)));
  const response = await fetch('/api/v2', {
    method: 'POST',
    headers: {'Content-Type': 'application/json', 'X-RustSimHub-Request': '2'},
    body: JSON.stringify({protocol: 2, id, command}),
    credentials: 'omit', cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(17000),
  });
  if (!response.ok) throw Error('设置服务暂不可用，请刷新页面。');
  const reply = await response.json();
  if (reply?.protocol !== 2 || reply.id !== id || !reply.result || 'error' in reply.result) {
    throw Error('设备拒绝了请求，请核对一次性设置码和设备状态。');
  }
  return reply.result;
}

function bootstrapTranscript(challenge, device, key) {
  if (!/^[a-f0-9]{64}$/.test(challenge?.id) || !Array.isArray(challenge.transcript) ||
      challenge.transcript.length > 4096 ||
      !challenge.transcript.every(byte => Number.isInteger(byte) && byte >= 0 && byte <= 255)) {
    throw Error('设备挑战格式无效。');
  }
  const raw = Uint8Array.from(challenge.transcript);
  const proof = JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(raw));
  if (proof.domain !== 'RustSimHub.Auth.v1' || proof.purpose !== 'bootstrap' ||
      proof.kind !== 'owner' || proof.scopes !== 1023 || proof.generation !== 0 ||
      proof.challenge_id !== challenge.id || !keyArray(proof.device_public_key) ||
      !keyArray(proof.client_public_key) || hex(proof.device_public_key) !== hex(device) ||
      hex(proof.client_public_key) !== hex(key)) {
    throw Error('设备挑战与本次设置不符。');
  }
  return raw;
}

async function readSetup() {
  const state = await api({op: 'identity'});
  if (!keyArray(state.public_key) || typeof state.owner_setup_available !== 'boolean') {
    throw Error('设备身份未获得确认。');
  }
  form.hidden = !state.owner_setup_available;
  status.textContent = state.owner_setup_available ?
    '请通过 USB 连接，用一次性设置码创建管理员。' :
    '管理员已设置，请打开管理后台登录。';
  return state;
}

form.addEventListener('submit', async event => {
  event.preventDefault();
  if (submit.disabled) return;
  submit.disabled = true;
  let seed;
  try {
    const username = normalizeUsername($('setup-username').value);
    const password = normalizePassword($('setup-password').value);
    if (password !== $('setup-confirm').value.normalize('NFC')) throw Error('两次密码输入不同。');
    const setupCode = $('setup-code').value.trim().toLowerCase();
    if (!/^[a-f0-9]{64}$/.test(setupCode)) throw Error('请填写一次性设置码。');
    $('setup-password').value = $('setup-confirm').value = $('setup-code').value = '';
    const state = await readSetup();
    if (!state.owner_setup_available) return;
    status.textContent = '正在生成管理员身份…';
    await new Promise(resolve => setTimeout(resolve, 30));
    const device = Uint8Array.from(state.public_key);
    seed = deriveSeed(device, username, password);
    const key = publicKey(seed);
    const challenge = await api({op: 'setup_challenge', setup_code: setupCode, public_key: Array.from(key)});
    const signature = Array.from(sign(seed, bootstrapTranscript(challenge, device, key)));
    let result;
    try {
      result = await api({op: 'setup_finish', setup_code: setupCode, challenge_id: challenge.id, signature});
    } catch (error) {
      const after = await readSetup().catch(() => null);
      if (after?.owner_setup_available === false) return;
      throw error;
    }
    if (result.owner_initialized !== true) throw Error('设置结果未确认，请刷新页面核对。');
    form.hidden = true;
    status.textContent = '管理员已创建。请打开管理后台，用刚设置的账号登录。';
  } catch (error) {
    status.textContent = error.message;
  } finally {
    seed?.fill(0);
    submit.disabled = false;
  }
});

void readSetup().catch(error => { status.textContent = error.message; });
