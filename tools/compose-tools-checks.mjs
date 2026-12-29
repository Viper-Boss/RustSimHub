// SPDX-License-Identifier: AGPL-3.0-only
// Exercise the actual workspace modules with isolated controls and a local store.
import assert from 'node:assert/strict';
import test from 'node:test';
import { setImmediate as settle } from 'node:timers/promises';
import { bindComposeTools, estimateSms } from '../crates/edge/src/web/workspace/compose-tools.js';

test('default alphabet, extensions and switching the whole message to Unicode', () => {
  assert.deepEqual(estimateSms(''),{encoding:'GSM-7', characters:0, units:0, segments:0, last:0, capacity:160});
  const special = '£¥Δ_ΦΓΛΩΠΨΣΘΞÆæßÉÖåà¡¿\r\n@¤';
  assert.equal(estimateSms(special).units,special.length);
  assert.equal(estimateSms(special).encoding,'GSM-7');
  assert.equal(estimateSms('\f^{}\\[~]|€').units,20);
  for (const c of ['汉','é\u0301','\x60','\t','🙂','…']) {
    const text = '€'.repeat(3) + c;
    assert.equal(estimateSms(text).encoding,'Unicode');
    assert.equal(estimateSms(text).units,text.length);
  }
});

test('single and multipart boundaries keep double-unit symbols together', () => {
  for (const [text,segments,capacity,last] of [
    ['a'.repeat(160),1,160,160], ['a'.repeat(161),2,153,8],
    ['字'.repeat(70),1,70,70], ['字'.repeat(71),2,67,4],
    ['字'.repeat(134),2,67,67], ['字'.repeat(135),3,67,1],
    ['€'.repeat(80),1,160,160], ['€'.repeat(81),2,153,10],
    ['€'.repeat(153),3,153,2], ['a'.repeat(152)+'^'+'b'.repeat(152),3,153,1],
    ['🙂'.repeat(35),1,70,70], ['🙂'.repeat(36),2,67,6], ['🙂'.repeat(67),3,67,2],
    ['汉'.repeat(66)+'🙂'+'汉'.repeat(66),3,67,1],
  ]) {
    const result = estimateSms(text);
    assert.deepEqual([result.segments,result.capacity,result.last],[segments,capacity,last]);
  }
});

class Control extends EventTarget {
  children = [];
  dataset = {};
  attributes = new Map();
  value = '';
  textContent = '';
  isConnected = true;
  setAttribute(k,v) { this.attributes.set(k,v); }
  removeAttribute(k) { this.attributes.delete(k); }
  append(...kids) { this.children.push(...kids); }
  replaceChildren(...kids) {
    for (const child of this.children) child.isConnected = false;
    this.children = kids;
  }
  focus() { this.focused = true; }
  setRangeText(text, start, end) {
    this.value = this.value.slice(0,start) + text + this.value.slice(end);
    this.selectionEnd = start + text.length;
  }
  find(name) {
    if (this.className === name || this.id === name) return this;
    for (const child of this.children) {
      const node = child.find(name);
      if (node) return node;
    }
  }
  // Deliberately dispatch even on disabled buttons to test the event guards.
  click() { this.dispatchEvent(new Event('click')); }
}

function setup(limit = 4096) {
  const root = new Control(), body = new Control(), modal = new Control();
  modal.open = true;
  modal.classList = {contains:name => name==='open' && modal.open};
  const controls = {composeTools:root,smsBody:body,composeModal:modal};
  globalThis.document = {getElementById:id => controls[id],createElement:() => new Control(),createElementNS:() => new Control()};
  globalThis.confirm = () => true;
  const store = new Map(), events = {reads:0,writes:0,inputs:0};
  const api = {
    db:{}, pin:'a'.repeat(64),
    async stored(key) { events.reads++; return store.get(key); },
    async atomicStored(key,change) { store.set(key,change(store.get(key))); events.writes++; },
  };
  const view = {
    api, real:true, viewEpoch:1, browser:'b'.repeat(64),
    browserKey() { return this.browser; }, current(epoch) { return this.real && this.viewEpoch === epoch; },
    phoneBusy() { return this.working; }, smsHold() { return this.hold; },
    reviewableSms() { return this.review; }, canStartSms() { return !this.pending; }
  };
  const tools = bindComposeTools(view,limit);
  body.addEventListener('input',() => { events.inputs++; tools.render(); });
  const fill = text => { body.value=text; body.selectionEnd=text.length; tools.render(); };
  const get = name => root.find(name);
  const open = async () => { get('compose-toggle').click(); await settle(); };
  const save = async () => { get('compose-save').click(); await settle(); };
  fill('');
  return {root,body,modal,view,store,events,api,tools,fill,open,save,get};
}

const key = 'sms-phrases-v1:'+'a'.repeat(64)+':'+'b'.repeat(64);

test('only explicit save persists the exact text and insertion preserves selections', async () => {
  const {get,store,fill,body,events,open,save,tools} = setup();
  const text = '  早安\n🙂  ';
  fill(text);
  assert.deepEqual(events,{reads:0,writes:0,inputs:0});
  await open();
  assert.equal(store.size,0);
  assert.equal(get('compose-save').type,'button');
  await save();
  await save();
  assert.equal(events.writes,1);
  assert.deepEqual(store.get(key),[text]);
  fill('甲乙丙');
  body.selectionStart=0;
  body.selectionEnd=2;
  const insert = get('compose-insert');
  assert.equal(insert.type,'button');
  insert.click();
  insert.click();
  assert.equal(body.value,'甲乙'+text+'丙');
  assert.equal(body.selectionEnd,2+text.length);
  assert.equal(events.inputs,1);
  assert.ok(body.focused);
  assert.equal(get('compose-phrase-list').children.length,0);
  tools.reset();
  assert.equal(body.value,'甲乙'+text+'丙');
  assert.equal(events.writes,1);
});

test('byte limit and surrogate boundaries fail closed, including an injected smaller cap', async () => {
  const {store,open,get,fill,body,events} = setup(8);
  store.set(key,['🙂']);
  await open();
  fill('中文');
  get('compose-insert').click();
  assert.equal(body.value,'中文');
  assert.match(get('compose-phrase-status').textContent,/8 字节/);
  fill('🙂');
  body.selectionEnd=1;
  get('compose-insert').click();
  assert.equal(body.value,'🙂');
  assert.equal(events.inputs,0);
  body.selectionEnd=2;
  get('compose-insert').click();
  assert.equal(body.value,'🙂🙂');
  assert.equal(events.inputs,1);
  fill('中'.repeat(3));
  assert.equal(get('compose-meter').dataset.state,'over');
});

test('stale events cannot edit or store while busy, on review, after navigation or without a writer', async () => {
  const blocks = [
    t=>t.body.disabled=true, t=>t.body.readOnly=true, t=>t.view.real=false, t=>t.view.smsBusy=true,
    t=>t.view.working=true, t=>t.view.testRunning=true, t=>t.view.hold='只读', t=>t.view.review={},
    t=>t.view.pending=true, t=>t.view.viewEpoch++, t=>t.modal.inert=true, t=>t.modal.open=false,
    ()=>document.hidden=true, t=>t.api.pin='c'.repeat(64), t=>t.view.browser='d'.repeat(64),
    t=>t.api.identityChanged=true, t=>t.api.db=null, t=>t.tools.reset()
  ];
  for (const block of blocks) {
    const t = setup();
    t.store.set(key,['示例']);
    t.fill('原文');
    await t.open();
    const actions = ['compose-insert','compose-remove','compose-save'].map(t.get);
    block(t);
    for (const button of actions) button.click();
    await settle();
    assert.equal(t.body.value,'原文');
    assert.equal(t.events.inputs,0);
    assert.equal(t.events.writes,0);
    t.tools.render();
    if (t.api.identityChanged || !t.view.real || t.api.pin[0] !== 'a' || t.view.browser[0] !== 'b')
      assert.equal(t.get('compose-phrase-list').children.length,0);
  }
});

test('changed device and browser have independent stores, with stale reads fenced', async () => {
  const t=setup();
  t.store.set(key,['原有']);
  const read = t.api.stored;
  let resolve;
  t.api.stored=() => new Promise(done => { resolve=done; });
  await t.open();
  t.tools.reset();
  t.api.stored=read;
  t.api.pin='f'.repeat(64);
  t.fill('另一设备');
  await t.open();
  resolve(['过期']);
  await settle();
  assert.equal(t.get('compose-phrase-list').children.length,0);
  await t.save();
  t.view.browser='e'.repeat(64);
  t.fill('另一浏览器');
  await t.open();
  assert.equal(t.get('compose-phrase-list').children.length,0);
  await t.save();
  assert.deepEqual([...t.store.values()],[['原有'],['另一设备'],['另一浏览器']]);
});

test('a save acknowledgement never implies persistence of later edits', async () => {
  const t=setup();
  t.fill('第一段');
  await t.open();
  await t.save();
  const status = t.get('compose-phrase-status');
  assert.equal(status.textContent,'已保存到此浏览器');
  t.fill('第二段');
  t.body.dispatchEvent(new Event('input'));
  assert.equal(status.textContent,'');
  assert.deepEqual(t.store.get(key),['第一段']);
  const write=t.api.atomicStored;
  t.api.atomicStored=async (...args) => { await write(...args); t.fill('新草稿'); };
  await t.save();
  assert.deepEqual(t.store.get(key),['第二段','第一段']);
  assert.equal(status.textContent,'已保存先前正文，当前改动未保存');
  assert.equal(t.body.value,'新草稿');
});

test('closing, losing login or entering a pending state clears the panel and fences late saves', async () => {
  for (const interrupt of [t=>t.tools.reset(), t=>t.view.real=false, t=>t.view.pending=true, t=>t.view.review={}]) {
    const t=setup();
    t.store.set(key,['旧短语']);
    t.fill('未保存');
    await t.open();
    let release;
    const write=t.api.atomicStored;
    t.api.atomicStored=async (...args) => { await new Promise(done=>{ release=done; }); await write(...args); };
    await t.save();
    interrupt(t);
    t.tools.render();
    if (!t.view.real) assert.equal(t.root.hidden,true);
    release();
    await settle();
    assert.equal(t.get('compose-phrase-list').children.length,0);
    assert.equal(t.get('compose-phrase-status').textContent,'');
    assert.equal(t.get('compose-toggle').attributes.get('aria-expanded'),'false');
    assert.equal(t.body.value,'未保存');
    assert.deepEqual(t.store.get(key),['旧短语']);
  }
});

test('atomic save rechecks session, draft, permissions and latest tab state', async () => {
  for (const invalidate of [t=>t.tools.reset(),t=>t.fill('已改'),t=>t.view.pending=true,t=>t.api.pin='']) {
    const t=setup();
    t.fill('待保存');
    await t.open();
    const previous=t.api.atomicStored;
    t.api.atomicStored=async (...args) => { invalidate(t); await previous(...args); };
    await t.save();
    assert.equal(t.store.size,0);
  }
  const t=setup();
  t.fill('本页');
  await t.open();
  t.store.set(key,['其他页面']);
  await t.save();
  assert.deepEqual(t.store.get(key),['本页','其他页面']);
  globalThis.confirm=()=>false;
  t.get('compose-remove').click();
  assert.equal(t.events.writes,1);
  globalThis.confirm=()=>true;
  t.get('compose-remove').click();
  await settle();
  assert.deepEqual(t.store.get(key),['其他页面']);
  assert.equal(t.body.value,'本页');
});

test('incompatible storage and rejected transactions never overwrite data or leak raw errors', async () => {
  for (const bad of [null,{},[1],['\0'],['\ud800'],['a','a'],['a'.repeat(4097)],Array(13).fill('x')]) {
    const t=setup();
    t.store.set(key,bad);
    t.fill('测试');
    await t.open();
    await t.save();
    assert.equal(t.events.writes,0);
    assert.equal(t.store.get(key),bad);
    assert.equal(t.get('compose-save').disabled,true);
  }
  const t=setup();
  await t.open();
  for (const bad of ['   ','\0','\u202e文本','字'.repeat(1366)]) {
    t.fill(bad);
    assert.equal(t.get('compose-save').disabled,true);
  }
  t.fill('示例');
  t.api.atomicStored=async () => { throw Error('internal detail'); };
  await t.save();
  assert.equal(t.get('compose-save').disabled,false);
  assert.equal(t.get('compose-phrase-status').textContent,'保存失败，请检查浏览器存储');
  assert.equal(t.events.writes,0);
});
