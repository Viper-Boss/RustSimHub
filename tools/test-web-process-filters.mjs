// SPDX-License-Identifier: AGPL-3.0-only
// Production process methods and shared labels, synthetic responses only.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';

const web = new URL('../crates/edge/src/web/',import.meta.url);
const labels = await readFile(new URL('console.js',web));
const {PROCESS_NOTES,PROCESS_STATES} = await import('data:text/javascript;base64,'+labels.toString('base64'));
const source = await readFile(new URL('workspace/integration.js',web),'utf8');
const table = {}, elements = new Map();
const node = () => ({
  value:'', textContent:'', children:[], dataset:{}, checked:false,
  append(child) { this.children.push(child); },
  replaceChildren(...items) { this.children = items; },
  closest:() => table
});
function get(id) {
  if (!elements.has(id)) elements.set(id,node());
  return elements.get(id);
}
const document = {getElementById:get,createElement:node};
const Controller = vm.runInNewContext(source.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+'\nDeviceIntegration;',
  {document,PROCESS_NOTES,PROCESS_STATES});
let reads = 0, response;
const ui = Object.assign(Object.create(Controller.prototype),{
  activePage:'processes',real:true,viewEpoch:1,requireLogin() {},
  api:{auth:async ({op}) => {
    assert.equal(op,'process_list');
    reads++;
    if (response instanceof Error) throw response;
    return response;
  }}
});
const rows = () => get('processRows').children.map(tr => tr.children);
const pids = () => rows().map(cells=>Number(cells[0].textContent));
const state = () => get('processState').textContent;
function filter(query,hide=false,sort='memory') {
  get('processFilter').value=query;
  get('processHideSleeping').checked=hide;
  get('processSort').value=sort;
  ui.renderProcesses();
}
const row = (pid,name,state,resident_bytes) => ({pid,name,state,resident_bytes});
response = {processes:[
  row(31,'rustsimhub-edge','S',4096),row(9,'NetworkManager','R',4096),
  row(17,'worker10','t',0),row(6,'worker2','X',null),row(42,'worker1','D',1.5),
  null,row(3,'  ','S',1),row(0,'bad','S',2)
],truncated:true};
get('processSort').value='memory';
await ui.readProcesses();
assert.deepEqual(pids(),[9,31,17,6,42]);
assert.match(state(),/跳过 3 条无效记录.*已截断/);
assert.equal(rows()[2][3].textContent,'0 B');
assert.equal(rows()[4][3].textContent,'—');
assert.equal(rows()[2][2].textContent,'调试暂停');
assert.equal(rows()[3][2].textContent,'退出');
assert.equal(rows()[4][2].textContent,'等待 I/O');
filter(' hTTps ');
assert.deepEqual(pids(),[31]);
assert.match(rows()[0][1].children[0].textContent,/网页控制台/);
filter('网页控制台',true);
assert.equal(table.hidden,true);
assert.match(state(),/已隐藏 1 个休眠进程.*取消勾选.*已截断/);
assert.doesNotMatch(state(),/无匹配/);
filter('31');
assert.deepEqual(pids(),[31]);
filter('WORKER',true,'name');
assert.deepEqual(pids(),[42,6,17]);
filter('',true,'pid');
assert.deepEqual(pids(),[6,9,17,42]);
assert.match(state(),/显示 4 个进程.*已隐藏 1 个休眠进程/);
filter('missing');
assert.match(state(),/已返回的 5 个进程中无匹配/);
assert.equal(reads,1);
response={processes:[]};
await ui.readProcesses();
assert.match(state(),/当前没有可显示的进程/);
assert.doesNotMatch(state(),/无匹配|截断|跳过/);
response=Object.assign(Error('denied'),{coreCode:'denied'});
await ui.readProcesses();
filter('');
assert.equal(state(),'仅所有者可以查看进程');
assert.equal(table.hidden,true);
assert.equal(get('processRefresh').disabled,false);
response={processes:[row(5,'rustsimhub-usag','S',null)]};
await ui.readProcesses();
filter('nkn');
assert.deepEqual(pids(),[5]);
assert.equal(table.hidden,false);
response = {processes:Array.from({length:51},(_,index) => row(index+1, `worker${index+1}`,'R',index))};
filter('',false,'pid');
await ui.readProcesses();
assert.deepEqual(pids(),Array.from({length:24},(_,index) => index+1));
assert.equal(get('processPager').hidden,false);
assert.equal(get('processPrevious').disabled,true);
assert.equal(get('processNext').disabled,false);
ui.renderProcesses(2);
assert.deepEqual(pids(),Array.from({length:24},(_,index) => index+25));
assert.equal(get('processPageLabel').textContent,'第 2 / 3 页');
assert.match(state(),/显示第 25–48 项，共 51 个进程/);
ui.renderProcesses(3);
assert.deepEqual(pids(),[49,50,51]);
assert.equal(get('processNext').disabled,true);
get('processFilter').value='worker5';
ui.renderProcesses(1);
assert.deepEqual(pids(),[5,50,51]);
assert.equal(get('processPager').hidden,true);
assert.equal(ui.processPage,1);
get('processFilter').value='';
ui.renderProcesses(3);
await ui.readProcesses();
assert.deepEqual(pids(),Array.from({length:24},(_,index) => index+1));
console.log('PASS process descriptions, sleeping filters, natural sorting, invalid rows, truncation, owner-only failures recovery and pagination');
