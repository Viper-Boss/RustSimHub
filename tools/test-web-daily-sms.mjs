// SPDX-License-Identifier: AGPL-3.0-only
import {installAppImports,appVmSource,assertNknAssembly} from './fixtures/web3-web/app-imports.mjs';
import { NasBridgePanel, pendingInput as nasPendingInput, receiptInput as nasReceiptInput } from '../crates/edge/src/web/nas-bridge.js';
// Execute the production app and formatter, with synthetic IPC/IndexedDB only.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import {webcrypto} from 'node:crypto';
const forwardingModule=await readFile(new URL('../crates/edge/src/web/forwarding.js',import.meta.url));
const {ForwardingPanel,ForwardingQuickTest,ForwardingHistory,historyPendingInput,pendingInput:forwardingPendingInput}=await import('data:text/javascript;base64,'+forwardingModule.toString('base64'));
const app=await readFile(new URL('../crates/edge/src/web/app.js',import.meta.url),'utf8');
const bytes=await readFile(new URL('../crates/edge/src/web/sms-management.js',import.meta.url));
const consoleSource=await readFile(new URL('../crates/edge/src/web/console.js',import.meta.url));
const {smsTime,otpOf}=await import('data:text/javascript;base64,'+consoleSource.toString('base64'));
const {SmsManager,smsListText,smsDetailText,smsBodyText}=await import('data:text/javascript;base64,'+bytes.toString('base64'));
globalThis.confirm=()=>{throw Error('Unexpected confirmation outside the SMS fixture');};
const id='00000000-0000-4000-8000-000000000001',other='00000000-0000-4000-8000-000000000002';
const turn=()=>new Promise(r=>setImmediate(r));
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return {promise,resolve,reject};};
class Element {
 constructor(){this.value='';this.textContent='';this.children=[];this.attributes=new Map();this.disabled=false;this.hidden=false;}
 setAttribute(name,value){this.attributes.set(name,String(value));}
 removeAttribute(name){this.attributes.delete(name);}
 set innerHTML(_){throw Error('Message data must never be parsed as HTML');}
 append(...values){this.children.push(...values);}replaceChildren(...values){this.children=values;this.textContent='';}addEventListener(){}
}
function fixture({respond,onPut,consent=true}={}){
 const elements=new Map(),sent=[],saved=new Map(),confirmations=[];
 const $=name=>{if(!elements.has(name))elements.set(name,new Element());return elements.get(name);};
 const document={hidden:false,getElementById:$,createElement:()=>new Element(),querySelectorAll:()=>[],addEventListener(){}};
 let state='submitted';
 const context={URLSearchParams,location:new URL('https://fixture.invalid/classic'),OperationReceipt:class{update(){}reset(){}},DiagnosticPanel:class{update(){}reset(){}},ConfigurationState:class{reset(){}},UsageStatsPanel:class{reset(){}},TestCenter:class{update(){}reset(){}},ForwardingPanel,ForwardingQuickTest,ForwardingHistory,historyPendingInput,forwardingPendingInput,document,crypto:webcrypto,TextEncoder,AbortController,AbortSignal,setTimeout,clearTimeout,setInterval(){},addEventListener(){},
  indexedDB:{open:()=>({})},SmsManager,smsListText,smsDetailText,DailyPhone:class{constructor(){this.managing=false;this.working=false;}reset(){}start(){}},NasBridgePanel,nasPendingInput,nasReceiptInput,ClientsPanel:class{reset(){}},SessionKeeper:class{start(){}reset(){}async ensure(){}},
  AudioLink:class{constructor(){this.state='closed';}async stop(){}},
  ConfigurationIndicator:class{async set(){}},CallTest:class{async stop(){}},ConsoleDashboard:class{reset(){}go(){}async signedIn(){}network(){}},NetworkPanel:class{start(){}stop(){}},EventSync:class{reset(){}},
  confirm:text=>{confirmations.push(text);return consent;},
  fetch:async(_url,options)=>{const body=JSON.parse(options.body),c=body.command;sent.push(c);const result=respond?await respond(c):c.op==='line_status'?{status:'ready',line:7}:c.op==='prepare_sms'?{id,state:'prepared'}:{id,state};return {ok:true,json:async()=>({protocol:2,id:body.id,result})};},
 };
 installAppImports(context);
 vm.runInNewContext(appVmSource(app)+'\nglobalThis.fixture={dailySendSms,submit,query,closeSms,inboxPage,act,showPending,loginAs:()=>{token="synthetic-session";},setDb:value=>{db=value;},setPending:value=>{pending=value;showPending();},pending:()=>pending,logout:()=>$("logout").onclick()};',context);
 assertNknAssembly(context);
 context.fixture.setDb({transaction(){
  const tx={};tx.objectStore=()=>({get:key=>{const request={};queueMicrotask(()=>{request.result=saved.get(key);request.onsuccess?.();});return request;},put:(value,key)=>{
   const snapshot=structuredClone(value);const completion=onPut?.(key,snapshot);queueMicrotask(async()=>{try{await completion;saved.set(key,snapshot);tx.oncomplete?.();}catch{tx.onerror?.();}});
  }});return tx;
 }});
 context.fixture.loginAs();$('recipient').value='12025550123';$('text').value='合成测试 <img src=x> 🙂';
 return {...context.fixture,$,sent,saved,confirmations,setState:value=>{state=value;}};
}
{
 const f=fixture();await f.$('send-sms').onclick();
 assert.deepEqual(f.sent.map(c=>c.op),['line_status','prepare_sms','submit_sms','sms_operation']);
 assert.equal(f.confirmations.length,1);assert.match(f.confirmations[0],/12025550123/);
 assert.equal(f.saved.get('pending').submit_started,true);assert.equal(f.pending().state,'submitted');
 assert.match(f.$('sms-send-state').textContent,/已提交/);assert.equal(f.$('send-sms').disabled,true);
 await f.$('sms-close').onclick();assert.equal(f.pending(),null);assert.equal(f.$('text').value,'');assert.equal(f.$('recipient').value,'');assert.equal(f.saved.get('sms-operation-receipts')[0].id,id);
 assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,1);
}
{
 const gate=deferred();const f=fixture({respond:async c=>c.op==='line_status'?gate.promise:c.op==='prepare_sms'?{id,state:'prepared'}:{id,state:'submitted'}});
 const first=f.$('send-sms').onclick();await turn();await f.$('send-sms').onclick();assert.equal(f.confirmations.length,1);
 gate.resolve({status:'ready',line:7});await first;assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,1);
}
{
 const f=fixture({consent:false});await f.dailySendSms();assert.equal(f.sent.length,0);assert.equal(f.pending(),null);
}
for(const text of ['', '\0', '🙂'.repeat(1025)]){
 const f=fixture();f.$('text').value=text;await assert.rejects(f.dailySendSms(),/字节/);assert.equal(f.sent.length,0);assert.equal(f.confirmations.length,0);
}
{
 const f=fixture({respond:async c=>c.op==='line_status'?{status:'ready',line:7}:{id:'-'.repeat(36),state:'prepared'}});
 await assert.rejects(f.dailySendSms(),/准备结果/);assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,0);assert.equal(f.pending(),null);
}
for(const stage of ['draft','marker']){
 const f=fixture({onPut:(key,value)=>{if(key==='pending'&&value.submit_started===(stage==='marker'))throw Error('synthetic storage failure');}});
 await assert.rejects(f.dailySendSms(),/storage/);assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,0);
}
{
 const f=fixture({respond:async c=>{if(c.op==='line_status')return {status:'ready',line:7};if(c.op==='prepare_sms')return {id,state:'prepared'};throw Error('synthetic submit timeout');}});
 await assert.rejects(f.dailySendSms(),/timeout/);assert.equal(f.pending().submit_started,true);
 await assert.rejects(f.dailySendSms(),/当前操作/);await assert.rejects(f.closeSms(),/尚未确认/);
 assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,1);assert.equal(f.saved.get('pending').submit_started,true);
}
{
 const f=fixture({respond:async c=>c.op==='line_status'?{status:'ready',line:7}:c.op==='prepare_sms'?{id,state:'prepared'}:c.op==='submit_sms'?{id,state:'unknown'}:{id:other,state:'submitted'}});
 await assert.rejects(f.dailySendSms(),/响应不匹配/);assert.notEqual(f.pending().state,'submitted');assert.equal(f.pending().id,id);
 assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,1);
}
for(const stage of ['line_status','prepare_sms']){
 const gate=deferred();const f=fixture({respond:async c=>c.op===stage?gate.promise:c.op==='line_status'?{status:'ready',line:7}:{id,state:'prepared'}});
 const sending=f.dailySendSms(),rejected=assert.rejects(sending);await turn();f.logout();gate.resolve(stage==='line_status'?{status:'ready',line:7}:{id,state:'prepared'});await rejected;
 assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,0);assert.equal(f.pending(),null);
}
for(const marker of [false,true]){
 const gate=deferred();const f=fixture({onPut:(key,value)=>key==='pending'&&value.submit_started===marker?gate.promise:undefined});
 const sending=f.dailySendSms(),rejected=assert.rejects(sending);await turn();f.logout();gate.resolve();await rejected;
 assert.equal(f.sent.filter(c=>c.op==='submit_sms').length,0);
}
{
 const gate=deferred();const f=fixture({respond:()=>gate.promise});const sending=f.dailySendSms(),rejected=assert.rejects(sending,/草稿/);f.$('text').value='合成新草稿';gate.resolve({status:'ready',line:7});await rejected;
 assert.equal(f.sent.filter(c=>c.op==='prepare_sms').length,0);
}
{
 const f=fixture();f.setPending({type:'call',id:other,state:'unknown',submit_started:true});await assert.rejects(f.dailySendSms(),/当前操作/);await assert.rejects(f.closeSms());assert.equal(f.pending().id,other);assert.equal(f.sent.length,0);
}
{
 const f=fixture();f.setPending({type:'sms',action:'send',id,state:'prepared',submit_started:false});await f.closeSms();assert.equal(f.pending(),null);assert.equal(f.sent.length,0);assert.equal(f.confirmations.length,1);assert.notEqual(f.$('text').value,'');assert.equal(f.saved.get('sms-operation-receipts')[0].local_discarded,true);
}
{
 const hostile='<img src=x onerror=alert(1)>',detail={summary:{id,line:1},sender:hostile,timestamp:'合成时间',text:hostile+'\n🙂',data:[]};
 assert.match(smsListText({display:{sender:hostile,timestamp:'time',preview:hostile}}),/<img/);assert.match(smsDetailText(detail),/<img/);
 for(const invalid of [{...detail,sender:'x'.repeat(257)},{...detail,text:'x'.repeat(4097)},{...detail,data:[256]},{...detail,data:[-1]},{...detail,data:[1.5]}])assert.throws(()=>smsDetailText(invalid),/详情/);
 const f=fixture({respond:async c=>c.op==='inbox'?{messages:[{id,line:1,display:{sender:hostile,timestamp:'合成时间',preview:hostile}}],cursor:{db_epoch:other,seq:'1'}}:c.op==='sms_detail'?detail:{ok:true}});
 await f.inboxPage(true);assert.match(f.$('inbox').children[0].children[0].textContent,/<img/);assert.equal(f.sent.filter(c=>c.op==='notification_read').length,0,'List previews do not mark all messages read');
 await f.$('inbox').children[0].children[1].onclick();assert.match(f.$('sms-detail').textContent,/<img/);assert.equal(f.sent.filter(c=>c.op==='notification_read').length,1);
}
console.log('PASS: production daily SMS, single confirmation and submit, durable markers, unknown receipts, storage/logout/draft races, safe content and list previews; synthetic inputs only.');


// Workspace uses the current controller and composer with a synthetic Core and DOM.
const workspaceSource=await readFile(new URL('../crates/edge/src/web/workspace/integration.js',import.meta.url),'utf8');
const workspaceApp=await readFile(new URL('../crates/edge/src/web/workspace/app.js',import.meta.url),'utf8');
function workspaceSms(health){
 const nodes=new Map(),requests=[];
 function $(selector){
  const key=selector.replace(/^#/,'');
  if(!nodes.has(key))nodes.set(key,new Element());
  return nodes.get(key);
 }
 const hint={textContent:'Send test'},button={dataset:{test:'sms'},querySelector:()=>hint};
 const document={getElementById:$,querySelector:$,querySelectorAll:()=>[button]};
 const vmContext=vm.createContext({document,smsTime,otpOf,smsBodyText,TextEncoder,crypto:webcrypto,confirm:()=>true,openModal(){}});
 const Controller=vm.runInContext(workspaceSource.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+'\nDeviceIntegration;',vmContext);
 const ui=Object.assign(Object.create(Controller.prototype),{
  real:true,viewEpoch:1,line:{status:'ready',line:7},phone:{render(){}},toast(){},emit(){},
  writeOperation:async(_value,check)=>check(),archiveSmsOperation:async()=>{},
  api:{auth:async command=>{
   requests.push(command.op);
   if(command.op==='health')return health();
   if(command.op==='line_status')return {status:'ready',line:7};
   if(command.op==='prepare_sms')return {id,line:7,state:'prepared'};
   if(command.op==='submit_sms'||command.op==='sms_operation')return {id,line:7,state:'submitted'};
   throw Error('Unexpected fixture operation');
  }}
 });
 vmContext.integration=ui;
 const composer=vm.runInContext(workspaceApp.slice(workspaceApp.indexOf('  function renderSmsComposer('),
  workspaceApp.indexOf("  $('#composeButton').addEventListener"))+'\n({renderSmsComposer,openSmsComposer})',vmContext);
 ui.onSmsChange=composer.renderSmsComposer;
 $('#smsRecipient').value='5550100';$('#smsBody').value='fixture draft';
 return {ui,$,requests,button,hint,open:composer.openSmsComposer};
}
{
 const {ui,$,requests}=workspaceSms(()=>({}));
 const messages=[];
 ui.toast=text=>messages.push(text);
 const saved={type:'call',action:'dial',id,line:7,state:'submitted',submit_started:true,created_at:'2026-01-02T03:04:05Z'};
 ui.api.loadOperation=async()=>saved;
 await ui.restorePendingOperation();
 assert.equal(ui.pendingOperation,saved);
 assert.equal($('#pendingOperationTitle').textContent,'拨号回执');
 assert.equal($('#pendingOperationState').textContent,'已提交');
 assert.match($('#pendingOperationDetail').textContent,/不代表电话已接通/);
 assert.equal($('#pendingOperationId').textContent,id);
 assert.equal($('#pendingOperationReference').open,false);
 assert.equal($('#receiptId').value,id);
 assert(!$('#pendingPhoneLink').hidden&&$('#pendingOperationQuery').hidden&&$('#pendingOperationClear').hidden);
 assert.deepEqual(messages,[]);
 $('#pendingOperationReference').open=true;
 ui.api.loadOperation=async()=>({...saved,action:'hangup',rejection:true,state:'unknown',id:other});
 await ui.restorePendingOperation();
 assert.equal($('#pendingOperationTitle').textContent,'拒接回执');
 assert.equal($('#pendingOperationState').textContent,'状态未知');
 assert.equal($('#pendingOperationReference').open,false);
 assert.equal($('#pendingOperationId').textContent,other);
 assert.match(messages[0],/电话页/);
 assert.deepEqual(requests,[]);
}
{
 const gate=deferred();
 let health=()=>gate.promise;
 const {ui,$,requests,button,hint,open}=workspaceSms(()=>health());
 open();open();
 assert.deepEqual(requests,['health']);
 assert($('#sendSms').disabled&&button.disabled);
 gate.resolve({ok:true,messaging_api:false});await turn();
 assert($('#sendSms').disabled&&$('#prepareSmsReview').disabled&&button.disabled);
 assert.match($('#composeModeNote').textContent,/设备未启用短信发送/);
 assert.match(hint.textContent,/设备未启用短信发送/);
 assert.equal($('#smsBody').readOnly,false);assert.equal($('#smsRecipient').readOnly,false);
 await assert.rejects(ui.sendSms('5550100','fixture draft'),/未启用短信发送/);
 await assert.rejects(ui.runTest('sms'),/未启用短信发送/);
 assert.deepEqual(requests,['health']);
 health=()=>{throw Error('offline');};
 await ui.readSmsCapability();
 assert.equal(button.disabled,true);
 const op={type:'sms',id,line:7,state:'prepared',submit_started:false};
 ui.pendingOperation=op;
 ui.smsReview={id,recipient:'5550100',body:'fixture draft'};
 ui.renderPendingOperation();
 await assert.rejects(ui.sendReviewedSms(()=>{}),/未启用短信发送/);
 assert.equal(ui.pendingOperation,op);
 assert(!$('#pendingOperationQuery').disabled&&!$('#pendingOperationClear').disabled);
 await ui.clearPendingOperation();
 assert.equal(ui.pendingOperation,null);
 assert.equal($('#smsBody').value,'fixture draft');
 ui.pendingOperation={...op,state:'unknown',submit_started:true};
 await ui.queryPendingOperation();
 assert.equal(ui.pendingOperation.state,'submitted');
 assert.deepEqual(requests,['health','health','sms_operation']);
 health=()=>({ok:true,messaging_api:true});
 await ui.readSmsCapability();
 assert.equal(button.disabled,false);assert.equal(hint.textContent,'Send test');
 assert.equal($('#sendSms').disabled,false);
}
{
 const gate=deferred();let old=true;
 const {ui,$,requests,open}=workspaceSms(()=>old?gate.promise:{ok:true});
 open();ui.viewEpoch++;old=false;open();await turn();
 gate.resolve({ok:true,messaging_api:false});await turn();
 assert.equal($('#sendSms').disabled,false,'A stale denial cannot block a legacy device session');
 await ui.sendSms('5550100','fixture draft');
 assert.deepEqual(requests,['health','health','line_status','prepare_sms','line_status','submit_sms']);
}
console.log('PASS workspace SMS capability, draft preservation, receipts, stale responses and legacy firmware');

// Daily inbox and trash show the same byte count without exposing the payload.
{
 const {ui,$,requests}=workspaceSms(()=>({}));
 const panel=$('messageDetail'),status={},header={insertAdjacentHTML(){}};
 let copy, copied, detail;
 const copyButton={addEventListener(event,handler){assert.equal(event,'click');copy=handler;}};
 const parts={'.detail-top':header,'[role="status"]':status,'#message-copy-body':copyButton};
 Object.defineProperty(panel,'innerHTML',{writable:true,value:''});
 panel.querySelector=selector=>parts[selector]??null;
 ui.copyText=value=>{copied=value;};
 Object.assign(ui,{activePage:'messages',messageDetailGeneration:0,smsRead:new Set(),olderPages:{sms:[],call:[]},
  smsManager:{select(){}},renderMessages(){},api:{auth:async command=>{
   requests.push(command.op);
   return command.op==='sms_detail'?detail:{ok:true};
  }}
 });
 for(const [text,data,preview,body] of [
  ['',[0,10,255],'二进制短信','二进制短信 · 3 字节'],
  ['',[],'（正文为空）','（没有文字正文）'],
  ['  正文\n下一行  ',[],'正文\n下一行','  正文\n下一行  '],
  ['同时保留正文',[0,10,255],'同时保留正文','同时保留正文\n\n二进制短信 · 3 字节']
 ]){
  const summary={id,line:1,binary:data.length>0,display:{sender:'示例',timestamp:'',preview:text}};
  detail={summary,sender:'示例',timestamp:'',text,data};
  const message=ui.mapMessage(summary);
  assert.equal(message.preview,preview);
  ui.getMessages=()=>[message];
  copy=undefined;
  await ui.openMessage(id);
  assert.equal(message.body,body);
  assert(status.outerHTML.includes('<div class="message-body">'+body+'</div>'));
  if(text){copy();assert.equal(copied,text);}
  else assert.equal(copy,undefined);
  const list=smsListText(summary),trash=smsDetailText(detail);
  assert.equal(list.match(/二进制短信/g)?.length||0,data.length?1:0);
  assert(trash.endsWith('\n\n'+body));
  assert.doesNotMatch(status.outerHTML+list+trash,/000aff|0,10,255/);
 }
 assert.equal(requests.filter(op=>op==='notification_read').length,4);
}
console.log('PASS binary SMS previews and byte counts in workspace details and trash');


// Unread rows can disappear while a batch is selected, both from read receipts
// and subsequent inbox snapshots. Only still-visible checkboxes may be moved.
{
 const actionCode=await readFile(new URL('../crates/edge/src/web/workspace/record-actions.js',import.meta.url));
 const {RecordActions}=await import('data:text/javascript;base64,'+actionCode.toString('base64'));
 const nodes=new Map();
 const get=selector=>{
  const key=selector.replace(/^#/,'');
  if(!nodes.has(key))nodes.set(key,{value:'',innerHTML:'',classList:{toggle(){}},setAttribute(){},querySelectorAll:()=>[]});
  return nodes.get(key);
 };
 const document={getElementById:get,querySelector:get,querySelectorAll:selector=>{
  if(selector!=='#messageList [data-sms-select]')return [];
  return [...get('messageList').innerHTML.matchAll(/data-sms-select="([^"]+)"/g)].map(match=>({dataset:{smsSelect:match[1]}}));
 }};
 const messages=[id,other].map(key=>({id:key,from:'Fixture',body:'Draft',preview:'Draft',read:false}));
 const view=vm.createContext({document,messages,activeMessageId:null,messageFilter:'unread',summaryFilter:'sms'});
 const Controller=vm.runInContext(workspaceSource.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+'\nDeviceIntegration;',view);
 const ui=Object.assign(Object.create(Controller.prototype),{
  getMessages:()=>messages,getCalls:()=>[],renderCalls(){},listNotice:{},smsRead:new Set(),olderPages:{sms:[],call:[]},
  smsManager:{uncertain:false},mapMessage:row=>row
 });
 view.integration=ui;
 ui.renderMessages=vm.runInContext(workspaceApp.slice(workspaceApp.indexOf('  function messageRow('),
  workspaceApp.indexOf('  function renderCalls('))+'\nrenderMessages;',view);
 ui.records=new RecordActions({onChange:()=>ui.renderRecordActions(),currentView:()=>()=>true});
 ui.renderRecordActions();
 assert.equal(get('smsBatch').hidden,false);
 assert.equal(get('smsBatch').disabled,true);
 assert.equal(get('otpClear').disabled,true);
 ui.records.toggle('sms');
 ui.records.selectVisible('sms',ui.visibleRecordIds('sms'));
 assert.deepEqual([...ui.records.selected.sms],[id,other]);
 ui.markSmsRead(id);
 assert.deepEqual([...ui.visibleRecordIds('sms')],[other]);
 assert.deepEqual([...ui.records.selected.sms],[other]);
 assert.equal(get('smsBatch').disabled,false);
 ui.applyInbox({messages:messages.map(row=>({...row,read:true})),total:2});
 assert.equal(ui.visibleRecordIds('sms').length,0);
 assert.equal(ui.records.selected.sms.size,0);
 assert.equal(get('smsBatch').disabled,true);
 assert.equal(get('smsAllShown').disabled,true);
 assert.equal(await ui.records.execute('sms'),'请先选择列表中的记录。');
 view.messageFilter='all';
 ui.renderRecordActions();
 ui.records.choose('sms',id,true);
 ui.applyInbox({messages:messages.map(row=>({...row})),total:2});
 assert.deepEqual([...ui.records.selected.sms],[id]);
 assert.equal(get('smsBatch').disabled,false);
}
console.log('PASS unread inbox drops hidden batch selections while preserving visible checks');

{
 const actionCode=await readFile(new URL('../crates/edge/src/web/workspace/record-actions.js',import.meta.url));
 const {RecordActions}=await import('data:text/javascript;base64,'+actionCode.toString('base64'));
 const seen=[],version={db_epoch:'fixture',seq:'7'};
 const confirmBefore=globalThis.confirm;
 let outcome='cancel',verified=true;
 globalThis.confirm=message=>{assert.match(message,/识别到的 37 条验证码短信.*移到本地回收站/);return outcome!=='cancel';};
 try {
  const ui=new RecordActions({onChange(){},verifySms:async()=>verified,currentView:()=>()=>true,
    refresh:async kind=>{assert.equal(kind,'otp');},request:async command=>{
      seen.push(command);
      if(command.op==='sms_otp_status')return {version,head_seq:'79',otp_inbox:37};
      assert.deepEqual(command,{op:'apply_sms_otp_folder',version,head_seq:'79',expected:37});
      if(outcome==='race')throw Object.assign(Error('Changed'),{coreCode:'records_changed'});
      if(outcome==='unknown')throw Error('Lost acknowledgement');
      return {changed:37};
    }});
  assert.equal(await ui.execute('otp'),'');
  assert.deepEqual(seen.map(c=>c.op),['sms_otp_status']);
  outcome='race';assert.match(await ui.execute('otp'),/记录发生变化/);assert.equal(ui.needsReview('sms'),false);
  verified=false;assert.match(await ui.execute('otp'),/验证所有者/);
  verified=true;outcome='unknown';assert.match(await ui.execute('otp'),/结果待核对/);
  assert.equal(ui.needsReview('sms'),true);
  const old=seen.length;assert.equal(await ui.execute('otp'),'');assert.equal(seen.length,old);
  await ui.reconcile('sms');
  outcome='confirmed';assert.match(await ui.execute('otp'),/已移到回收站 37/);
  assert.ok(seen.every(command=>['sms_otp_status','apply_sms_otp_folder'].includes(command.op)));
 } finally { globalThis.confirm=confirmBefore; }
}
console.log('PASS exact whole-inbox OTP count confirmation, atomic OTP command, and ambiguous receipt block');

{
 const actionCode=await readFile(new URL('../crates/edge/src/web/workspace/record-actions.js',import.meta.url));
 const {RecordActions}=await import('data:text/javascript;base64,'+actionCode.toString('base64'));
 const previous=globalThis.confirm, questions=[], reads=[];
 globalThis.confirm=question=>{questions.push(question);return false;};
 try {
  const actions=new RecordActions({onChange(){},verifySms:async()=>true,currentView:()=>()=>true,
   request:async command=>{
    reads.push(command.op);
    return {version:{db_epoch:'fixture',seq:'3'},head_seq:'52',inbox:37,otp_inbox:12};
   }});
  await actions.execute('sms',true);
  await actions.execute('otp',true);
  assert.deepEqual(reads,['sms_folder_status','sms_otp_status']);
  assert.match(questions[0],/全部 37 条短信/);
  assert.match(questions[1],/12 条验证码短信/);
  for (const question of questions) assert.match(question,/历史 SIM 卡.*搜索和筛选/);
 } finally { globalThis.confirm=previous; }
}
console.log('PASS whole-inbox confirmations explain historical SIM scope independent of search and filters');

{
 const actionCode=await readFile(new URL('../crates/edge/src/web/workspace/record-actions.js',import.meta.url));
 const {RecordActions}=await import('data:text/javascript;base64,'+actionCode.toString('base64'));
 const through={db_epoch:'fixture',seq:'31'};
 const denial=coreCode=>Object.assign(Error(coreCode),{coreCode});

 for (const [expired,cancel,leave,writeExpired] of [
  ['owner_reauthentication_required',false,false,false],
  ['denied',true,false,false],
  ['denied',false,true,false],
  ['owner_reauthentication_required',false,false,true],
 ]) {
  const steps=[];
  let verified=false,open=true;
  const original=globalThis.confirm;
  globalThis.confirm=message=>{
   assert.equal(message,'删除全部 2 条已结束的通话记录？');
   steps.push('confirm');
   return !cancel;
  };
  try {
   const records=new RecordActions({
    onChange(){}, currentView:()=>()=>open,
    reauthenticateCalls:async()=>{steps.push('reauth');verified=true;open=!leave;},
    refresh:async kind=>assert.equal(kind,'call'),
    request:async command=>{
     steps.push(command.op);
     if(command.op==='call_history_status'){
      if(!verified)throw denial(expired);
      return {through,ended:2};
     }
     assert.deepEqual(command,{op:'clear_call_history',through,expected:2});
     if(writeExpired)throw denial('owner_reauthentication_required');
     return {changed:2};
    },
   });
   const result=await records.execute('call',true);
   const expected=['call_history_status','reauth'];
   if(!leave)expected.push('call_history_status','confirm');
   if(!cancel&&!leave)expected.push('clear_call_history');
   assert.deepEqual(steps,expected);
   if(cancel||leave)assert.equal(result,'');
   else if(writeExpired)assert.match(result,/验证已过期/);
   else assert.match(result,/已删除 2/);
   assert.equal(records.needsReview('call'),false);
  } finally {globalThis.confirm=original;}
 }
}
console.log('PASS call-history confirmation after stale owner verification, with no write replay');
