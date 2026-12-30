// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {webcrypto} from 'node:crypto';
import vm from 'node:vm';
import {bindDataRoaming} from '../crates/edge/src/web/data-roaming.js';
if(!globalThis.crypto)Object.defineProperty(globalThis,'crypto',{value:webcrypto});
const source=await readFile(new URL('../crates/edge/src/web/network.js',import.meta.url));
const {bytes,rate,policyInput,radioRows,NetworkPanel,isNetworkTestLink,servingFrequencies}=await import('data:text/javascript;base64,'+source.toString('base64'));
assert.equal(bytes(1e9),'1.00 GB');assert.equal(bytes(-1),'暂不可用');assert.match(rate(125000),/1.00 Mbps/);
assert.deepEqual(policyInput(true,'1.5','31'),{enabled:true,limit_bytes:1500000000,reset_day:31});
for(const values of [['',1],['NaN',1],['Infinity',1],[1,0],[1,32],[1,1.5],[100001,1]])assert.throws(()=>policyInput(true,...values));
const rows=radioRows({configured_bands:['eutran-1','eutran-3'],serving_cell:{}});assert.equal(rows.find(r=>r[0]==='当前驻留频段')[1],null);assert.equal(rows.find(r=>r[0]==='当前带宽')[1],'设备暂未提供');
class Element {constructor(){this.value='';this.checked=false;this.children=[];this.textContent='';}addEventListener(){}replaceChildren(...v){this.children=v;this.textContent='';}append(...v){this.children.push(...v);}get options(){return this.children;}getContext(){return null;}}
function setup(request){const map=new Map(),journals=new Map();const doc={hidden:false,getElementById:id=>{if(!map.has(id))map.set(id,new Element());return map.get(id);},createElement:()=>new Element()};return {panel:new NetworkPanel({document:doc,request,getToken:()=>true,getDevicePin:()=>'a'.repeat(64),loadPolicyJournal:async pin=>journals.get(pin)??null,savePolicyJournal:async(value,expected,pin,guard)=>{guard();assert.deepEqual(journals.get(pin)??{format:1,pending:null,receipts:[]},expected);journals.set(pin,structuredClone(value));},runTest:()=>{throw Error('must not run automatically');}}),doc,map};}
const turn=()=>new Promise(r=>setImmediate(r));
{
 let finish;const {panel,map}=setup(()=>new Promise(r=>{finish=r;}));panel.start();await turn();panel.stop();finish({available:true,devices:[{interface:'private-address'}]});await turn();assert.equal(map.get('network-devices').children.length,0);assert.equal(panel.sample,null);assert.equal(panel.running,false);
}
{
 const seen=[];let ack='';const sample={available:true,sample_unix_seconds:1,devices:[],policy:{enabled:false,limit_bytes:1e9,reset_day:1},usage:{},last_request_id:''};
 const {panel,doc}=setup(async c=>{seen.push(c);if(c.op==='set_network_policy')return {request_id:c.request_id,state:'pending',apn_activated:false};return {...sample,last_request_id:ack,policy_applied:true,boot_id:'11111111-1111-4111-8111-111111111111',...(ack?{policy:{enabled:true,limit_bytes:2e9,reset_day:15}}:{})};});panel.running=true;panel.sample=sample;
 doc.getElementById('network-limit-enabled').checked=true;doc.getElementById('network-limit-gb').value='2';doc.getElementById('network-reset-day').value='15';
 await panel.savePolicy();const id=panel.pending;assert.ok(id);await panel.savePolicy();assert.equal(seen.filter(c=>c.op==='set_network_policy').length,1);ack=id;await panel.refresh();assert.equal(panel.pending,null);panel.stop();
}
{
 let calls=0;const {panel,doc}=setup(async()=>{calls++;});doc.hidden=true;panel.start();await turn();assert.equal(calls,0);panel.stop();
}
assert.ok(!source.toString().includes('innerHTML'));
console.log('PASS: network units/input, radio unknowns, logout late-response isolation, pending-policy no-repeat, hidden-page no-poll, no automatic data tests');

// B-05/B-06: exercise the actual renderer with synthetic device DTOs.
const rowMap=rows=>Object.fromEntries(rows);
for(const input of [null,[],{serving_cell:null},{serving_cell:{channel_derived:{downlink_mhz:'1805',uplink_mhz:{}}}},
 {signal_percent:NaN,serving_cell:{rsrp:'-95',rsrq:Infinity,sinr:[],bandwidth_mhz:-1,earfcn:-1}}]){
 assert.doesNotThrow(()=>radioRows(input),'missing/malformed radio data must not crash the whole panel');
 const values=Object.values(rowMap(radioRows(input))).map(String).join(' ');
 assert.doesNotMatch(values,/NaN|Infinity|undefined|\[object Object\]/);
}
{
 const valid=rowMap(radioRows({operator:'<img src=x onerror=alert(1)>',registration:'future-state',signal_percent:0,signal_recent:true,
  access_technologies:['lte'],configured_bands:['eutran-1'],serving_cell:{cell_id:'00af',tracking_area_code:'0',physical_cell_id:'0',earfcn:0,rsrp:-95.5,rsrq:-10,sinr:0,
  channel_derived:{band:3,downlink_mhz:1815,uplink_mhz:1720}}}));
 assert.equal(valid['信号质量'],'0%');assert.match(valid['下行频率'],/1815.0 MHz（按信道计算）/);
 assert.equal(valid['RSRP'],'-95.5 dBm');assert.equal(valid['SINR'],'0.0 dB');
 assert.equal(valid['小区 ID'],'0x00af');assert.equal(valid['注册状态'],'future-state');
 assert.equal(rowMap(radioRows({signal_percent:101}))['信号质量'],null);
 assert.equal(rowMap(radioRows({available:false,signal_percent:90}))['信号质量'],null);
 const missingCell=rowMap(radioRows({available:true,signal_percent:0,serving_cell:{available:false,rsrp:-90,channel_derived:{band:3,downlink_mhz:1815}}}));
 assert.equal(missingCell['信号质量'],'上次读数 0%');
 for(const name of ['RSRP','下行频率','当前驻留频段'])assert.equal(missingCell[name],null);
 assert.equal(rowMap(radioRows({serving_cell:{bandwidth_mhz:-1}}))['当前带宽'],'设备暂未提供');
 assert.doesNotMatch(rate(Number.MAX_VALUE),/Infinity/);
 assert.equal(bytes(1024),'1.02 KB');assert.match(rate(0),/^0.00 Mbps/);
 for(const invalid of [NaN,Infinity,-Infinity,-1,null,'10',undefined]){
  assert.equal(bytes(invalid),'暂不可用');assert.equal(rate(invalid),'等待下一次采样');
 }
}
function dlValues(element){const result={};for(let i=0;i<element.children.length;i+=2)result[element.children[i].textContent]=element.children[i+1].textContent;return result;}
const displaySample=()=>({available:true,sample_unix_seconds:100,boot_id:'synthetic-boot',devices:[],cellular:{},
 policy:{enabled:false,limit_bytes:1e9,reset_day:1},usage:{uncertain:false,rx_bytes:100,tx_bytes:20,total_bytes:120,remaining_bytes:999999880}});
{
 const {panel,doc}=setup(async()=>displaySample());
 const s=displaySample();s.devices=[null,{}, {kind:'wifi',interface:'wlan0',state:'100 connected',ipv4:['192.0.2.1'],ipv6:['2001:db8::1'],dns_ipv4:['192.0.2.53'],dns_ipv6:'bad'},
  {kind:'cellular',interface:'wwan0',state:'disconnected',apn:'<svg onload=alert(1)>',dns_ipv4:{}}];
 assert.doesNotThrow(()=>panel.render(s));
 const articles=doc.getElementById('network-devices').children;
 assert.equal(articles.length,3);
 const wifi=dlValues(articles[1].children[1]);assert.equal(wifi.IPv4,'192.0.2.1');assert.equal(wifi.IPv6,'2001:db8::1');assert.equal(wifi.DNS,'192.0.2.53');
 assert.equal(dlValues(articles[2].children[1]).APN,'<svg onload=alert(1)>');
 assert.equal(doc.getElementById('network-interface').children.length,1);
 const uncertain={...displaySample(),usage:{uncertain:true,remaining_bytes:1e9}};panel.render(uncertain);
 assert.match(dlValues(doc.getElementById('network-month'))['剩余额度'],/不确定/);
 panel.render({...displaySample(),usage:{remaining_bytes:1e9},policy:null});
 const missing=dlValues(doc.getElementById('network-month'));
 assert.equal(missing['计量状态'],'暂不可用');assert.equal(missing['到量断开数据'],'暂不可用');
 assert.equal(missing['本月合计'],'暂不可用');assert.equal(missing['剩余额度'],'暂不可用');
 panel.stop();
}
{
 const {panel,doc}=setup(async()=>displaySample());
 const coords=[];const context={clearRect(){},beginPath(){},moveTo(x,y){coords.push([x,y]);},lineTo(x,y){coords.push([x,y]);},stroke(){}};
 const canvas=doc.getElementById('network-chart');canvas.width=720;canvas.height=120;canvas.getContext=()=>context;
 for(const bad of [undefined,null,NaN,Infinity,-1,'10'])panel.render({...displaySample(),rx_bytes_per_second:bad,tx_bytes_per_second:bad});
 assert.ok(panel.history.every(pair=>pair.every(n=>n===null)),'missing samples are chart gaps, not fabricated zero traffic');
 panel.render({...displaySample(),rx_bytes_per_second:125000,tx_bytes_per_second:0});
 assert.match(doc.getElementById('network-rates').textContent,/1.00 Mbps/);
 panel.render({...displaySample(),rx_bytes_per_second:Number.MAX_VALUE,tx_bytes_per_second:0});
 assert.ok(coords.flat().every(Number.isFinite));
 panel.stop();assert.equal(panel.history.length,0);
}
{
 let fail=false;const {panel,doc}=setup(async()=>{if(fail)throw Error('synthetic stale snapshot');return {...displaySample(),devices:[{kind:'wifi',interface:'wlan0',state:'100 connected',ipv4:['192.0.2.1'],dns_ipv4:['192.0.2.53']}],rx_bytes_per_second:10,tx_bytes_per_second:20};});
 panel.running=true;await panel.refresh();assert.ok(panel.history.length);assert.equal(doc.getElementById('network-interface').children.length,1);
 fail=true;await panel.refresh();assert.equal(panel.sample,null);assert.equal(panel.history.length,0);assert.equal(doc.getElementById('network-interface').children.length,0);
 assert.match(doc.getElementById('network-rates').textContent,/过期/);assert.equal(doc.getElementById('network-policy-save').disabled,true);panel.stop();
}
console.log('PASS: B-05/B-06 malformed/zero radio fields, finite rates, text-only DTO rendering, unknown quotas, chart gaps and stale-state cleanup');

{
 // A completed old test must not re-enable controls after logout.
 const {panel,doc}=setup(async()=>displaySample());let finish;
 panel.running=true;panel.sample=displaySample();doc.getElementById('network-interface').value='wlan0';
 panel.runTest=()=>new Promise(resolve=>finish=resolve);
 const old=panel.test('connectivity');assert.equal(doc.getElementById('network-test-connectivity').disabled,true);
 doc.getElementById('network-cellular-consent').checked=true;
 panel.stop();finish({ok:false,reason:'SYNTHETIC_OLD_TEST'});await old;
 assert.equal(doc.getElementById('network-test-connectivity').disabled,true,'late test completion must not enable logged-out controls');
 assert.equal(doc.getElementById('network-test-download').disabled,true);assert.equal(doc.getElementById('network-test-result').textContent,'');
 assert.equal(doc.getElementById('network-cellular-consent').checked,false,'logout clears the old session cellular-test consent');
}
{
 // Stop/start opens a new read slot. The old finally must not release it.
 const requests=[],{panel}=setup(()=>new Promise(resolve=>requests.push(resolve)));
 panel.running=true;const old=panel.refresh();assert.equal(requests.length,1);
 panel.stop();panel.start();assert.equal(requests.length,2,'new session must not wait for an old in-flight read');
 requests[0]({...displaySample(),boot_id:'old'});await old;
 assert.equal(panel.loading,true,'old read must not release the new session read slot');assert.equal(panel.sample,null);
 requests[1]({...displaySample(),boot_id:'new'});await turn();assert.equal(panel.sample.boot_id,'new');panel.stop();
}
{
 // An old network-test result must not release a newer test's busy state.
 const {panel,doc}=setup(async()=>displaySample()),tests=[];
 panel.runTest=()=>new Promise(resolve=>tests.push(resolve));
 panel.running=true;panel.sample=displaySample();doc.getElementById('network-interface').value='wlan0';const old=panel.test('connectivity');
 panel.stop();panel.start();await turn();doc.getElementById('network-interface').value='wlan0';
 const next=panel.test('connectivity');assert.equal(tests.length,2,'new session may start its own explicit test');
 tests[0]({ok:false,reason:'SYNTHETIC_OLD_TEST'});await old;
 assert.equal(panel.testing,true,'old completion must not release the new test');assert.equal(doc.getElementById('network-test-connectivity').disabled,true);
 assert.doesNotMatch(doc.getElementById('network-test-result').textContent,/SYNTHETIC_OLD_TEST/);
 tests[1]({ok:false,reason:'SYNTHETIC_CURRENT_TEST'});await next;
 assert.equal(panel.testing,false);assert.match(doc.getElementById('network-test-result').textContent,/SYNTHETIC_CURRENT_TEST/);panel.stop();
}
console.log('PASS: network logout/read/test epoch fences preserve disabled controls and new-session busy slots');

// GSM profile permission is independent of active data and network registration.
const profileVersion='a'.repeat(64),requestId='12345678-1234-4234-8234-123456789abc';
const profile={available:true,enabled:true,version:profileVersion};
function roamingFixture(respond){
 const nodes=new Map(),calls=[],timers=new Set();
 let clock=0;
 const $=id=>{
  if(!nodes.has(id))nodes.set(id,{open:false,setAttribute(k,v){this[k]=v;},
   addEventListener(k,fn){this['on'+k]=fn;},showModal(){this.open=true;},close(){this.open=false;this.onclose();}});
  return nodes.get(id);
 };
 const auth=async command=>{calls.push(command);return respond(command);};
 const panel=bindDataRoaming({$,auth,signedIn:()=>true,sessionEpoch:()=>1,run:fn=>fn(),login:async()=>{},
  delay:async()=>{},now:()=>clock,startTimer:tick=>{timers.add(tick);return tick;},stopTimer:tick=>timers.delete(tick)});
 const submit=$('data-roaming-submit');
 return {panel,calls,submit,timers,toggle:$('data-roaming-toggle'),login:$('data-roaming-login'),dialog:$('data-roaming-dialog'),
  status:$('data-roaming-state'),label:$('data-roaming-label'),
  advance(ms){clock+=ms;for(const tick of timers)tick();},
  async confirm(){
   let captured=false;
   $('data-roaming-form').onsubmit({submitter:submit,preventDefault(){captured=true;}});
   assert.equal(captured,true);
   await turn();
  }};
}
{
 let response=profile,finish;
 const r=roamingFixture(()=>response);
 await r.panel.read();
 assert.equal(r.label.textContent,'开启');
 assert.match(r.status.textContent,/配置允许漫游/);
 response=new Promise(resolve=>{finish=resolve;});
 const reading=r.panel.read();
 assert.equal(r.toggle.disabled,true);
 await r.toggle.onclick();
 assert.deepEqual(r.calls.map(c=>c.op),['data_roaming_status','data_roaming_status']);
 finish({available:false,reason:'SIM 状态暂不可用'});await reading;
 assert.equal(r.label.textContent,'不可用');
 assert.equal(r.toggle.disabled,true);
 assert.match(r.status.textContent,/SIM 状态暂不可用/);
 response={available:true,enabled:false,version:''};
 await r.panel.read();
 assert.equal(r.toggle.disabled,true);
}
{
 let denied=true;
 const r=roamingFixture(()=>{if(denied)throw {httpStatus:403};return profile;});
 await r.panel.read();await r.panel.poll();
 assert.equal(r.calls.length,1);
 assert.equal(r.login.hidden,false);
 denied=false;await r.login.onclick();
 assert.equal(r.login.hidden,true);
 assert.equal(r.toggle.disabled,false);
}
{
 let status=profile;
 const r=roamingFixture(c=>c.op==='set_data_roaming'?{state:'pending',request_id:requestId}:status);
 await r.panel.read();await r.toggle.onclick();
 assert.equal(r.toggle.disabled,true);
 assert.match(r.status.textContent,/待核对/);
 status={...profile,enabled:false,last_request_id:'other',applied:true};
 await r.panel.poll();
 assert.match(r.status.textContent,/待核对/);
 status.last_request_id=requestId;
 await r.panel.poll();
 assert.match(r.status.textContent,/配置禁止漫游/);
 assert.doesNotMatch(r.status.textContent,/待核对/);
 assert.deepEqual(r.calls.filter(c=>c.op!=='data_roaming_status'),[{op:'set_data_roaming',enabled:false,confirmation:null}]);
}
{
 const r=roamingFixture(c=>c.op==='prepare_data_roaming'?
  {version:'b'.repeat(64),confirmation:'a'.repeat(32)}:{...profile,enabled:false});
 await r.panel.read();await r.toggle.onclick();
 r.dialog.close();
 assert.equal(r.calls.length,1,'cancelling the first confirmation must not prepare an enable');
 await r.toggle.onclick();await r.confirm();
 assert.deepEqual(r.calls.map(c=>c.op),['data_roaming_status','prepare_data_roaming']);
 assert.equal(r.dialog.open,false);
 assert.match(r.status.textContent,/配置已变更/);
}
{
 const proof='a'.repeat(32);
 let status={...profile,enabled:false};
 const r=roamingFixture(command=>{
  if(command.op==='prepare_data_roaming')return {version:profileVersion,confirmation:proof,expires_in_seconds:60};
  if(command.op==='set_data_roaming'){
   assert.deepEqual(command,{op:'set_data_roaming',enabled:true,confirmation:proof});
   status={...profile,last_request_id:requestId,applied:true};
   return {state:'pending',request_id:requestId};
  }
  return status;
 });
 await r.panel.read();await r.toggle.onclick();
 assert.equal(r.toggle['aria-checked'],'false');
 assert.equal(r.submit.textContent,'继续');
 await r.confirm();
 assert.equal(r.submit.textContent,'确定（10 秒）');
 assert.equal(r.submit.disabled,true);
 assert.equal(r.toggle['aria-checked'],'false');
 r.advance(9999);
 assert.equal(r.submit.disabled,true);
 await r.confirm();
 assert.deepEqual(r.calls.map(c=>c.op),['data_roaming_status','prepare_data_roaming']);
 r.advance(1);
 assert.equal(r.submit.disabled,false);
 assert.equal(r.submit.textContent,'确定');
 assert.equal(r.calls.length,2,'waiting does not enable roaming');
 await r.confirm();
 assert.equal(r.calls.filter(c=>c.op==='set_data_roaming').length,1);
 assert.equal(r.toggle['aria-checked'],'true');
 assert.equal(r.dialog.open,false);
 assert.equal(r.timers.size,0);
}
{
 const r=roamingFixture(c=>c.op==='prepare_data_roaming'?
  {version:profileVersion,confirmation:'a'.repeat(32),expires_in_seconds:60}:{...profile,enabled:false});
 await r.panel.read();await r.toggle.onclick();await r.confirm();
 r.advance(5000);
 r.dialog.close();
 assert.equal(r.timers.size,0);
 await r.toggle.onclick();await r.confirm();
 r.advance(5000);
 assert.equal(r.submit.disabled,true,'a reopened dialog starts a new countdown');
 r.advance(55000);
 assert.equal(r.dialog.open,false);
 assert.match(r.status.textContent,/已过期/);
 assert.equal(r.calls.filter(c=>c.op==='set_data_roaming').length,0);
}
console.log('PASS: roaming permission, matching receipts, ten-second confirmation, cancellation and expiry');

// The same ordinary-data state must drive all four workspace indicators.
{
 const code=async file=>(await readFile(new URL('../crates/edge/src/web/'+file,import.meta.url),'utf8'))
   .replace(/^import .*;$/gm,'').replace(/^export /gm,'');
 const nodes=new Map(), noop=()=>{};
 const make=()=>Object.assign(new Element(),{dataset:{},classList:{toggle:noop},style:{setProperty:noop},setAttribute:noop,removeAttribute(k){delete this[k];},querySelector:get,querySelectorAll:()=>[]});
 function get(id){if(!nodes.has(id)) nodes.set(id,make());return nodes.get(id);}
 const document={getElementById:get,querySelector:get,querySelectorAll:()=>[],createElement:make};
 const run=async (file,result,globals={})=>new vm.Script(await code(file)+'\n'+result)
   .runInNewContext({document,clearTimeout,...globals});
 const {networkView,displayOwnNumber}=await run('console.js','({networkView,displayOwnNumber})');
 const renderNetworkLinks=await run('workspace/network-controls.js','renderNetworkLinks',{bytes});
 const {DeviceIntegration,TrafficSamples}=await run('workspace/integration.js','({DeviceIntegration,TrafficSamples})',
   {networkView,displayOwnNumber,isNetworkTestLink,servingFrequencies,renderNetworkLinks,location:{hostname:'example.invalid'},Option:Element});
 const ui=Object.assign(Object.create(DeviceIntegration.prototype),{networkPolicy:{observe:noop},updateNetworkTestControls:noop,
   traffic:new TrafficSamples(),phone:{render:noop},updateTestButtons:noop});
 {
   const original=Element.prototype.addEventListener;
   Element.prototype.addEventListener=function(type,handler){if(type==='click')this.click=handler;};
   const modal=get('simRecords'),nav=get('simRecordNav'),list=get('simRecordList');
   modal.showModal=()=>{modal.open=true;};modal.close=()=>{modal.open=false;};
   const requests=[];
   const panel=Object.assign(Object.create(DeviceIntegration.prototype),{real:true,line:{status:'ready',sim_records:true,line:7},
    viewEpoch:1,current:e=>e===1,renderSimCapacity:noop,refreshStatus:noop,api:{auth:async cmd=>{
     requests.push(cmd.request);
     if(cmd.request.action==='list')return {rows:[],storage:2};
     if(cmd.request.action==='delete_slot')return {ok:true};
     return {first:1,last:8,total:50,next:8,rows:[{index:2,number:'1234',part:'分段 1/2',text:'示例',revision:'a'.repeat(64)},{index:4,unsupported:true},{index:6,indexed:true,text:'示例',number:'1234'}]};
    }}});
   const click=async(node,label)=>{const el=node.children.find(e=>e.textContent===label);assert.ok(el,label);await el.click();await turn();};
   panel.openSimRecords(false);await turn();
   assert.match(list.children[0].textContent,/按槽位查看/);
   await click(nav,'按槽位查看');
   assert.equal(requests.at(-1).action,'slots');
   assert.match(list.children[0].children[1].textContent,/槽位 2 · 分段 1\/2/);
   assert.equal(list.children[1].children.length,1);
   assert.match(list.children[2].children.at(-1).textContent,/按整条删除/);
   await click(list.children[0].children.at(-1),'删除此槽位');
   assert.match(get('simRecordNote').textContent,/无法拼接/);
   assert.equal(requests.length,2);
   await click(nav,'确认删除槽位 2');
   assert.deepEqual(JSON.parse(JSON.stringify(requests[2])),{action:'delete_slot',index:2,revision:'a'.repeat(64)});
   assert.equal(requests[3].action,'slots');
   await click(nav,'返回短信列表');assert.equal(requests.at(-1).action,'list');
   panel.closeSimRecords();panel.openSimRecords(true);await turn();
   assert.ok(!nav.children.some(e=>e.textContent==='按槽位查看'));
   panel.closeSimRecords();Element.prototype.addEventListener=original;
 }
 const device={kind:'cellular',interface:'wwan0',state:'100 (connected)',ipv4:['192.0.2.3/24'],dns_ipv4:['192.0.2.53']};
 const reading={available:true,devices:[{...device,apn:'internet'}],rx_bytes_per_second:100,tx_bytes_per_second:25,
   cellular:{available:true,signal_recent:true,signal_percent:81,operator:'CHN-UNICOM',operator_code:'46001',registration:'home',
     access_technologies:['lte'],serving_cell:{earfcn:123,channel_derived:{band:3}}}};
 const render=(sample,basic)=>{ui.renderDeviceNetwork(sample,basic);ui.renderNetwork(sample,basic);};
 const check=(state,label,overview=label)=>{
   assert.equal(get('deviceTopbar').dataset.dataState,state);
   assert.equal(get('simData').textContent,label);
   assert.equal(get('cellularStatus').textContent,label);
   assert.equal(get('overviewCellState').textContent,overview);
 };
 ui.renderLine({status:'ready',line:1});
 ui.real=true;
 render({...reading,sms_storage:{used_slots:50,total_slots:50}});
 assert.equal(get('simCapacity').dataset.level,'full');
 assert.equal(get('simCapacityBar').value,50);
 render({...reading,sms_storage:null,sms_storage_pending:true});
 assert.equal(get('simCapacityBar').hidden,true);
 assert.equal(get('simCapacityCount').textContent,'—');
 assert.equal(get('simCapacityHint').textContent,'正在更新容量…');
 render({...reading,sms_storage:{used_slots:48,total_slots:50}});
 assert.equal(get('simCapacityBar').value,48);
 assert.equal(get('simCapacityCount').textContent,'48 / 50 个槽位');
 const stripped=ui.networkForLine.call({line:{status:'ready',radio:{operator_code:'other'}}},
   {...reading,sms_storage:{used_slots:46,total_slots:50}});
 assert.equal(stripped.sms_storage,null);
 render({...reading,sms_storage:{used_slots:51,total_slots:50}});
 assert.equal(get('simCapacityBar').hidden,true);
 assert.equal(get('simCapacityBar').value,undefined);
 ui.real=false;
 for(const apn of ['ims','IMS.mnc001.mcc460.gprs','emergency','carrier-volte','mms']){
   render({...reading,devices:[{...device,apn}]});
   check('off','未连接');
   assert.equal(get('simPercent').textContent,'81%');
   assert.equal(get('networkReceiveRate').textContent,'—');
   assert.equal(ui.networkTestLinks.length,0);
 }
 render({...reading,devices:[{...device,apn:'ims'},...reading.devices]});
 check('on','已连接');
 assert.equal(ui.networkTestLinks.length,1);
 assert.equal(get('simOperator').textContent,'中国联通');
 render({...reading,devices:[{...device,apn:'--'}]});
 check('unknown','状态未确认');
 render({...reading,mobile_data:{available:true,enabled:false}});
 check('off','未连接');
 render({available:false},{schema:1,cellular_enabled:false});
 check('off','未连接');
 render({...reading,sample_unix_seconds:25});
 ui.renderLine({status:'ready',line:2});
 render({...reading,sample_unix_seconds:25});
 check('unknown','状态未确认');
 assert.equal(get('simPercent').textContent,'—');
 render({...reading,sample_unix_seconds:30});
 check('on','已连接');
 assert.equal(get('simPercent').textContent,'81%');
 ui.renderLine({status:'ready',line:3,radio:{operator_code:'46000'}});
 assert.equal(get('simPercent').textContent,'—');
 assert.equal(get('networkReceiveRate').textContent,'—');
 render(reading);
 check('unknown','状态未确认');
 assert.equal(get('simBand').textContent,'—');
 const club = {status:'ready',line:3,radio:{operator_code:'46001',registration:'roaming',
   access_technologies:['lte'],signal_percent:76}};
 ui.renderLine(club);
 assert.equal(get('.gauge-number strong').textContent,'76');
 assert.equal(get('simRegistration').textContent,'漫游');
 assert.equal(get('topbarOperatorLabel').textContent,'漫游网络');
 assert.match(get('phoneLineState').textContent,/漫游中/);
 render({available:false},{schema:1,cellular_enabled:false});
 check('off','未连接');
 assert.equal(get('topbarDataState').textContent,'数据关闭');
 assert.match(get('overviewCellDetail').textContent,/中国联通.*漫游.*76%/);
 ui.renderLine({...club,radio:{...club.radio,signal_percent:62}});
 assert.equal(get('simPercent').textContent,'62%');
 assert.equal(get('.gauge-number strong').textContent,'62');
 assert.match(get('overviewCellDetail').textContent,/中国联通.*漫游.*信号 62%/);
 check('off','未连接');
 // A temporary loss of both samples must not erase a registered roaming line's last reading.
 const gap={...club,radio:{...club.radio,signal_percent:null}};
 const missing=()=>render({available:false},{schema:1,cellular_enabled:false});
 ui.renderLine(gap);
 assert.equal(get('simPercent').textContent,'上次读数 62%');
 assert.match(get('overviewCellDetail').textContent,/上次信号 62%/);
 missing();
 assert.equal(get('.gauge-number strong').textContent,'62');
 assert.equal(get('simQuality').textContent,'上次读数');
 assert.equal(get('.signal-card .gauge-value').style.strokeDasharray,'0 100');
 assert.match(get('overviewCellDetail').textContent,/上次信号 62%/);
 assert.equal(get('.signal-meta>div:nth-child(2) span').textContent,'漫游网络');
 const sampledAt=ui.lastSignalCache.at;
 render({...reading,sample_unix_seconds:40,cellular:{...reading.cellular,registration:'roaming',signal_percent:58,signal_recent:false}});
 missing();
 assert.equal(get('simPercent').textContent,'上次读数 58%');
 assert.equal(ui.lastSignalCache.at,sampledAt);
 ui.lastSignalCache.at-=61000;
 missing();
 assert.equal(get('simPercent').textContent,'—');
 // Line refreshes between diagnostics polls must not blank a still-current reading.
 const monitor={...reading,sample_unix_seconds:45,cellular:{...reading.cellular,
   registration:'roaming',signal_recent:true,signal_percent:82}};
 render(monitor);
 assert.equal(get('simPercent').textContent,'82%');
 ui.lastRadioAt-=5000;
 ui.lastSignalCache.at=ui.lastRadioAt;
 const observed=ui.lastSignalCache.at;
 ui.renderLine(gap);
 assert.match(get('overviewCellDetail').textContent,/4G FDD-LTE.*信号 82%/);
 assert.equal(get('simPercent').textContent,'82%');
 render({...monitor});
 assert.equal(ui.lastSignalCache.at,observed);
 ui.lastRadioAt-=11000;
 ui.renderLine(gap);
 assert.equal(get('simPercent').textContent,'上次读数 82%');
 render({...monitor});
 assert.equal(ui.lastSignalCache.at,observed);
 ui.lastSignalCache.at-=61000;
 ui.renderLine(gap);
 render({...monitor});
 assert.equal(get('.gauge-number strong').textContent,'—');
 assert.doesNotMatch(get('overviewCellDetail').textContent,/82%/);
 render({...monitor,sample_unix_seconds:50});
 assert.equal(get('simPercent').textContent,'82%');
 // Core omits the entire radio object when its sample ages out before
 // network_diagnostics does. A repeated monitor snapshot is not new data.
 const noRadio={status:'ready',line:3};
 const repeat=()=>render({...monitor,sample_unix_seconds:50});
 const firstSample=ui.lastSignalCache.at;
 ui.renderLine(noRadio);
 assert.equal(get('simPercent').textContent,'82%');
 repeat();
 assert.equal(get('.signal-card .gauge-value').style.strokeDasharray,'82 100');
 assert.equal(ui.lastSignalCache.at,firstSample);
 ui.lastRadioAt-=16000;
 repeat();
 assert.equal(get('simPercent').textContent,'上次读数 82%');
 assert.equal(get('simOperator').textContent,'中国联通');
 assert.match(get('phoneLineState').textContent,/漫游中.*可能收费/);
 assert.match(get('overviewCellDetail').textContent,/漫游.*上次信号 82%/);
 assert.equal(get('.signal-card .gauge-value').style.strokeDasharray,'0 100');
 assert.equal(ui.lastSignalCache.at,firstSample);
 check('on','已连接');
 ui.lastSignalCache.at-=61000;
 repeat();
 assert.equal(get('simPercent').textContent,'—');
 assert.equal(get('topbarOperator').textContent,'未知');
 assert.doesNotMatch(get('phoneLineState').textContent,/漫游/);
 ui.renderLine(club);
 ui.renderLine({...gap,radio:{...gap.radio,registration:'home'}});
 assert.equal(get('simPercent').textContent,'—');
 ui.renderLine(noRadio);
 repeat();
 assert.doesNotMatch(get('phoneLineState').textContent,/漫游/);
 assert.equal(get('simPercent').textContent,'—');
 // A fresh monitor-only reading can anchor the next gap. Never carry it
 // across a denied registration, missing identity or a different carrier.
 let stamp=50;
 for(const change of [{registration:'denied'},{registration:null},{operator_code:null},{operator_code:'46000'}]){
   const next={...monitor,sample_unix_seconds:++stamp,mobile_data:{available:true,enabled:false}};
   render(next);
   assert.equal(get('simPercent').textContent,'82%');
   ui.renderLine(noRadio);
   assert.equal(get('simPercent').textContent,'82%');
   check('off','未连接');
   render({...next,cellular:{...next.cellular,...change}});
   assert.equal(get('simPercent').textContent,'—');
   assert.doesNotMatch(get('phoneLineState').textContent,/漫游/);
   assert.equal(ui.lastSignalCache,null);
   check('off','未连接');
 }
 ui.renderLine(gap);
 ui.renderLine({...gap,radio:{...gap.radio,registration:'searching'}});
 assert.equal(get('simPercent').textContent,'—');
 assert.doesNotMatch(get('overviewCellDetail').textContent,/漫游|82%/);
 render({...monitor,sample_unix_seconds:56});
 assert.equal(get('simPercent').textContent,'—');
 ui.renderLine(gap);
 const previous={...monitor,sample_unix_seconds:57,cellular:{...monitor.cellular,signal_recent:false}};
 render(previous);
 render({...previous});
 assert.equal(get('simPercent').textContent,'上次读数 82%');
 assert.equal(ui.lastSignalCache,null);
 missing();
 for(const change of [{operator_code:'46000'},{registration:'searching'},{registration:'denied'}]){
   ui.renderLine(club);
   ui.renderLine({...gap,radio:{...gap.radio,...change}});
   missing();
   assert.equal(get('simPercent').textContent,'—');
 }
 ui.renderLine({...club,radio:{...club.radio,registration:'searching'}});
 ui.renderLine(gap);
 missing();
 assert.equal(get('simPercent').textContent,'—');
 ui.renderLine({...club,radio:{...club.radio,signal_percent:0}});
 ui.renderLine(gap);
 missing();
 assert.equal(get('simPercent').textContent,'上次读数 0%');
 ui.renderLine(club);
 assert.equal(get('simPercent').textContent,'76%');
 ui.renderLine({...club,line:4,radio:{operator_code:'46001',access_technologies:['lte']}});
 assert.equal(get('simPercent').textContent,'—');
 assert.equal(get('simRegistration').textContent,'—');
 assert.equal(get('topbarOperatorLabel').textContent,'运营商');
 assert.equal(get('phoneLineState').textContent,'驻网待确认');
 ui.renderLine({...gap,line:4,sim_tag:'a'});
 render({...monitor,sample_unix_seconds:58});
 ui.renderLine({...gap,line:4,sim_tag:'b'});
 assert.equal(get('simPercent').textContent,'—');
 render({...monitor,sample_unix_seconds:58});
 assert.equal(get('simPercent').textContent,'—');
 render({...monitor,sample_unix_seconds:60});
 assert.equal(get('simPercent').textContent,'82%');
 for(const [status,label] of [['absent','未检测到 SIM'],['locked','SIM 已锁定'],['unavailable','状态未确认']]){
   ui.renderLine({status,line:4});
   assert.equal(get('.gauge-number strong').textContent,'—');
   assert.doesNotMatch(get('overviewCellDetail').textContent,/漫游|82%/);
   render({...reading,mobile_data:{available:true,enabled:true}});
   const unknown=status==='unavailable';
   check(unknown?'unknown':'off',unknown?'状态未确认':'未连接',label);
   for(const id of ['simOperator','simPercent','simRegistration','simBand','simEarfcn','.gauge-number strong','networkReceiveRate']){
     assert.equal(get(id).textContent,'—',id);
   }
   assert.equal(ui.networkTestLinks.length,0);
 }
 // A strong radio reading is not proof of network registration.
 ui.renderLine({...club,line:5});
 render({...monitor,sample_unix_seconds:66});
 assert.equal(get('overviewRegistration').textContent,'漫游');
 assert.equal(get('simBand').textContent,'Band 3');
 const wifiHistory=ui.traffic.wifi.length;
 ui.renderLine({...club,line:5,radio:{...club.radio,registration:'denied'}});
 assert.equal(ui.traffic.wifi.length,wifiHistory);
 assert.equal(get('overviewQuality').textContent,'优秀');
 assert.equal(get('overviewRegistration').textContent,'注册被拒绝');
 assert.equal(get('phoneLineState').textContent,'注册被拒绝');
 assert.equal(get('healthSim').textContent,'注册被拒绝');
 assert.equal(get('simBand').textContent,'—');
 assert.equal(get('simData').textContent,'状态未确认');
 assert.equal(get('deviceTopbar').dataset.dataState,'unknown');
 assert.equal(ui.networkTestLinks.length,0);
 ui.renderLine({...noRadio,line:5});
 render({...monitor,sample_unix_seconds:66});
 assert.equal(get('simPercent').textContent,'—','same monitor snapshot must not resurrect lost registration');
 assert.doesNotMatch(get('phoneLineState').textContent,/漫游/);
 ui.renderLine({...gap,line:5,radio:{...gap.radio,registration:'roaming-sms-only'}});
 assert.equal(get('overviewRegistration').textContent,'仅短信漫游');
 assert.equal(get('healthSim').textContent,'仅短信漫游');
 assert.equal(get('phoneLineState').textContent,'仅短信漫游');
 assert.match(get('overviewCellDetail').textContent,/仅短信漫游/);
 render({...monitor,sample_unix_seconds:67,cellular:{...monitor.cellular,registration:'roaming-sms-only'}});
 assert.equal(get('simPercent').textContent,'82%');
 ui.renderLine({...gap,line:5,radio:{...gap.radio,registration:'roaming-sms-only',operator_code:'46000'}});
 assert.equal(get('simBand').textContent,'—');
 assert.equal(get('simPercent').textContent,'—');
 ui.renderLine({status:'locked',line:5});
 assert.equal(get('overviewRegistration').textContent,'SIM 已锁定');
 assert.equal(get('healthSim').textContent,'SIM 已锁定');
 ui.renderLine({...club,line:6});
 render({...reading,sample_unix_seconds:70,cellular:null,mobile_data:{available:true,enabled:true}});
 check('on','已连接');
 ui.renderLine({...gap,line:6,radio:{registration:'searching'}});
 assert.equal(get('healthSim').textContent,'搜索中');
 assert.equal(get('overviewRegistration').textContent,'搜索中');
 check('unknown','状态未确认');
 assert.equal(ui.network.mobile_data,null);
 assert.equal(ui.networkTestLinks.length,0);
 // A monitor-only previous reading must survive the intervening line poll.
 const alone={status:'ready',line:7};
 const old={...monitor,boot_id:'boot-a',sample_unix_seconds:100,
   cellular:{...monitor.cellular,signal_recent:false,signal_percent:78},
   usage:{total_bytes:42},mobile_data:{available:true,enabled:true}};
 ui.renderLine(alone);
 render(old);
 ui.renderLine(alone);
 assert.equal(get('simPercent').textContent,'上次读数 78%');
 assert.match(get('phoneLineState').textContent,/漫游/);
 assert.equal(ui.lastSignalCache,null);
 ui.lastRadioAt-=61000;
 render(old);
 assert.equal(get('simPercent').textContent,'—');
 render({...old,sample_unix_seconds:101});
 assert.equal(get('simPercent').textContent,'上次读数 78%');
 render({available:false});
 ui.renderLine({...alone,line:8});
 render({...old,sample_unix_seconds:101});
 check('unknown','状态未确认');
 assert.equal(ui.network.usage,null);
 assert.equal(ui.network.mobile_data,null);
 assert.equal(get('simPercent').textContent,'—');
 render(old);
 assert.equal(ui.network.usage,null);
 ui.renderLine({...alone,line:9});
 render({...old,sample_unix_seconds:101});
 assert.equal(ui.network.usage,null,'a late response cannot move the SIM boundary backwards');
 ui.renderLine({...alone,line:8});
 const reboot={...old,boot_id:'boot-b',sample_unix_seconds:101,
   cellular:{...old.cellular,signal_recent:null}};
 render(reboot);
 assert.equal(ui.lastSignalCache,null);
 assert.equal(get('simPercent').textContent,'上次读数 78%');
 ui.renderLine({...alone,line:8,radio:{operator_code:'46001',registration:'roaming'}});
 render({...reading,sample_unix_seconds:105,cellular:{...reading.cellular,signal_recent:true,signal_percent:96}});
 assert.equal(get('simPercent').textContent,'—');
 assert.equal(ui.lastSignalCache,null);
 render({...monitor,sample_unix_seconds:110,usage:{total_bytes:5000}});
 assert.notEqual(get('.metric-bottom strong').textContent,'—');
 ui.renderLine({...alone,line:9});
 assert.equal(get('.metric-bottom strong').textContent,'—');
 assert.equal(get('simBand').textContent,'—');
 assert.equal(get('simPercent').textContent,'—');

 // Older monitors omit signal_recent. The per-poll serving LTE measurement
 // is independent of the modem's expiring generic SignalQuality property.
 let tick=200;
 for(const registration of ['home','roaming']){
   const line={status:'ready',line:++tick,radio:{registration,operator_code:'46001',signal_percent:84}};
   const silent={...line,radio:{...line.radio,signal_percent:null}};
   const cell={available:true,operator_code:'46001',technology:'lte',rsrp:-95};
   const sample=(serving_cell,age=2)=>({...reading,boot_id:'boot-c',sample_unix_seconds:++tick,
     sample_age_seconds:age,cellular:{...reading.cellular,registration,serving_cell,signal_recent:undefined}});
   ui.renderLine(line);
   const frame=sample(cell);
   render(frame);
   const anchor=ui.lastSignalCache.at;
   for(const polled of [silent,{status:'ready',line:line.line},line,silent]){
     ui.renderLine(polled);
     render({...frame});
     assert.equal(get('overviewQuality').textContent,'优秀');
     assert.equal(get('simPercent').textContent,'75%');
     assert.equal(get('.signal-card .gauge-value').style.strokeDasharray,'75 100');
     assert.equal(ui.lastSignalCache.at,anchor);
   }
   render({...frame,sample_age_seconds:19});
   assert.equal(get('simPercent').textContent,'上次读数 75%');
   render(frame);
   ui.renderLine(silent);
   assert.equal(get('simPercent').textContent,'上次读数 75%');
   render({...frame,sample_age_seconds:20});
   assert.equal(get('simPercent').textContent,'上次读数 75%');
   render(sample(cell,25));
   assert.equal(get('simPercent').textContent,'上次读数 81%');
   for(const invalid of [{operator_code:'46000'},{available:false},{technology:'umts'},
     {rsrp:null},{rsrp:0},{rsrp:-999},{rsrp:'-95'},{rsrp:NaN}]){
     render(sample({...cell,...invalid}));
     assert.equal(get('simPercent').textContent,'上次读数 81%');
   }
   const updated=sample({...cell,rsrp:-92});
   updated.cellular.signal_recent=false;
   render(updated);
   assert.equal(get('simPercent').textContent,'80%');
   ui.renderLine({...silent,radio:{...silent.radio,registration:'denied'}});
   assert.equal(get('simPercent').textContent,'—');
 }

}
console.log('PASS: workspace ordinary data excludes IMS, stale radio values and SIM transitions clear across panels');
