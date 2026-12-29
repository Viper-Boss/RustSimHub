// SPDX-License-Identifier: AGPL-3.0-only
import { action, byId as $, element } from './desk-elements.js';

// 3GPP TS 23.038 §6.2.1. The estimate assumes a six-byte concatenation
// header. The modem and carrier decide actual encoding and billing.
const basic = new Set(
  '@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ !"#¤%&\'()*+,-./0123456789:;<=>?¡' +
  'ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà');
const extended = new Set('\f^{}\\[~]|€');

export function estimateSms(text) {
  const chars = Array.from(text);
  const gsm = chars.every(c => basic.has(c) || extended.has(c));
  const width = c => gsm ? (extended.has(c) ? 2 : 1) : c.length;
  const units = chars.reduce((n, c) => n + width(c), 0);
  const capacity = gsm ? (units <= 160 ? 160 : 153) : (units <= 70 ? 70 : 67);
  let segments = units ? 1 : 0, last = 0;
  // Keep an escape pair or a UTF-16 surrogate pair together at the boundary.
  for (const c of chars) {
    const size = width(c);
    if (last + size > capacity) { segments++; last = 0; }
    last += size;
  }
  return { encoding:gsm ? 'GSM-7' : 'Unicode', characters:chars.length, units, segments, last, capacity };
}

const MAX_PHRASES = 12;
const bytes = new TextEncoder();
const byteLength = text => bytes.encode(text).length;
const publicKey = /^[a-f0-9]{64}$/i;
// A phrase must survive a textarea round trip without hidden direction changes.
const unsafe = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069\ud800-\udfff]/u;

function validPhrase(text, limit) {
  return typeof text === 'string' && text.length <= limit && !!text.trim() &&
    !unsafe.test(text) && byteLength(text) <= limit;
}

function readPhrases(data, limit) {
  if (data === undefined) return [];
  if (!Array.isArray(data) || data.length > MAX_PHRASES ||
      !Array.from(data).every(text => validPhrase(text, limit)) || new Set(data).size !== data.length)
    throw Error('常用语格式异常，原数据已保留');
  return data;
}

export function bindComposeTools(view, limit = 4096) {
  const root = $('composeTools'), body = $('smsBody'), modal = $('composeModal');
  const bar = element('div','compose-tools-bar'), meter = element('div','compose-meter');
  const summary = element('strong'), detail = element('span'), progress = element('progress');
  const toggle = action('常用语', togglePhrases, 'list', 'compose-toggle');
  const panel = element('div','compose-phrases'), list = element('div','compose-phrase-list');
  const controls = element('div','compose-phrase-controls'), count = element('span');
  const save = action('保存当前正文', () => change(body.value, false), 'plus', 'compose-save');
  const status = element('div','compose-phrase-status');
  let session = null;

  meter.id = 'composeEstimate';
  body.setAttribute('aria-describedby', meter.id);
  meter.title = '按常见短信编码估算。扩展符号或表情可能占多个单位，实际分段和计费以运营商为准。';
  progress.setAttribute('aria-hidden','true');
  meter.append(summary, detail, progress);
  toggle.id = 'composePhrasesToggle';
  panel.id = 'composePhrases';
  toggle.setAttribute('aria-controls',panel.id);
  save.id = 'composePhraseSave';
  status.setAttribute('role','status');
  controls.append(save, count);
  panel.append(controls, element('p','','仅存此浏览器，退出后保留。'), status, list);
  bar.append(meter, toggle);
  root.replaceChildren(bar, panel);
  body.addEventListener('input', () => {
    // A save acknowledgement is about the previous text, never an autosave.
    if (session?.rows && !session.busy) status.textContent = '';
  });

  function scope() {
    if (!view.real || !view.api.db || view.api.identityChanged) return '';
    const pin = view.api.pin, key = view.browserKey();
    return publicKey.test(pin) && publicKey.test(key) ? 'sms-phrases-v1:'+pin+':'+key : '';
  }
  function editable() {
    return view.real && !body.disabled && !body.readOnly && !view.smsBusy && !view.phoneBusy() &&
      !view.testRunning && !view.smsHold() && !view.reviewableSms() && view.canStartSms();
  }
  const visible = () => modal.classList.contains('open') && !modal.inert && !document.hidden;
  const current = job => session === job && view.current(job.epoch) && job.key === scope() && editable() && visible();

  function dismiss() {
    session = null;
    panel.hidden = true;
    panel.removeAttribute('aria-busy');
    toggle.setAttribute('aria-expanded','false');
    list.replaceChildren();
    list.inert = false;
    status.textContent = count.textContent = '';
    save.disabled = true;
  }
  function reset() {
    dismiss();
    summary.textContent = detail.textContent = '';
    progress.value = 0;
    toggle.disabled = true;
    root.hidden = true;
  }
  function render() {
    if (!view.real) return reset();
    const text = body.value, size = byteLength(text), info = estimateSms(text);
    const {characters, segments, encoding, last, capacity} = info;
    root.hidden = false;
    meter.dataset.state = size > limit ? 'over' : segments > 1 ? 'multiple' : 'single';
    summary.textContent = (size > limit ? '超出 '+(size-limit)+' 字节' : characters+' 字符') +
      (segments ? ' · 约 '+segments+' 段' : ' · 0 段');
    detail.textContent = segments ? encoding+' · '+(segments > 1 ? '末段 ' : '')+last+'/'+capacity : '中文单段约 70 字';
    progress.max = capacity;
    progress.value = last;
    toggle.disabled = !editable() || !scope();
    if (!session) return;
    if (toggle.disabled || session.key !== scope() || !view.current(session.epoch)) return dismiss();
    save.disabled = session.busy || !session.rows || session.rows.length >= MAX_PHRASES ||
      !validPhrase(text, limit) || session.rows.includes(text);
  }
  function show(job, message) {
    if (session !== job) return;
    if (!current(job)) return dismiss();
    job.busy = false;
    panel.removeAttribute('aria-busy');
    list.inert = false;
    status.textContent = message;
    if (job.rows) {
      count.textContent = job.rows.length+' / '+MAX_PHRASES;
      list.replaceChildren(...job.rows.map((text, index) => {
        const row = element('div','compose-phrase');
        const preview = element('bdi','',text);
        preview.id = 'composePhraseText'+index;
        const insert = action('插入', () => {
          if (row.isConnected && current(job) && !job.busy) insertAtCaret(text);
        }, null, 'compose-insert');
        const remove = action('删除', () => {
          if (row.isConnected && current(job) && !job.busy && confirm('从当前浏览器删除这条常用语？'))
            void change(text, true);
        }, null, 'compose-remove');
        for (const button of [insert,remove]) button.setAttribute('aria-describedby',preview.id);
        row.append(preview, insert, remove);
        return row;
      }));
    }
    render();
  }
  async function togglePhrases() {
    if (session) return dismiss();
    const key = scope();
    if (!key || !editable() || !visible()) return;
    const job = session = { key, epoch:view.viewEpoch, busy:true, rows:null };
    panel.hidden = false;
    panel.setAttribute('aria-busy','true');
    toggle.setAttribute('aria-expanded','true');
    status.textContent = '正在读取…';
    let stored;
    try { stored = await view.api.stored(key); }
    catch { return show(job,'读取失败，请收起后重试'); }
    if (session !== job) return;
    try { job.rows = readPhrases(stored, limit); }
    catch (error) { return show(job,error.message); }
    show(job, job.rows.length ? '' : '还没有常用语，可保存上方正文。');
  }
  async function change(text, remove) {
    const job = session;
    if (!job?.rows || job.busy || !current(job) || !validPhrase(text, limit) || (!remove && save.disabled)) return;
    job.busy = save.disabled = list.inert = true;
    panel.setAttribute('aria-busy','true');
    let result, issue = '';
    try {
      // Apply to the latest version in a single IndexedDB transaction.
      await view.api.atomicStored(job.key, stored => {
        if (!current(job)) throw Error('已关闭');
        try {
          const rows = readPhrases(stored, limit);
          if (remove) {
            if (!rows.includes(text)) throw Error('已在其他页面删除，请重新展开');
            result = rows.filter(row => row !== text);
          } else {
            if (text !== body.value) throw Error('正文已变化，请重新保存');
            if (rows.includes(text)) throw Error('这条常用语已保存，请重新展开');
            if (rows.length >= MAX_PHRASES) throw Error('常用语已满，请先删除一条');
            result = [text, ...rows];
          }
          return result;
        } catch (error) { issue = error.message; throw error; }
      });
      job.rows = result;
      show(job, remove ? '已删除' : text === body.value ? '已保存到此浏览器' : '已保存先前正文，当前改动未保存');
    } catch { show(job, issue || '保存失败，请检查浏览器存储'); }
  }
  function insertAtCaret(text) {
    // Keep selected text too. Inserting a phrase must never erase the draft.
    const at = body.selectionEnd, draft = body.value;
    const next = draft.slice(0,at) + text + draft.slice(at);
    if (byteLength(next) > limit || (body.maxLength >= 0 && next.length > body.maxLength)) {
      status.textContent = '插入后会超过 '+limit+' 字节，正文已保留';
      return;
    }
    if (/\p{Surrogate}/u.test(next)) {
      status.textContent = '请将光标移到完整字符之后';
      return;
    }
    body.setRangeText(text, at, at, 'end');
    dismiss();
    body.dispatchEvent(new Event('input',{bubbles:true}));
    body.focus();
  }
  reset();
  return {render, reset};
}
