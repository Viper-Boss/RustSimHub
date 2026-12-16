// SPDX-License-Identifier: AGPL-3.0-only
// Real paging and workspace rendering, with a synthetic device and DOM.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';

const web=new URL('../crates/edge/src/web/',import.meta.url);
const moduleBytes=await readFile(new URL('event-sync.js',web));
const {EventSync}=await import('data:text/javascript;base64,'+moduleBytes.toString('base64'));
const source=await readFile(new URL('workspace/integration.js',web),'utf8');
const nodes=new Map();
const node=()=>({value:'',textContent:'',children:[],append(item){this.children.push(item);},
 replaceChildren(...items){this.children=items;}});
function get(id){
 if(!nodes.has(id))nodes.set(id,node());
 return nodes.get(id);
}
const document={getElementById:get,createElement:node};
const Controller=vm.runInNewContext(source.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+'\nDeviceIntegration;',
 {document,confirm:()=>false,localStorage:{setItem(){throw Error('storage unavailable');}}});
const ui=Object.assign(Object.create(Controller.prototype),{
 real:true,viewEpoch:1,activePage:'events',deviceEvents:{sms:[],calls:[]},deviceEventFailures:{},
 refreshStatus:async()=>{},refreshLists:async()=>{}
});
const calls=[];
let request;
ui.eventSync=new EventSync({
 request:command=>{calls.push(command);return request(command);},
 reload:{sms:batch=>ui.appendDeviceEvents('sms',batch),calls:batch=>ui.appendDeviceEvents('calls',batch)}
});
const page=(after,kinds=[])=>{
 const start=BigInt(after?.seq??'0');
 return {events:kinds.map((kind,i)=>({seq:String(start+BigInt(i+1)),kind})),
  cursor:{db_epoch:'fixture',seq:String(start+BigInt(kinds.length))}};
};
const state=()=>get('eventSyncState').textContent;
const sms=get('smsDeviceEvents'),voice=get('callsDeviceEvents');
const filter=value=>{get('deviceEventFilter').value=value;ui.renderDeviceEvents();};
request=({op,after})=>{
 if(op==='inbox_events')throw Object.assign(Error('denied'),{coreCode:'denied'});
 return page(after,['observed']);
};
await ui.refreshAll();
assert.deepEqual(calls.map(c=>c.op),['inbox_events','call_events']);
assert.equal(ui.eventSync.cursors.sms,null);assert.equal(ui.eventSync.cursors.calls.seq,'1');
assert.match(state(),/1 条通话事件/);assert.doesNotMatch(state(),/已读到当前末尾/);
assert.match(state(),/核对权限/);
assert.equal(voice.children[0].textContent,'发现通话');
assert.match(get('smsDeviceEventsEmpty').textContent,/读取失败/);
request=({op,after})=>op==='call_events'?page(after):page(after,['line_changed','sms_received','line_status']);
await ui.readDeviceEvents();
assert.equal(calls[2].after,null);assert.equal(calls[3].after.seq,'1');
assert.match(state(),/1 条短信事件、2 条线路事件、0 条通话事件。已读到当前末尾/);
assert.deepEqual(sms.children.map(row=>row.textContent),['线路状态变化','收到短信','SIM 线路变更']);
filter(' 线路 ');assert.equal(sms.children.length,2);assert.equal(voice.hidden,true);
assert.match(get('callsDeviceEventsEmpty').textContent,/无匹配/);
filter('SMS_RECEIVED');assert.equal(sms.children.length,1);
filter('#1');assert.equal(voice.children.length,1);assert.equal(sms.children.length,1);
filter('2');assert.equal(sms.children[0].textContent,'收到短信');
assert.equal(calls.length,4);
filter('');
request=({op,after})=>{
 if(op==='call_events')throw Error('offline');
 return page(after,Array(32).fill('sms_received'));
};
await ui.readDeviceEvents();
assert.equal(sms.children.length,256);assert.equal(sms.children[0].children[0].textContent,'#259');
assert.equal(sms.children.at(-1).children[0].textContent,'#4');
assert.match(state(),/可继续读取下一批/);assert.equal(ui.eventSync.cursors.calls.seq,'1');
assert.doesNotMatch(state(),/核对权限/);
assert.match(get('callsDeviceEventsEmpty').textContent,/上次读取/);
assert.equal(get('eventsRefresh').disabled,false);
request=({op,after})=>op==='inbox_events'?page(after,['sms_restored']):page(after,['changed']);
await ui.readDeviceEvents();
assert.equal(voice.children.length,2);assert.equal(get('callsDeviceEventsEmpty').hidden,true);
assert.equal(sms.children.length,256);assert.equal(sms.children[0].children[0].textContent,'#260');
let release;
request=()=>new Promise(resolve=>{release=resolve;});
const old=ui.readDeviceEvents();ui.eventSync.cancel();
let finish;
request=({op,after})=>op==='inbox_events'?new Promise(resolve=>{finish=resolve;}):page(after);
const fresh=ui.readDeviceEvents();
release(page({seq:'260'},['sms_deleted']));await old;
assert.equal(get('eventsRefresh').disabled,true);
assert.equal(ui.eventSync.cursors.sms.seq,'260');
finish(page({seq:'260'},['sms_received']));await fresh;
assert.equal(sms.children[0].textContent,'收到短信');
assert.equal(ui.eventSync.cursors.sms.seq,'261');
assert.equal(get('eventsRefresh').disabled,false);
ui.logLimit=20;ui.events=[{},{}];
get('sessionLogLimit').valueAsNumber=1;ui.saveLogLimit();
assert.equal(get('sessionLogLimit').value,'20');assert.equal(ui.events.length,2);
get('sessionLogLimit').valueAsNumber=30;assert.throws(()=>ui.saveLogLimit(),/原日志已保留/);
assert.equal(ui.logLimit,20);assert.equal(ui.events.length,2);
console.log('PASS separate event permissions, line/SMS counts, local filtering, paging, stale views and log limit recovery');
