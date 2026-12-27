// SPDX-License-Identifier: AGPL-3.0-only
import {installAppImports,appVmSource,assertNknAssembly} from './fixtures/web3-web/app-imports.mjs';
import { displayOwnNumber } from '../crates/edge/src/web/console.js';
import { NasBridgePanel, pendingInput as nasPendingInput, receiptInput as nasReceiptInput } from '../crates/edge/src/web/nas-bridge.js';
// Production controller with synthetic IPC, durable writes, microphone and clock.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {webcrypto} from 'node:crypto';
import vm from 'node:vm';
const forwardingModule=await readFile(new URL('../crates/edge/src/web/forwarding.js',import.meta.url));
const {ForwardingPanel,ForwardingQuickTest,ForwardingHistory,historyPendingInput,pendingInput:forwardingPendingInput}=await import('data:text/javascript;base64,'+forwardingModule.toString('base64'));
const bytes=await readFile(new URL('../crates/edge/src/web/phone.js',import.meta.url));
const {DailyPhone}=await import('data:text/javascript;base64,'+bytes.toString('base64'));
const html=await readFile(new URL('../crates/edge/src/web/index.html',import.meta.url),'utf8');
const ids=[...html.matchAll(/\bid="([^"]+)"/g)].map(match=>match[1]);assert.equal(new Set(ids).size,ids.length);
const workspace=await readFile(new URL('../crates/edge/src/web/workspace/index.html',import.meta.url),'utf8');
const workspaceIds=[...workspace.matchAll(/\bid="([^"]+)"/g)].map(match=>match[1]);
assert.equal(new Set(workspaceIds).size,workspaceIds.length);
for(const match of bytes.toString().matchAll(/\$\('([^']+)'\)/g)){
 const id=match[1];
 assert((id.startsWith('phone-manual-')||id==='phone-audio-state'?workspaceIds:ids).includes(id),'Production HTML must contain '+id);
}
const routes=await readFile(new URL('../crates/edge/src/linux.rs',import.meta.url),'utf8');assert(routes.includes('"/phone.js"')&&routes.includes('include_str!("web/phone.js")'));
const uuid=n=>`00000000-0000-4000-8000-${String(n).padStart(12,'0')}`;
const callId=uuid(1),line=2;
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return {promise,resolve,reject};};
const turn=()=>new Promise(resolve=>setImmediate(resolve));
class Element{
 setAttribute(name,value){this.attributes[name]=String(value);}
 constructor(){this.value='';this.textContent='';this.children=[];this.disabled=false;this.checked=false;this.dataset={};this.attributes={};this.listeners={};}
 set innerHTML(_){throw Error('Call data must not be parsed as HTML');}
 setAttribute(key,value){this.attributes[key]=value;}
 removeAttribute(key){delete this.attributes[key];}
 addEventListener(type,listener){this.listeners[type]=listener;}
 append(...items){this.children.push(...items);}replaceChildren(...items){this.children=items;}
}
function fixture(options={}){
 const elements=new Map(),sent=[],saved=[],receipts=[],uncertain=[],tracks=[],audioSteps=[];
 const $=id=>{if(!elements.has(id))elements.set(id,new Element());return elements.get(id);};
 const document={getElementById:$,createElement:()=>new Element(),querySelectorAll:()=>[],addEventListener(){}};
 let pending=options.pending||null,lease=null,now=0,next=10,owned=false,intervals=new Set();
 const records=new Map();let calls=options.incoming?[{id:callId,line,direction:1,state:'ringing_in',modem_state:3,availability:'observed',number:'<img src=x> 合成号码'}]:[];
 const grant=()=>({call_id:callId,line,boot:'a'.repeat(64),generation:1,expires_in_seconds:30});
 const audio={state:'closed',muted:false,
  async input(){audioSteps.push('input');if(options.input)return options.input.promise;const track={stopped:false,stop(){this.stopped=true;}};tracks.push(track);return {getTracks:()=>[track],getAudioTracks:()=>[track]};},
  async preanswer(context,{stream,limit}){
   assert.equal(context.lease,null);assert(stream);assert.equal(limit,undefined);audioSteps.push('preanswer');
   assert.equal(sent.filter(c=>c.op==='submit_call').length,0,'Sound comes before the answer');
   await options.preanswer?.promise;this.state=options.unconnected?'primed':'ready';
  },
  async connect(context){assert.equal(context.lease,null);audioSteps.push('connect');this.state='ready';},
  async hold(){audioSteps.push('hold');},
  async start(context){assert.equal(context.lease.call_id,callId);audioSteps.push('start');this.state='active';},
  async stop(){audioSteps.push('stop');this.state='closed';},mute(value){this.muted=value;},async play(){audioSteps.push('play');},
 };
 async function backend(c){
  switch(c.op){
   case 'line_status':return {status:'ready',line};
   case 'call_status':return {available:true,active_calls:calls.filter(x=>x.modem_state!==7).length,live_calls:calls.map(x=>({...x}))};
   case 'call_detail':return {...calls.find(x=>x.id===c.call_id)};
   case 'prepare_call':{
    const id=uuid(next++),op={id,line,call_id:c.call_id,state:'prepared'};records.set(id,{...op,action:c.action});return {operation:{...op},lease:null};
   }
   case 'submit_call':{
    if(!options.skipMarkerCheck)assert(saved.some(p=>p?.id===c.operation_id&&p.submit_started),'Client marker must be durable before hardware submission');
    const op=records.get(c.operation_id);assert(op);
    if(op.action==='dial'){assert.equal(audio.state,options.manual?'closed':'ready');calls=[{id:callId,line,direction:2,state:options.ringing?'ringing_out':'active',modem_state:options.ringing?2:4,availability:'observed',number:'12025550123'}];op.call_id=callId;owned=true;}
    if(op.action==='accept'){assert.equal(audio.state,options.manual?'closed':options.unconnected?'primed':'ready');calls[0]={...calls[0],state:'active',modem_state:4};owned=true;}
    if(op.action==='hangup'){calls[0]={...calls[0],state:'ended',modem_state:7};owned=false;}
    op.state=options.unknown&&op.action==='dial'?'unknown':'submitted';
    if(options.submit)return options.submit.promise;
    return {operation:{id:op.id,line,call_id:op.call_id,state:op.state},lease:owned?grant():null};
   }
   case 'call_operation':{
    const op=records.get(c.operation_id);assert(op);return {operation:{id:op.id,line,call_id:op.call_id,state:op.state},lease:owned?grant():null};
   }
   case 'cancel_prepared_call':{
    const op=records.get(c.operation_id);assert.equal(op.state,'prepared');op.state='cancelled';return {operation:{id:op.id,line,call_id:op.call_id,state:'cancelled'},lease:null};
   }
   case 'renew_call':assert(owned);return {lease:{...grant(),...options.renewOverride}};
   default:throw Error('Unexpected synthetic command '+c.op);
  }
 }
 const phone=new DailyPhone({document,env:{crypto:webcrypto,setTimeout:options.delay||((fn)=>fn()),performance:{now:()=>now},
  setInterval(fn,ms){const timer={fn,ms};intervals.add(timer);return timer;},clearInterval(timer){intervals.delete(timer);}},audio,ensureSession:options.ensureSession,
  ...(options.manual||options.reviewContext?{reviewContext:options.reviewContext||(()=>1),confirmManual:options.confirmManual||(()=>true)}:{}),
  audioReady:()=>true,context:value=>({token:'synthetic-session',lease:value}),blocked:()=>options.blocked===true,
  getPending:()=>pending,setPending:async value=>{pending=structuredClone(value);await options.onSave?.(value);saved.push(structuredClone(value));},
  archiveKnown:async value=>receipts.push(structuredClone(value)),archivePending:async value=>uncertain.push(structuredClone(value)),setLease:value=>{lease=value;},
  request:async c=>{sent.push(structuredClone(c));const result=await options.respond?.(c,{backend,calls,records});return result??backend(c);},
 });
 phone.enabled=true;$('phone-number').value='12025550123';phone.render();
 return {phone,document,backend,$,sent,saved,receipts,uncertain,tracks,audio,audioSteps,records,pending:()=>pending,lease:()=>lease,
  advance:value=>{now+=value;},intervals,poll:()=>[...intervals].find(t=>t.ms===4000)?.fn(),setCalls:value=>{calls=value;},setOwned:value=>{owned=value;}};
}
{
 const f=fixture({manual:true});
 f.$('phone-manual-kind').value='dial';
 await f.$('phone-manual-prepare').onclick();
 assert(f.pending().manual);assert.equal(f.pending().state,'prepared');
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,0);
 assert.equal(f.audioSteps.filter(step=>step==='input').length,0);
 assert.match(f.$('phone-manual-state').textContent,/12025550123/);
 await f.$('phone-manual-submit').onclick();
 await f.phone.refresh();
 assert(f.phone.managing);assert.equal(f.audio.state,'closed','Manual dial keeps audio opt-in');
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
 f.$('phone-manual-kind').value='dtmf';f.$('phone-manual-tone').value='a';
 await f.$('phone-manual-prepare').onclick();
 assert.equal(f.sent.filter(c=>c.op==='prepare_call').at(-1).payload,'A');
 await f.$('phone-manual-submit').onclick();
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,2);
 assert.equal(f.pending(),null);
 f.$('phone-manual-kind').value='hangup';
 await f.$('phone-manual-prepare').onclick();
 await f.$('phone-hangup').onclick();
 assert.equal(f.sent.filter(c=>c.op==='cancel_prepared_call').length,1);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,3);
 assert(!f.phone.managing);
}
{
 const f=fixture({manual:true,confirmManual:()=>false});
 f.$('phone-manual-kind').value='dial';
 await f.$('phone-manual-prepare').onclick();
 await f.$('phone-manual-submit').onclick();
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,0);
 await f.$('phone-manual-cancel').onclick();
 assert.equal(f.pending(),null);
}
{
 let page=1;
 const f=fixture({manual:true,incoming:true,reviewContext:()=>page});
 await f.phone.refresh();
 f.$('phone-manual-kind').value='accept';
 await f.$('phone-manual-prepare').onclick();
 page=null;await f.$('phone-manual-submit').onclick();
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,0);
 page=1;f.setCalls([]);
 await f.$('phone-manual-submit').onclick();
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,0);
 assert(f.pending().manual);await f.$('phone-manual-cancel').onclick();
 assert.equal(f.pending(),null);
}
{
 const f=fixture();await f.$('phone-dial').onclick();assert.equal(f.sent.filter(x=>x.op==='submit_call').length,1);assert(f.phone.managing);
 assert.equal(f.$('c-ph-keys').dataset.mode,'call');assert.equal(f.$('phone-tone-send').disabled,true);
 assert.equal(f.audio.state,'ready','PCM activation waits for observed ACTIVE');await f.phone.refresh();assert.equal(f.audio.state,'active');
 assert.equal(f.$('c-ph-num').readOnly,true);assert.equal(f.$('c-ph-keypad-title').textContent,'通话按键');
 assert.equal(f.$('phone-tone-send').disabled,false);
 f.advance(8001);await f.phone.refresh();assert.equal(f.sent.filter(x=>x.op==='renew_call').length,1);
 f.$('phone-tone').value='a';await f.$('phone-tone-send').onclick();assert.equal(f.sent.filter(x=>x.op==='prepare_call'&&x.action==='dtmf')[0].payload,'A');
 f.$('phone-muted').checked=true;f.$('phone-muted').onchange();assert.equal(f.audio.muted,true);
 await f.$('phone-hangup').onclick();assert.equal(f.sent.filter(x=>x.op==='prepare_call'&&x.action==='hangup').length,1);assert.equal(f.lease(),null);assert(f.tracks.every(t=>t.stopped));
 await f.phone.refresh();assert.equal(f.$('c-ph-keys').dataset.mode,'dial');assert.equal(f.$('c-ph-num').readOnly,false);
 await f.$('phone-close').onclick();assert.equal(f.pending(),null);assert.equal(f.receipts.length,3);
}
{
 let holdSession=null;
 const f=fixture({ensureSession:()=>holdSession?.promise||Promise.resolve()});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 holdSession=deferred();f.$('phone-tone').value='1';const sending=f.$('phone-tone-send').onclick();
 f.$('phone-tone').value='#';await f.$('phone-tone-send').onclick();holdSession.resolve();await sending;
 assert.deepEqual(f.sent.filter(c=>c.op==='prepare_call'&&c.action==='dtmf').map(c=>c.payload),['1']);
 f.setCalls([]);await f.phone.refresh();await f.$('phone-tone-send').onclick();
 assert.equal(f.sent.filter(c=>c.op==='prepare_call'&&c.action==='dtmf').length,1,'a missing call cannot send a key');
}
{
 let firstToneDone=false;
 const f=fixture({respond:(c,{records})=>{
  if(firstToneDone&&['line_status','call_status','call_operation'].includes(c.op))
   throw Object.assign(Error('temporary modem history read failure'),{coreCode:'busy'});
  if(c.op==='submit_call'&&records.get(c.operation_id)?.action==='dtmf')firstToneDone=true;
 }});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 for(const key of ['1','2','#']){
  f.$('phone-tone').value=key;await f.$('phone-tone-send').onclick();
  assert.equal(f.pending(),null);assert.equal(f.audio.state,'active');
 }
 assert.deepEqual(f.sent.filter(c=>c.op==='prepare_call'&&c.action==='dtmf').map(c=>c.payload),['1','2','#']);
 assert.equal(f.receipts.filter(c=>c.action==='dtmf').length,3);
}
{
 const f=fixture({respond:(c,{records,backend})=>{
  if(c.op==='submit_call'&&records.get(c.operation_id)?.action==='dtmf'){
   void backend(c);throw Error('lost key receipt');
  }
 }});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 f.$('phone-tone').value='1';await f.$('phone-tone-send').onclick();
 assert.equal(f.pending()?.action,'dtmf');assert.equal(f.pending()?.submit_started,true);
 assert.equal(f.audio.state,'active');assert.match(f.$('phone-state').textContent,/按键结果未确认/);
 assert.equal(f.sent.filter(c=>c.op==='prepare_call'&&c.action==='dtmf').length,1);
}
// Ordinary dial/answer must not outlive the phone view while permission,
// device preparation or the durable submit marker is still pending.
for(const incoming of [false,true])for(const stage of ['input','prepare','marker']){
 let page=0;
 const gate=deferred();
 const f=fixture({incoming,reviewContext:()=>page,input:stage==='input'?gate:null,
  respond:async c=>{if(stage==='prepare'&&c.op==='prepare_call')await gate.promise;},
  onSave:async value=>{if(stage==='marker'&&value?.submit_started)await gate.promise;}
 });
 if(incoming)await f.phone.refresh();
 const button=incoming?f.$('phone-live').children[0].children[1]:f.$('phone-dial');
 const starting=button.onclick();await turn();
 if(stage==='input')assert(f.audioSteps.includes('input'));
 if(stage==='prepare')assert(f.sent.some(c=>c.op==='prepare_call'));
 if(stage==='marker')assert.equal(f.pending().submit_started,true);
 page=stage==='prepare'?1:null; // Navigating away and back also changes the epoch.
 const track={stopped:false,stop(){this.stopped=true;}};
 gate.resolve({getTracks:()=>[track]});await starting;
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,0,stage);
 assert.equal(f.audio.state,'closed');assert(!f.phone.managing);assert.match(f.$('phone-state').textContent,/电话页面已变化/);
 if(stage==='input'){
  assert(track.stopped);assert(!f.sent.some(c=>c.op==='prepare_call'));
  assert(!f.audioSteps.some(step=>step==='connect'||step==='preanswer'));
 }else{
  assert(f.tracks.every(t=>t.stopped));assert.equal(f.pending().state,'prepared');
  page=2;await f.$('phone-close').onclick();assert.equal(f.pending(),null);
  assert.equal(f.sent.filter(c=>c.op==='cancel_prepared_call').length,1);
 }
}
{
 let page=0;
 const gate=deferred();
 const f=fixture({reviewContext:()=>page,respond:async c=>{if(c.op==='submit_call')await gate.promise;}});
 const starting=f.$('phone-dial').onclick();await turn();
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
 page=null;gate.resolve();await starting;await f.phone.refresh();
 assert(f.phone.managing);assert.equal(f.audio.state,'active');
 f.advance(8001);await f.phone.refresh();assert.equal(f.sent.filter(c=>c.op==='renew_call').length,1);
 await f.$('phone-hangup').onclick();assert.equal(f.lease(),null);
 assert.equal(f.sent.filter(c=>c.op==='prepare_call'&&c.action==='hangup').length,1);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,2);
}
// A call is answered once whether or not its sound could be connected first.
for(const unconnected of [false,true]){
 const f=fixture({incoming:true,unconnected});await f.phone.refresh();
 f.advance(1000);const answering=f.$('phone-live').children[0].children[1].onclick();
 await answering;assert.equal(f.audio.state,unconnected?'primed':'ready');
 assert.equal(f.phone.soundDelay(),'');
 f.advance(700);await f.phone.refresh();assert.equal(f.audio.state,'active');assert.equal(f.phone.soundDelay(),'','Not heard yet');
 f.audio.heardAt=2100;assert.equal(f.phone.soundDelay(),'接通到出声 0.4 秒 · 点接听到出声 1.1 秒');
 f.audio.heardAt=1699;assert.equal(f.phone.soundDelay(),'','A time before this call was connected is not its delay');
 f.audio.heardAt=2100;await f.phone.refresh();assert.match(f.phone.soundDelay(),/^接通到出声 0\.4/);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);assert.equal(f.audioSteps.filter(x=>x==='input').length,1);
 await f.$('phone-hangup').onclick();assert.equal(f.phone.soundDelay(),'');
}
{
 // The caller gives up while the sound is still connecting.
 const preanswer=deferred(),f=fixture({incoming:true,preanswer});await f.phone.refresh();
 const answering=f.$('phone-live').children[0].children[1].onclick();await turn();
 assert(f.audioSteps.includes('preanswer'));f.setCalls([]);preanswer.resolve();await answering;
 assert.equal(f.sent.filter(c=>['prepare_call','submit_call'].includes(c.op)).length,0);
 assert.equal(f.audio.state,'closed');assert(f.tracks.every(t=>t.stopped));
}
{
 // Accepted, but not active yet: the new connection is not checked again at once.
 const f=fixture({incoming:true});await f.phone.refresh();await f.$('phone-live').children[0].children[1].onclick();
 f.setCalls([{id:callId,line,direction:1,state:'ringing_in',modem_state:3,availability:'observed',number:''}]);
 await f.phone.refresh();assert(!f.audioSteps.includes('hold'));
 f.advance(8001);await f.phone.refresh();assert.equal(f.audioSteps.filter(x=>x==='hold').length,1);assert(!f.audioSteps.includes('start'));
}
{
 // Sound that a person connected later says nothing about how fast it was.
 const f=fixture({manual:true,incoming:true});await f.phone.refresh();
 f.$('phone-manual-kind').value='accept';await f.$('phone-manual-prepare').onclick();await f.$('phone-manual-submit').onclick();
 await f.phone.refresh();f.advance(9000);await f.$('phone-connect').onclick();assert.equal(f.audio.state,'active');
 f.advance(100);await f.phone.refresh();f.audio.heardAt=9500;assert.equal(f.phone.soundDelay(),'');
}
for(const action of ['accept','reject']){
 const f=fixture({incoming:true});await f.phone.refresh();assert.equal(f.sent.filter(x=>x.op==='prepare_call').length,0,'Observation never answers');
 const row=f.$('phone-live').children[0];assert.match(row.children[0].textContent,/<img/);
 await row.children[action==='accept'?1:2].onclick();const prepared=f.sent.find(x=>x.op==='prepare_call');assert.equal(prepared.call_id,callId);assert.equal(prepared.action,action==='reject'?'hangup':'accept');
 if(action==='accept'){await f.phone.refresh();assert.equal(f.audio.state,'active');assert.equal(f.audioSteps.filter(x=>x==='preanswer').length,1);assert(!f.audioSteps.includes('hold'));}
 else{assert.equal(f.audioSteps.filter(x=>x==='input').length,0);assert.equal(f.sent.find(x=>x.op==='submit_call').lease,null);assert.equal(f.phone.managing,false);}
}
{
 const input=deferred(),f=fixture({input});const first=f.$('phone-dial').onclick();await turn();await f.$('phone-dial').onclick();assert.equal(f.audioSteps.filter(x=>x==='input').length,1);
 await f.$('phone-hangup').onclick();const track={stopped:false,stop(){this.stopped=true;}};input.resolve({getTracks:()=>[track]});await first;
 assert(track.stopped);assert.equal(f.sent.filter(x=>x.op==='prepare_call'||x.op==='submit_call').length,0);
}
for(const marker of [false,true]){
 const f=fixture({onSave:value=>{if(value?.submit_started===marker)throw Error('synthetic storage failure');}});await f.$('phone-dial').onclick();assert.equal(f.sent.filter(x=>x.op==='submit_call').length,0);assert.match(f.$('phone-state').textContent,/storage/);
}
{
 const f=fixture({unknown:true});await f.$('phone-dial').onclick();const id=f.pending().id;await f.phone.refresh();f.advance(9000);await f.phone.refresh();
 assert.equal(f.audio.state,'closed');assert.equal(f.sent.filter(x=>x.op==='renew_call').length,0);assert(f.$('phone-connect').disabled);
 await f.$('phone-dial').onclick();assert.equal(f.sent.filter(x=>x.op==='submit_call').length,1);assert.equal(f.pending().id,id);
}
{
 const gate=deferred(),f=fixture({submit:gate});const first=f.$('phone-dial').onclick();await turn();assert(f.pending().submit_started);
 await f.$('phone-hangup').onclick();const old=f.pending().id;gate.resolve({operation:{id:old,line,call_id:callId,state:'submitted'},lease:{call_id:callId,line,boot:'a'.repeat(64),generation:1,expires_in_seconds:30}});await first;
 assert.equal(f.phone.managing,false);assert.equal(f.lease(),null);assert.equal(f.audio.state,'closed');assert.equal(f.sent.filter(x=>x.op==='submit_call').length,1);
}
{
 const f=fixture({renewOverride:{boot:'b'.repeat(64)}});await f.$('phone-dial').onclick();await f.phone.refresh();f.advance(8001);await f.phone.refresh();assert.equal(f.lease(),null);assert.equal(f.audio.state,'closed');assert.match(f.$('phone-state').textContent,/租约/);
}
{
 let fault=null;
 const f=fixture({respond:async c=>{if(fault?.op===c.op)throw fault.error;}});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 const lease=f.lease();
 for(const op of ['call_detail','call_status','renew_call']){
  f.advance(9000);
  fault={op,error:Object.assign(Error('temporarily unavailable'),{httpStatus:503})};
  await f.phone.refresh();assert.equal(f.audio.state,'active',op);assert.deepEqual(f.lease(),lease);
 }
 fault=null;await f.phone.refresh();assert.match(f.$('phone-state').textContent,/已接通/);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
 fault={op:'line_status',error:Object.assign(Error('denied'),{httpStatus:403})};
 await f.phone.refresh();assert.equal(f.audio.state,'closed');assert.equal(f.lease(),null);
}
// Exercise the real workspace API translation before the phone handles a failed poll.
{
 const source=await readFile(new URL('../crates/edge/src/web/workspace/api-client.js',import.meta.url),'utf8');
 const apiCode=new vm.Script(source.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+'\nRustSimHubAPI;',{filename:'api-client.js'});
 for(const [op,failure,terminalFault] of [
  ['line_status','offline','malformed'],['call_status','timeout','denied'],['renew_call','offline','expired']
 ]){
  let fault=failure;
  const f=fixture();
  await f.$('phone-dial').onclick();await f.phone.refresh();
  const lease=f.lease();
  const API=apiCode.runInNewContext({crypto:webcrypto,TypeError,DOMException,AbortController,setTimeout,clearTimeout,
   fetch:async(_,init)=>{
    const {command}=JSON.parse(init.body);
    assert.equal(command.op,op);
    if(fault==='denied')return {ok:false,status:403};
    if(fault==='malformed')return {ok:true,json:async()=>null};
    if(fault==='timeout')throw new DOMException('Aborted','AbortError');
    throw new TypeError('Failed to fetch');
   }
  });
  const api=Object.assign(Object.create(API.prototype),{token:'synthetic-session'});
  const request=f.phone.request;
  f.phone.request=c=>fault&&c.op===op?api.auth(c):request(c);
  f.advance(9000);await f.phone.refresh();
  assert.equal(f.audio.state,'active',op);assert.deepEqual(f.lease(),lease);
  assert.equal(f.$('phone-hangup').disabled,false);
  assert.match(f.$('phone-state').textContent,/正在核对/);
  fault=false;await f.phone.refresh();
  assert.match(f.$('phone-state').textContent,/已接通/);
  assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
  fault=terminalFault;
  f.advance(fault==='expired'?30000:1000);await f.phone.refresh();
  assert.equal(f.lease(),null);assert.equal(f.audio.state,'closed');
  assert.equal(f.$('phone-hangup').disabled,true);
 }
}
{
 let unavailable=false;
 const f=fixture({respond:async c=>{if(unavailable&&c.op==='call_status')return {available:false};}});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 unavailable=true;f.advance(9000);await f.phone.refresh();assert.equal(f.audio.state,'active');
 f.advance(21000);await f.phone.refresh();assert.equal(f.audio.state,'closed');assert.equal(f.lease(),null);
 assert.equal(f.sent.filter(c=>c.op==='renew_call').length,0);
}
{
 let held=false;const gate=deferred(),f=fixture({respond:async c=>{if(c.op==='call_status'&&!held){held=true;return gate.promise;}}});const stale=f.phone.refresh();await turn();await f.$('phone-dial').onclick();assert(f.phone.managing);
 gate.resolve({available:true,active_calls:0,live_calls:[]});await stale;assert(f.phone.managing);assert.equal(f.lease().call_id,callId);
}
for(const stage of ['prepare_call','submit_call']){
 const gate=deferred(),f=fixture({respond:async(c,{backend})=>c.op===stage?gate.promise:undefined});const first=f.$('phone-dial').onclick();await turn();f.phone.reset();
 gate.resolve(stage==='prepare_call'?{operation:{id:uuid(99),line,call_id:null,state:'prepared'},lease:null}:{operation:{id:uuid(10),line,call_id:callId,state:'submitted'},lease:null});await first;
 assert.equal(f.lease(),null);if(stage==='prepare_call')assert.equal(f.sent.filter(x=>x.op==='submit_call').length,0);assert.equal(f.phone.enabled,false);
}
{
 const f=fixture({respond:async(c,{backend,records})=>{if(c.op==='submit_call'&&records.get(c.operation_id)?.action==='hangup')throw Error('synthetic lost hangup reply');}});
 await f.$('phone-dial').onclick();await f.phone.refresh();await f.$('phone-hangup').onclick();assert.equal(f.lease(),null);assert.equal(f.phone.managing,false);assert.equal(f.audio.state,'closed');
 f.advance(9000);await f.phone.refresh();assert.equal(f.sent.filter(x=>x.op==='renew_call').length,0);assert.equal(f.sent.filter(x=>x.op==='submit_call').length,2);assert(f.pending().submit_started);
}
{
 const f=fixture();await f.$('phone-dial').onclick();f.setCalls([{id:callId,line,direction:2,state:'dialing',modem_state:1,availability:'observed',number:'12025550123'}]);
 f.audio.hold=async()=>{throw Error('synthetic preconnection expired');};await f.phone.refresh();assert.equal(f.audio.state,'closed');
 f.setCalls([{id:callId,line,direction:2,state:'active',modem_state:4,availability:'observed',number:'12025550123'}]);await f.phone.refresh();
 assert.equal(f.audioSteps.filter(x=>x==='start').length,0,'Expired preconnection never automatically reconnects');await f.$('phone-connect').onclick();assert.equal(f.audio.state,'active');
}
// Answer observation must be faster than the ordinary poll without granting
// audio to an unverified call, retaining a stale timer or submitting twice.
const answerTimer=f=>[...f.intervals].find(t=>t.ms<4000);
const liveAnswer={id:callId,line,direction:2,state:'active',modem_state:4,availability:'observed',number:'12025550123'};
for(const incoming of [true,false]){
 const read=deferred();let stall=false;
 const f=fixture({incoming,ringing:true,respond:c=>{
  if(stall&&c.op==='call_status'){stall=false;return read.promise;}
 }});
 f.phone.start();await turn();
 if(incoming)await f.$('phone-live').children[0].children[1].onclick();
 else await f.$('phone-dial').onclick();
 const watch=answerTimer(f);stall=true;
 f.advance(24999);const pending=watch.fn();
 assert(!stall);assert(!f.tracks[0].stopped);
 // Expiry must still run while the status request is unresolved.
 f.advance(2);await watch.fn();
 assert.equal(f.audio.state,'closed','An unanswered call must release prepared audio at expiry');
 assert(f.tracks[0].stopped);assert(!answerTimer(f));
 assert.equal(f.lease().call_id,callId);
 const live=[{...liveAnswer,direction:incoming?1:2}];f.setCalls(live);
 read.resolve({available:true,active_calls:1,live_calls:live});await pending;
 f.poll();await turn();
 assert(!f.audioSteps.includes('start'),'A late answer must not activate expired audio');
 assert(!f.$('phone-connect').disabled);
 await f.$('phone-connect').onclick();assert.equal(f.audio.state,'active');
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
 await f.$('phone-hangup').onclick();assert(f.tracks.every(t=>t.stopped));
}
for(const incoming of [false,true])for(const query of [false,true]){
 const f=fixture({ringing:true,incoming});
 f.phone.start();await turn();assert(!answerTimer(f));
 if(incoming)await f.$('phone-live').children[0].children[1].onclick();
 else await f.$('phone-dial').onclick();
 const check=answerTimer(f);assert(check.ms>0&&check.ms<=500);
 if(query){
  await f.$('phone-query').onclick();
  assert.equal(answerTimer(f),check,'A receipt read must preserve the original answer watch');
 }
 if(!incoming){
  const before=f.sent.length;
  f.advance(check.ms);await check.fn();
  assert.deepEqual(f.sent.slice(before).map(c=>c.op),['call_status']);
  assert(!f.audioSteps.includes('start'));
  f.setCalls([liveAnswer]);
 }
 f.advance(check.ms);await check.fn();
 assert.equal(f.audio.state,'active');assert(!answerTimer(f));
 f.poll();await turn();await check.fn();
 assert.equal(f.audioSteps.filter(x=>x==='start').length,1);
 assert.equal(f.sent.filter(x=>x.op==='submit_call').length,1);
 assert.equal(f.intervals.size,1);
}
for(const change of ['lost','boot','generation','expired','uncertain']){
 const f=fixture({ringing:true,respond:async (c,{backend})=>{
  if(c.op!=='call_operation')return;
  const result=await backend(c);
  if(change==='lost')result.lease=null;
  if(change==='boot')result.lease.boot='b'.repeat(64);
  if(change==='generation')result.lease.generation++;
  if(change==='uncertain')result.operation.state='unknown';
  return result;
 }});
 await f.$('phone-dial').onclick();
 const check=answerTimer(f);
 if(change==='expired')f.advance(31000);
 await f.$('phone-query').onclick();
 assert(!answerTimer(f));assert(f.tracks[0].stopped);assert.equal(f.audio.state,'closed');
 f.setCalls([liveAnswer]);await check.fn();await f.phone.refresh();
 assert(!f.audioSteps.includes('start'),change);
 assert.equal(f.audioSteps.filter(step=>step==='input').length,1);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
}
{
 const read=deferred();let interrupt=false;
 const f=fixture({ringing:true,respond:c=>{
  if(interrupt&&c.op==='call_status'){interrupt=false;return read.promise;}
 }});
 await f.$('phone-dial').onclick();
 const check=answerTimer(f);interrupt=true;
 const probe=check.fn(),count=f.sent.length;
 await check.fn();assert.equal(f.sent.length,count,'Only one answer read in flight');
 await f.$('phone-hangup').onclick();assert(!answerTimer(f));
 read.resolve({available:true,active_calls:1,live_calls:[liveAnswer]});await probe;
 assert(!f.audioSteps.includes('start'));assert.equal(f.lease(),null);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,2);
}
{
 let swap=false;
 const f=fixture({ringing:true,respond:c=>swap&&c.op==='line_status'?{status:'ready',line:line+1}:undefined});
 await f.$('phone-dial').onclick();swap=true;f.setCalls([liveAnswer]);
 await answerTimer(f).fn();
 assert(!f.audioSteps.includes('start'),'The fast hint cannot bypass a fresh line check');
 assert.equal(f.lease(),null);assert(!answerTimer(f));
}
{
 let limited=false;
 const f=fixture({ringing:true,respond:c=>{
  if(limited&&c.op==='call_status')throw Object.assign(Error('limited'),{httpStatus:429});
 }});
 await f.$('phone-dial').onclick();limited=true;
 const check=answerTimer(f);await check.fn();const count=f.sent.length;
 f.advance(9900);await check.fn();assert.equal(f.sent.length,count);
 f.phone.reset();assert(!answerTimer(f));await check.fn();assert.equal(f.sent.length,count);
}
{
 const f=fixture({ringing:true});await f.$('phone-dial').onclick();
 const check=answerTimer(f),count=f.sent.length;
 for(let elapsed=0;elapsed<26000;elapsed+=check.ms){f.advance(check.ms);await check.fn();}
 assert(f.sent.length-count<=44,'Answer checks must stay within the device request budget');
 assert(!answerTimer(f));assert(!f.audioSteps.includes('start'));
}
{
 const f=fixture({ringing:true});
 f.phone.start();await turn();assert.deepEqual([...f.intervals].map(t=>t.ms),[4000]);
 await f.$('phone-dial').onclick();
 const ordinaryStart=f.sent.length;
 for(let i=0;i<7;i++){f.advance(4000);f.poll();await turn();}
 const requests=f.sent.slice(ordinaryStart);
 assert.equal(requests.filter(c=>c.op==='call_status').length,7);
 assert.equal(requests.filter(c=>c.op==='call_detail').length,4);
 assert.equal(f.audioSteps.filter(s=>s==='hold').length,3);
 assert.equal(f.audio.state,'closed');assert.equal(f.lease().call_id,callId);
 f.setCalls([{id:callId,line,direction:2,state:'active',modem_state:4,availability:'observed',number:'12025550123'}]);
 f.advance(4000);f.poll();await turn();
 assert(!f.audioSteps.includes('start'),'The expired preconnection never silently negotiates another session');
 await f.$('phone-hangup').onclick();assert.equal(f.lease(),null);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,2);
}
{
 let overloaded=false;
 const f=fixture({ringing:true,respond:async command=>{
  if(overloaded&&command.op==='call_status')throw Object.assign(Error('limited'),{httpStatus:429});
 }});
 f.phone.start();await turn();await f.$('phone-dial').onclick();
 overloaded=true;f.advance(4000);f.poll();await turn();
 assert.equal(f.lease().call_id,callId);assert.equal(f.$('phone-hangup').disabled,false);
 const reads=f.sent.length;
 for(let i=0;i<2;i++){f.advance(4000);f.poll();await turn();}
 assert.equal(f.sent.length,reads,'429 postpones automatic requests without submitting any operation');
 await f.$('phone-hangup').onclick();
 assert.match(f.$('phone-state').textContent,/挂断未提交/);
 assert.equal(f.lease().call_id,callId);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
 overloaded=false;f.setCalls([liveAnswer]);f.advance(11000);f.poll();await turn();
 assert.equal(f.audio.state,'closed');assert(f.tracks[0].stopped);
 assert(!f.audioSteps.includes('start'),'A failed hangup cannot reopen the microphone when the peer answers');
 assert.equal(f.audioSteps.filter(step=>step==='input').length,1);
 assert(!f.$('phone-hangup').disabled);assert(!f.$('phone-connect').disabled);
 await f.$('phone-hangup').onclick();assert.equal(f.lease(),null);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,2);
}
{
 const f=fixture({unknown:true});await f.$('phone-dial').onclick();await f.$('phone-hangup').onclick();assert(f.pending().prior_operation);
 await f.$('phone-close').onclick();assert.equal(f.pending(),null);assert.equal(f.uncertain.length,1);assert.equal(f.uncertain[0].prior_operation.state,'unknown');
}
{
 let failed=false;const f=fixture({onSave:value=>{if(value?.submit_started&&!failed){failed=true;throw Error('marker failure');}}});await f.$('phone-dial').onclick();await f.$('phone-close').onclick();
 assert.equal(f.pending(),null);assert.equal(f.sent.filter(x=>x.op==='cancel_prepared_call').length,1);assert.equal(f.sent.filter(x=>x.op==='submit_call').length,0);
}
{
 const f=fixture({skipMarkerCheck:true}),saved=new Map(),sent=[];
 const context={URLSearchParams,location:{search:'',hostname:'localhost'},OperationReceipt:class{update(){}reset(){}},DiagnosticPanel:class{update(){}reset(){}},ConfigurationState:class{reset(){}},UsageStatsPanel:class{reset(){}},TestCenter:class{update(){}reset(){}},ForwardingPanel,ForwardingQuickTest,ForwardingHistory,historyPendingInput,forwardingPendingInput,document:f.document,crypto:webcrypto,TextEncoder,AbortController,AbortSignal,setTimeout,clearTimeout,setInterval:()=>1,clearInterval(){},addEventListener(){},indexedDB:{open:()=>({})},DailyPhone,NasBridgePanel,nasPendingInput,nasReceiptInput,ClientsPanel:class{reset(){}},SessionKeeper:class{start(){}reset(){}async ensure(){}},
  AudioLink:class{constructor(){return f.audio;}},ConfigurationIndicator:class{async set(){}},CallTest:class{async stop(){}},ConsoleDashboard:class{reset(){}go(){}async signedIn(){}network(){}},NetworkPanel:class{stop(){}start(){}},EventSync:class{reset(){}},SmsManager:class{reset(){}},
  fetch:async(_url,options)=>{const body=JSON.parse(options.body),c=body.command;sent.push(c);if(c.op==='submit_call')assert.equal(saved.get('pending').submit_started,true);return {ok:true,json:async()=>({protocol:2,id:body.id,result:await f.backend(c)})};},
 };
 const app=await readFile(new URL('../crates/edge/src/web/app.js',import.meta.url),'utf8');
 installAppImports(context);
 vm.runInNewContext(appVmSource(app)+'\nglobalThis.fixture={phone:()=>dailyPhone,loginAs:()=>{token="synthetic-session";audioReady=true;dailyPhone.enabled=true;},setDb:value=>{db=value;},logout:()=>$("logout").onclick()};',context);
 assertNknAssembly(context);
 context.fixture.setDb({transaction(){const tx={};tx.objectStore=()=>({get:key=>{const request={};queueMicrotask(()=>{request.result=saved.get(key);request.onsuccess?.();});return request;},put:(value,key)=>{const copy=structuredClone(value);queueMicrotask(()=>{saved.set(key,copy);tx.oncomplete?.();});}});return tx;}});
 context.fixture.loginAs();await f.$('phone-dial').onclick();assert.equal(sent.filter(c=>c.op==='submit_call').length,1);assert(context.fixture.phone().managing);
 await f.$('prepare-sms').onclick();assert.equal(sent.filter(c=>c.op==='prepare_sms').length,0);assert.match(f.$('notice').textContent,/电话区/);
 context.fixture.logout();assert.equal(context.fixture.phone().enabled,false);assert.equal(f.audio.state,'closed');assert(saved.get('pending').submit_started);
}
{
 // Missed-call confirmation: exactly the unread calls Core reports as missed, paged, sequential.
 const ended=(n,extra={})=>({id:uuid(n),line,direction:1,state:'ended',modem_state:7,availability:'observed',missed:true,read:false,...extra}),plain={missed:undefined,read:undefined};
 // After a restart every earlier call is "reconciling" while the light still reports it.
 const history=[ended(201),ended(202,{direction:2,...plain}),ended(203,{line:line-1}),ended(204,{state:'ringing_in',modem_state:3,...plain}),ended(205,{availability:'reconciling'}),ended(206,plain),ended(207,{read:true}),...Array.from({length:14},(_,i)=>ended(300+i,{availability:'reconciling'}))];
 const read=[];const f=fixture({respond:async c=>{
  if(c.op==='calls_recent'){const start=c.before===null?0:Number(c.before);return {calls:history.slice(start,start+c.limit).map(x=>({...x})),cursor:String(start+c.limit)};}
  if(c.op==='notification_read'){assert.equal(c.entity,'calls');read.push(c.record_id);return {ok:true};}
 }});
 assert.equal(f.$('phone-missed-ack').disabled,false);await f.$('phone-missed-ack').onclick();
 assert.deepEqual(f.sent.filter(c=>c.op==='calls_recent').map(c=>c.before),[null,'16']);
 assert.deepEqual(read,[uuid(201),uuid(205),...Array.from({length:14},(_,i)=>uuid(300+i))]);
 assert.match(f.$('phone-state').textContent,/已确认 16 通/);assert.equal(f.sent.filter(c=>c.op==='prepare_call').length,0,'Confirming never touches a call');
}
{
 const f=fixture({respond:async c=>{if(c.op==='calls_recent')return {calls:[{id:'not-a-uuid'}],cursor:'1'};if(c.op==='notification_read')throw Error('must not confirm');}});
 await f.$('phone-missed-ack').onclick();assert.match(f.$('phone-state').textContent,/通话列表已变化/);assert.equal(f.sent.filter(c=>c.op==='notification_read').length,0);
}
{
 const calls=[1,2].map(n=>({id:uuid(400+n),line,direction:1,state:'ended',modem_state:7,availability:'observed',missed:true,read:false}));
 const f=fixture({respond:async c=>{if(c.op==='calls_recent')return {calls,cursor:'2'};if(c.op==='notification_read')throw Error('指示灯状态暂不可写');}});
 await f.$('phone-missed-ack').onclick();assert.equal(f.sent.filter(c=>c.op==='notification_read').length,1,'Stops at the first failed confirmation');
 assert.match(f.$('phone-state').textContent,/指示灯状态暂不可写/);
}
{
 const f=fixture({respond:async c=>{if(c.op==='calls_recent')return {calls:[],cursor:'0'};}});
 f.phone.enabled=false;f.phone.render();assert(f.$('phone-missed-ack').disabled);await f.$('phone-missed-ack').onclick();assert.equal(f.sent.length,0);
 f.phone.enabled=true;await f.$('phone-missed-ack').onclick();assert.match(f.$('phone-state').textContent,/没有需要确认/);
}
console.log('PASS: production daily call controls, missed-call confirmation, incoming/reject, preconnection, ACTIVE audio, lease renewal, durable single submits, uncertainty, cancellation/logout/storage/poll races; synthetic only.');

// A readable catalogue does not imply dial/answer permission. Exercise the
// real workspace summary, diagnostic buttons and call controller together.
const integrationSource=await readFile(new URL('../crates/edge/src/web/workspace/integration.js',import.meta.url),'utf8');
function workspacePhone(f){
 const buttons=['outgoing','incoming','sms'].map(test=>({dataset:{test}}));
 const document={getElementById:f.$,querySelector:()=>({querySelector:f.$}),querySelectorAll:()=>buttons};
 const Controller=vm.runInNewContext(integrationSource.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+'\nDeviceIntegration;', {document,displayOwnNumber,confirm:()=>true});
 const ui=Object.assign(Object.create(Controller.prototype),{phone:f.phone,line:{status:'ready',line},real:true,viewEpoch:1,
  callTest:{running:false},mediaAvailable:true,apWifi:{},wifiReceipt:()=>null,restorePendingOperation:async()=>{}});
 f.phone.onCallStatus=status=>ui.renderCallStatus(status);
 return {ui,buttons};
}
// The first 16 calls can be painted while the same refresh is checking
// older SMS or OTP rows. Both paging buttons must share the pending read.
for(const race of ['normal','logout','newer-refresh','failed-refresh','changed-list']){
 const f=fixture(),{ui}=workspacePhone(f),calls=Array.from({length:16},(_,i)=>i),reads=[];
 let finish;
 const before={seq:3,db_epoch:'one'};
 Object.assign(ui,{callsCursor:before,callsTotal:18,listGeneration:4,olderPages:{call:[]},
  getCalls:()=>calls,appendCalls:page=>calls.push(...page.calls),
  listsBusy:true,listsInFlight:new Promise(resolve=>{finish=resolve}),
  api:{auth:async command=>{reads.push(command);return {calls:[16,17],cursor:{seq:1,db_epoch:'one'},total:18}}}});
 const first=ui.loadMoreCalls(),second=ui.loadMoreCalls();
 assert.equal(reads.length,0);
 if(race==='logout'){ui.real=false;ui.viewEpoch++}
 if(race==='newer-refresh')ui.listGeneration++;
 if(race==='changed-list')ui.callsCursor={seq:20,db_epoch:'two'};
 ui.listsBusy=false;ui.listsInFlight=null;
 finish({call:race!=='failed-refresh'});
 await Promise.all([first,second]);
 assert.equal(reads.length,race==='normal'?1:0,race);
 if(race==='normal'){
  assert.equal(reads[0].before,before);
  assert.equal(ui.olderPages.call.length,1);assert.equal(calls.length,18);
  assert.ok(f.$('allCalls').disabled && f.$('moreCalls').hidden);
 }
}
{
 const f=fixture(),{ui}=workspacePhone(f);
 const call=(modem_state,state,direction=2)=>({id:callId,line,direction,state,modem_state,availability:'observed'});
 const sample=(live_calls,expected,extra={})=>{
  ui.renderCallStatus({available:true,control_api:true,live_calls,...extra});
  assert.equal(f.$('.metric-bottom strong').textContent,expected);
  assert.equal(f.$('phoneActivity').textContent,expected+' · 打开电话');
 };
 for(const [code,state,label,direction] of [
  [0,'outgoing_pending','准备拨出'],[1,'dialing','拨号中'],[2,'ringing_out','对方振铃'],
  [3,'ringing_in','有来电',1],[4,'active','通话中'],[5,'held','通话保持'],[6,'waiting','呼叫等待',1]
 ]){
  sample([call(code,state,direction)],label,{active_calls:1});
  assert.equal(f.$('phoneActivity').hidden,false);
 }
 sample([call(4,'active'),{...call(3,'ringing_in',1),id:uuid(2)}],'有来电',{active_calls:2});
 assert.equal(f.$('.pill').textContent,'2 路呼叫');
 sample([call(1,'dialing')],'拨号中',{control_api:false});
 assert.equal(f.$('.pill').textContent,'控制未启用');
 sample([call(7,'ended')],'当前空闲',{active_calls:0});
 assert.equal(f.$('phoneActivity').hidden,true);
 for(const entry of [null,call(1,'active'),call(4,'dialing'),call(3,'ringing_in',2),
  {...call(4,'active'),availability:'reconciling'}, {...call(4,'active'),line:line+1}]){
  sample([entry],'状态未知');
  assert.equal(f.$('phoneActivity').hidden,true);
 }
 sample(null,'状态未知');
 sample([],'状态未知',{active_calls:1});
 sample([call(4,'active')],'状态未知',{available:false});
 ui.line={status:'absent'};
 sample([],'未检测到 SIM');
}
for(const fault of ['read-only','unavailable','failed']){
 let denied=true;
 const f=fixture({manual:true,respond:async(c,{backend})=>{
  if(c.op!=='call_status'||!denied)return;
  if(fault==='failed')throw Error('synthetic read failed');
  return {...await backend(c),available:fault==='read-only',control_api:false};
 }});
 const {ui,buttons}=workspacePhone(f);
 f.$('phone-manual-kind').value='dial';
 await f.phone.refresh();
 assert.equal(f.$('.metric-bottom strong').textContent,fault==='read-only'?'电话只读':'状态未知');
 assert.deepEqual(buttons.map(button=>button.disabled),[true,true,false]);
 assert.equal(f.$('phone-dial').disabled,true);
 assert.equal(f.$('phone-manual-prepare').disabled,true);
 await f.$('phone-dial').onclick();
 assert(!f.audioSteps.includes('input'));
 assert(!f.sent.some(c=>c.op==='prepare_call'));
 denied=false;
 await f.phone.refresh(); // Older firmware does not advertise control_api.
 assert.equal(f.$('phone-dial').disabled,false);
 assert.equal(f.$('.metric-bottom strong').textContent,'当前空闲');
 assert.deepEqual(buttons.map(button=>button.disabled),[false,false,false]);
 ui.renderCallStatus({available:true,control_api:true,live_calls:[]});
 let started=false;
 ui.callTest.start=async()=>{started=true;};
 ui.api={auth:async()=>({available:true,control_api:false,live_calls:[]})};
 await ui.runTest('outgoing');
 assert.equal(started,false);
 assert.match(f.$('testReport').textContent,/电话只读/);
}
{
 const f=fixture({incoming:true,manual:true,respond:async(c,{backend})=>c.op==='call_status'?{...await backend(c),control_api:false}:undefined});
 f.$('phone-manual-kind').value='accept';
 await f.phone.refresh();
 const [,answer,reject]=f.$('phone-live').children[0].children;
 assert(answer.disabled&&reject.disabled&&f.$('phone-manual-prepare').disabled);
 await answer.onclick();await reject.onclick();
 assert(!f.audioSteps.includes('input'));
 assert(!f.sent.some(c=>c.op==='prepare_call'));
}
{
 let readOnly=false;
 const f=fixture({respond:async(c,{backend})=>c.op==='call_status'?{...await backend(c),control_api:!readOnly}:undefined});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 const lease=f.lease();assert(lease);
 readOnly=true;await f.phone.refresh();
 assert.equal(f.audio.state,'active');
 assert.deepEqual(f.lease(),lease);
 assert.equal(f.$('phone-hangup').disabled,false);
 await f.$('phone-hangup').onclick();
 assert.equal(f.sent.filter(c=>c.op==='prepare_call').at(-1).action,'hangup');
}
console.log('PASS read-only and unavailable call controls, pre-microphone checks and established call handling');

for(const op of ['line_status','call_status','prepare_call','submit_call']){
 let attempts=0;
 const f=fixture({respond:c=>{
  if(c.op===op&&++attempts===1)throw Object.assign(Error('busy'),{coreCode:'busy'});
 }});
 await f.$('phone-dial').onclick();
 const read=op.endsWith('_status');
 assert.equal(f.sent.filter(c=>c.op==='prepare_call').length,1);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,op==='prepare_call'?0:1);
 assert.equal(!!f.lease(),read);
}
{
 const f=fixture({respond:c=>{if(c.op==='line_status')throw Object.assign(Error('busy'),{coreCode:'busy'});}});
 await f.$('phone-dial').onclick();
 assert.deepEqual(f.sent.map(c=>c.op),['line_status','line_status','line_status']);
}
{
 let resume;
 const f=fixture({delay:fn=>{resume=fn;},respond:c=>{if(c.op==='line_status')throw Object.assign(Error('busy'),{coreCode:'busy'});}});
 const task=f.$('phone-dial').onclick();await turn();
 await f.$('phone-hangup').onclick();resume();await task;
 assert.deepEqual(f.sent.map(c=>c.op),['line_status']);
}
console.log('PASS short Core contention retries reads only, stop cancels pending dial');

{
 const f=fixture({ringing:true});
 await f.$('phone-dial').onclick();await f.phone.refresh();
 assert(f.$('phone-connect').disabled&&f.$('phone-play').disabled);
 f.$('phone-audio-state').textContent='加密声音已就绪';
 f.setCalls([{id:callId,line,direction:2,state:'ended',modem_state:7,availability:'observed'}]);
 await f.phone.refresh();
 assert.match(f.$('phone-state').textContent,/未观察到接通/);
 assert.equal(f.$('phone-audio-state').textContent,'');
 assert.equal(f.audio.state,'closed');
}

{
 const f=fixture();
 f.phone.confirmDestination=()=>false;
 await f.$('phone-dial').onclick();
 assert(!f.audioSteps.includes('input'));
 assert(!f.sent.some(c=>['prepare_call','submit_call'].includes(c.op)));
}
{
 const f=fixture({incoming:true,reviewContext:()=>null});
 f.phone.answerContext=()=> 'same-visible-page';
 await Promise.all([f.phone.run(()=>f.phone.begin('accept',callId)),f.phone.run(()=>f.phone.begin('accept',callId))]);
 assert.equal(f.sent.filter(c=>c.op==='submit_call').length,1);
 f.phone.reset();
}
