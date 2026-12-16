// SPDX-License-Identifier: AGPL-3.0-only
// Exercise the workspace archive against synthetic API replies, without a device.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';

const source = await readFile(new URL('../crates/edge/src/web/workspace/history.js',import.meta.url),'utf8');
const clients = await readFile(new URL('../crates/edge/src/web/clients.js',import.meta.url));
const {clientsInput} = await import('data:text/javascript;base64,'+clients.toString('base64'));
class Element {
  value = '';
  children = [];
  dataset = {};
  attributes = {};
  get childElementCount() { return this.children.length; }
  get textContent() { return this.children.map(child => child.textContent ?? child).join(''); }
  set textContent(text) { this.children = [text]; }
  append(...items) { this.children.push(...items); }
  replaceChildren(...items) { this.children = items; this.value = items[0]?.value ?? ''; }
  setAttribute(name,value) { this.attributes[name] = value; }
  removeAttribute(name) { delete this.attributes[name]; }
  querySelector(selector) {
    if (selector === '[aria-current]') return this.children.find(item => item.attributes['aria-current']);
    assert.equal(selector,'input:checked');
    return null;
  }
}
const nodes = new Map();
const document = {
  getElementById(id) {
    if (!nodes.has(id)) nodes.set(id,new Element());
    return nodes.get(id);
  },
  createElement:() => new Element()
};
const HistoryArchive = vm.runInNewContext(source.replace(/^import .*;$/gm,'').replace('export class','class')+'\nHistoryArchive;',{
  document, clientsInput, matchMedia:() => ({matches:false}), TextEncoder,
  Option:class { constructor(text,value) { this.textContent = text; this.value = value; } }
},{filename:'history.js'});
const key = 'a'.repeat(64), audience = 'b'.repeat(64), archive_epoch = 'c'.repeat(64);
const ids = Array.from({length:17},(_,i) => String(9007199254740992n+BigInt(i)));
const row = (id,entity='sms') => ({archived:true,entity,id,deleted:id===ids[1]});
function page(records) {
  const entity = records[0].entity;
  return {archived:true,records,cursor:{source:key,entity,after:records.at(-1).id,audience,archive_epoch}};
}
const first = page(ids.slice(0,16).map(id => row(id)));
const requests = [];
let respond;
const archive = new HistoryArchive({verify:async()=>{},request:async command => {
  requests.push(command);
  if (command.op === 'health') return {history_read_api:true};
  if (command.op === 'history_sources') return {archived:true,sources:[{source:key,entities:['sms','calls']}]};
  return respond(command);
}});
const fail = fields => () => { throw Object.assign(Error('模拟读取失败'),fields); };
const open = async () => {
  respond = () => first;
  await archive.open();
  assert.equal(archive.list.childElementCount,16);
  assert.equal(requests.at(-1).limit,16);
  assert.equal(requests.at(-1).after,null);
};
respond = fail({httpStatus:429});
await archive.open();
assert.equal(archive.cursor,null);
assert.equal(archive.more.hidden,false);
assert.equal(archive.more.disabled,false);
assert.equal(archive.more.textContent,'重试读取记录');
respond = () => first;
await archive.more.onclick();
assert.equal(requests.at(-1).after,null);
assert.equal(archive.more.textContent,'读取下一页');
for (const reason of [{httpStatus:429},{coreCode:'busy'},{httpStatus:503}]) {
  respond = fail(reason);
  const count = requests.length;
  await archive.more.onclick();
  assert.equal(requests.length,count+1);
  assert.equal(requests.at(-1).after,first.cursor);
  assert.equal(archive.list.childElementCount,16);
  assert.equal(archive.cursor,first.cursor);
  assert.equal(archive.more.disabled,false);
  assert.equal(archive.more.hidden,false);
  assert.match(archive.status.textContent,/重试/);
}
respond = () => page([row(ids[16])]);
await archive.more.onclick();
assert.equal(requests.at(-1).after,first.cursor);
assert.deepEqual(archive.list.children.map(item => item.dataset.historyId),ids);
assert.equal(archive.more.hidden,true);

respond = fail({httpStatus:429});
await archive.list.children[0].onclick();
assert.equal(archive.list.childElementCount,17);
assert.match(archive.detail.textContent,/重试/);
respond = () => ({...row(ids[0]),content:'测试短信'});
await archive.detail.children.at(-1).onclick();
assert.equal(requests.at(-1).record_id,ids[0]);
assert.match(archive.detail.textContent,/测试短信/);
respond = () => ({...row(ids[1]),deleted_at:'删除时间戳',content:'不应显示'});
await archive.list.children[1].onclick();
assert.match(archive.detail.textContent,/删除时间戳/);
assert.doesNotMatch(archive.detail.textContent,/不应显示|测试短信/);

let release;
respond = () => new Promise(resolve => { release = resolve; });
const pending = archive.list.children[0].onclick();
archive.entity.value = 'calls';
respond = () => page([row('9','calls')]);
await archive.entity.onchange();
respond = () => ({...row('9','calls'),direction:'incoming',remote_number:'000',phase:'ended'});
await archive.list.children[0].onclick();
release({...row(ids[0]),content:'过时的短信'});
await pending;
assert.match(archive.detail.textContent,/对方号码000通话阶段ended/);
assert.doesNotMatch(archive.detail.textContent,/过时的短信/);

respond = fail({coreCode:'denied'});
await archive.list.children[0].onclick();
assert.equal(archive.detail.hidden,true);
assert.equal(archive.list.childElementCount,0);
assert.equal(archive.source.disabled,true);
const next = page([row(ids[16])]);
for (const bad of [page([row(ids[15])]),{...next,cursor:{...next.cursor,audience:'d'.repeat(64)}}]) {
  await open();
  respond = () => bad;
  await archive.more.onclick();
  assert.equal(archive.list.childElementCount,0);
  assert.equal(archive.cursor,null);
  assert.equal(archive.source.disabled,true);
}
await open();
respond = () => new Promise(resolve => { release = resolve; });
const latePage = archive.more.onclick();
const beforeDuplicate = requests.length;
await archive.more.onclick();
assert.equal(requests.length,beforeDuplicate);
await open();
release(next);
await latePage;
assert.equal(archive.list.childElementCount,16);
assert.equal(archive.more.hidden,false);
respond = () => new Promise(resolve => { release = resolve; });
const clientsPending = archive.access.load();
await Promise.resolve();
archive.reset();
release([{kind:'client',active:true,generation:1,scopes:3,id:'synthetic',public_key:Array(32).fill(1)}]);
await clientsPending;
assert.equal(archive.access.form.hidden,true);
assert.equal(archive.access.target.childElementCount,0);
console.log('PASS history paging, retries, details, access reset and stale replies');
