// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const web = new URL('../crates/edge/src/web/workspace/',import.meta.url);
const moduleUrl = text => 'data:text/javascript;base64,' + Buffer.from(text).toString('base64');
const helpers = moduleUrl(await readFile(new URL('desk-elements.js',web),'utf8'));
const source = await readFile(new URL('call-library.js',web),'utf8');
const { bindCallLibrary, callDate } = await import(moduleUrl(source.replace('./desk-elements.js',helpers)));

const start = new Date(2026,10,15,23,58).getTime()/1000;
const timed = {ended:true,connected_at:start,ended_at:start+300};
assert.equal(callDate(timed),'结束 2026/11/16 00:03');
assert.equal(callDate({...timed,ended:false}),'接通 2026/11/15 23:58');
assert.equal(callDate({ended:true,connected_at:start}),'接通 2026/11/15 23:58');
for (const value of [undefined,null,false,NaN,Infinity,-1,0,0.5,'1700000000',1700000000000]) {
  assert.equal(callDate({ended:true,connected_at:value,ended_at:value}),'');
}

class Node {
  children = [];
  dataset = {};
  attrs = {};
  value = '';
  append(...elements) { this.children.push(...elements); }
  replaceChildren(...elements) { this.children = elements; }
  addEventListener(type,fn) { this[type] = fn; }
  setAttribute(key,value) { this.attrs[key] = value; }
  focus() { this.focused = true; }
}
const root = new Node(), history = new Node();
globalThis.document = {
  createElement:()=>new Node(), createElementNS:()=>new Node(),
  getElementById:id=>({callLibrary:root,callHistory:history})[id],
};
const records = {modes:{call:false},selected:{call:new Set()},needsReview:()=>false};
const incoming = Object.freeze({number:'+1 (555) 0100',kind:'in',missed:true,ended:true});
const outgoing = Object.freeze({number:'5550101',kind:'out',missed:false,ended:true});
const other = Object.freeze({number:'号码未知',kind:'unknown',label:'未接来电',missed:'true'});
const live = Object.freeze({number:'5550102',kind:'in',live:true});
let rows = Object.freeze([incoming,outgoing,other,live]);
let visible, name = '张三 Alice';
const view = {
  callsTotal:5,records,
  book:{find:number=>number===incoming.number ? {name} : null},
  renderCalls() { visible = library.filter(rows); },
};
const library = bindCallLibrary(view);
const [bar,footer,scope] = root.children;
const [field,types] = bar.children, [status,reset] = footer.children;
const input = field.children.at(-1);
const [all,missed,ins,outs] = types.children;
const counts = () => types.children.map(button=>button.children[1].textContent);
const search = (term,isComposing=false) => { input.value = term; input.input({isComposing}); };
view.renderCalls();
assert.equal(input.type,'search');
assert.equal(input.enterKeyHint,'search');
assert.deepEqual(visible,rows);
assert.deepEqual(counts(),['4','1','2','1']);
assert.match(status.textContent,/已加载 4 \/ 5 条/);
assert.equal(scope.hidden,true);
missed.click();
assert.deepEqual(visible,[incoming]);
assert.equal(missed.attrs['aria-pressed'],'true');
assert.equal(scope.hidden,false);
ins.click();
assert.deepEqual(visible,[incoming,live]);
outs.click();
assert.deepEqual(visible,[outgoing]);
search('张三');
assert.deepEqual(visible,[]);
assert.match(status.textContent,/暂无匹配/);
assert.deepEqual(counts(),['1','1','1','0']);
all.click();
assert.deepEqual(visible,[incoming]);
search('zhang',true);
view.renderCalls();
assert.deepEqual(visible,[incoming]);
search('李',true);
input.compositionend();
assert.deepEqual(visible,[]);
search('张',true);
input.compositionend();
assert.deepEqual(visible,[incoming]);
search('  ALiCE  ');
assert.deepEqual(visible,[incoming]);
name = '别名已更新';
view.renderCalls();
assert.deepEqual(visible,[]);
search('＋１ ５５５-０１００');
assert.deepEqual(visible,[incoming]);
search('<img onerror=alert(1)>');
assert.deepEqual(visible,[]);
search('0103');
const older = Object.freeze({kind:'in',number:'555-0103',missed:true,ended:true});
rows = Object.freeze([...rows,older]);
history.scrollTop = 30;
view.renderCalls();
assert.deepEqual(visible,[older]);
assert.equal(history.scrollTop,30);
reset.click();
assert.deepEqual(visible,rows);
assert.equal(history.scrollTop,0);
assert.equal(input.focused,true);

// The loaded array is authoritative. Selection, stale membership and
// unresolved deletion must not leave an invisible checkbox in the list.
outs.click();
search('0101');
records.modes.call = true;
view.renderCalls();
assert.deepEqual(visible,rows);
assert.ok([input,...types.children].every(node=>node.disabled));
assert.equal(input.value,'');
assert.equal(all.attrs['aria-pressed'],'true');
records.selected.call.add(incoming);
records.modes.call = false;
view.renderCalls();
search('0101');
input.compositionend();
assert.equal(input.value,'');
assert.deepEqual(visible,rows);
assert.match(status.textContent,/已选 1 条/);
records.selected.call.clear();
records.needsReview = ()=>true;
missed.click();
assert.deepEqual(visible,rows);
assert.match(status.textContent,/核对/);
records.needsReview = ()=>false;
view.renderCalls();
assert.ok([input,...types.children].every(node=>!node.disabled));
search('别名');
library.reset();
assert.ok(root.hidden && !input.value && !status.textContent);
rows = Object.freeze([]);
view.renderCalls();
assert.deepEqual(visible,[]);
assert.equal(root.hidden,true);
console.log('PASS call history direction, explicit missed flags, aliases, paging, selection scope, reset and timestamps');
