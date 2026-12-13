// SPDX-License-Identifier: AGPL-3.0-only
// Real shipped module, synthetic DOM and messages; no hardware or network.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
const source=await readFile(new URL('../crates/edge/src/web/sms-management.js',import.meta.url));
const {SmsManager}=await import('data:text/javascript;base64,'+source.toString('base64'));
const id='00000000-0000-4000-8000-000000000001',other='00000000-0000-4000-8000-000000000002';
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return {promise,resolve,reject};};
class Element {constructor(){this.textContent='';this.children=[];this.disabled=false;this.hidden=false;}replaceChildren(...v){this.children=v;this.textContent='';}append(...v){this.children.push(...v);}}
const page=(messages=[],seq='0')=>({messages,cursor:{db_epoch:id,seq}});
function fixture(respond=async c=>c.op==='sms_management_status'?{available:true}:c.op==='deleted_inbox'?page():{sms_id:c.sms_id,deleted:c.op==='delete_sms'},options={}){
 const elements=new Map(),commands=[],sleeps=[];let consent=true,reloads=0;
 const document={getElementById(key){if(!elements.has(key))elements.set(key,new Element());return elements.get(key);},createElement:()=>new Element()};
 const manager=new SmsManager({document,...options,request:async c=>{commands.push(c);return respond(c);},reloadInbox:async()=>{reloads++;},confirm:()=>consent,sleep:async ms=>{sleeps.push(ms);commands.push({op:'sleep',ms});}});
 return {manager,commands,sleeps,$:key=>document.getElementById(key),consent:v=>{consent=v;},get reloads(){return reloads;}};
}
{
 const f=fixture();await f.manager.permissions();f.manager.select(id);f.consent(false);await f.manager.deleteSelected();assert.deepEqual(f.commands.map(c=>c.op),['sms_management_status']);assert.equal(f.$('delete-sms').disabled,false);
 f.consent(true);await f.manager.deleteSelected();assert.equal(f.reloads,1);assert.deepEqual(f.commands.map(c=>c.op),['sms_management_status','sms_management_status','delete_sms','deleted_inbox']);assert.equal(f.manager.selected,null);assert.match(f.$('sms-management-state').textContent,/已移到/);
 await f.manager.restore(id);assert.equal(f.reloads,2);assert.equal(f.commands[5].op,'restore_sms');assert.match(f.$('sms-management-state').textContent,/已恢复/);
}
{
 const f=fixture(async()=>({available:false}));await f.manager.permissions();f.manager.select(id);await f.manager.deleteSelected();await f.manager.restore(id);await f.manager.loadTrash();assert.equal(f.commands.length,1);assert.equal(f.$('delete-sms').disabled,true);assert.equal(f.$('trash-section').hidden,true);
}
{
 const gate=deferred();const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:c.op==='delete_sms'?gate.promise:page());await f.manager.permissions();f.manager.select(id);const pending=f.manager.deleteSelected();await Promise.resolve();await f.manager.deleteSelected();await f.manager.restore(id);await f.manager.loadTrash();assert.equal(f.commands.filter(c=>c.op==='delete_sms').length,1);assert.equal(f.$('delete-sms').disabled,true);
 gate.reject(Error('offline'));await pending;assert.equal(f.manager.uncertain,true);await f.manager.deleteSelected();assert.equal(f.commands.length,3);assert.match(f.$('sms-management-state').textContent,/不会自动重试/);
 // A classic list read does not silently resolve an unknown write.
 await f.manager.loadTrash(true);assert.equal(f.manager.uncertain,true);f.manager.reset();assert.equal(f.manager.uncertain,false);
}
{
 const f=fixture(async c=>{if(c.op==='sms_management_status')return {available:true};if(c.op==='delete_sms')return {sms_id:id,deleted:true};throw Error('read offline');});await f.manager.permissions();f.manager.select(id);await f.manager.deleteSelected();assert.equal(f.manager.uncertain,false);assert.match(f.$('sms-management-state').textContent,/操作已确认/);
}
{
 const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:{sms_id:other,deleted:true});await f.manager.permissions();f.manager.select(id);await f.manager.deleteSelected();assert.equal(f.manager.uncertain,true);assert.equal(f.reloads,0);
}
for(const op of ['sms_management_status','deleted_inbox','deleted_sms_detail','delete_sms']){
 const gate=deferred(),f=fixture(async c=>c.op===op?gate.promise:c.op==='sms_management_status'?{available:true}:page());
 let pending;if(op==='sms_management_status')pending=f.manager.permissions();else{await f.manager.permissions();f.manager.select(id);pending=op==='deleted_inbox'?f.manager.loadTrash(true):op==='deleted_sms_detail'?f.manager.showDeleted(id):f.manager.deleteSelected();}
 f.manager.reset();gate.resolve(op==='sms_management_status'?{available:true}:op==='deleted_inbox'?page([{id,line:1}],'1'):op==='delete_sms'?{sms_id:id,deleted:true}:{text:'synthetic private body'});await pending;
 assert.equal(f.$('trash-section').hidden,true);assert.equal(f.$('trash-list').children.length,0);assert.equal(f.$('trash-detail').textContent,'');assert.equal(f.manager.active,null);assert.equal(f.reloads,0);
}
{
 const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:page(Array.from({length:16},()=>({id,line:2})),'19'));await f.manager.permissions();await f.manager.loadTrash(true);assert.equal(f.$('trash-list').children.length,16);assert.equal(f.$('more-trash').disabled,false);await f.manager.loadTrash();assert.equal(f.commands[2].after.seq,'19');assert.equal(f.$('trash-list').children.length,32);
 const row=f.$('trash-list').children[0];assert.equal(row.children[0].textContent,'短信 · 点击查看内容');assert.equal(row.children[2].textContent,'恢复');
}
{
 const one=deferred(),two=deferred();let n=0;const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:++n===1?one.promise:two.promise);await f.manager.permissions();const a=f.manager.showDeleted(id),b=f.manager.showDeleted(other);two.resolve({sender:'synthetic',timestamp:'time',text:'latest synthetic',data:[]});await b;one.resolve({sender:'synthetic',timestamp:'time',text:'stale synthetic',data:[]});await a;assert.match(f.$('trash-detail').textContent,/latest/);assert.doesNotMatch(f.$('trash-detail').textContent,/stale/);
}
{
 const gate=deferred();const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:gate.promise);await f.manager.permissions();f.manager.select(id);const load=f.manager.loadTrash();await f.manager.deleteSelected();assert.equal(f.commands.length,2);assert.equal(f.$('delete-sms').disabled,true);gate.resolve(page());await load;assert.equal(f.$('delete-sms').disabled,false);
}
for(const malformed of [{},page([{id:'bad'}]),page(Array(17).fill({id})),{messages:[],cursor:{seq:3,db_epoch:id}}]){
 const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:malformed);await f.manager.permissions();assert.equal(await f.manager.loadTrash(true),false);assert.equal(f.manager.cursor,null);assert.equal(f.$('trash-list').children.length,0);
}
const detail=(record=id,candidate=other)=>({summary:{id:record,line:4,binary:false,duplicate_candidate:candidate},sender:'synthetic sender',timestamp:'2026-01-01T00:00:00Z',text:'synthetic text <img src=x onerror=alert(1)>',data:[]});
{
 const f=fixture(async c=>{assert.equal(c.op,'sms_detail');assert.equal(c.sms_id,other);return detail(other,null);});
 f.manager.select(id,detail());assert.equal(f.$('sms-comparison').hidden,false);assert.match(f.$('sms-comparison-current').textContent,/<img/);assert.equal(f.commands.length,0);
 assert.equal(await f.$('sms-compare').onclick(),true);assert.equal(f.commands.length,1);assert.match(f.$('sms-comparison-prior').textContent,/synthetic sender/);assert.equal(f.$('sms-compare-trash').hidden,true);
 await f.manager.review.compare(true);await f.manager.deleteSelected();assert.equal(f.commands.length,1,'read-only client cannot inspect trash or delete');
}
{
 const f=fixture(async c=>{if(c.op==='sms_management_status')return {available:true};if(c.op==='sms_detail')throw Error('not found');assert.equal(c.op,'deleted_sms_detail');return detail(other,null);});
 await f.manager.permissions();f.manager.select(id,detail());assert.equal(await f.manager.review.compare(),false);assert.deepEqual(f.commands.map(c=>c.op),['sms_management_status','sms_detail'],'no fallback read without another click');
 assert.equal(await f.$('sms-compare-trash').onclick(),true);assert.match(f.$('sms-comparison-state').textContent,/回收站中的候选旧记录/);assert.equal(f.commands.length,3);
 f.manager.review.setOwner(false);assert.equal(f.$('sms-comparison-prior').textContent,'');assert.equal(f.$('sms-compare-trash').hidden,true);
}
for(const candidate of [id,'bad','https://example.invalid/','x'.repeat(4096)]){
 const f=fixture();f.manager.select(id,detail(id,candidate));assert.equal(f.$('sms-compare').disabled,true);await f.manager.review.compare();assert.equal(f.commands.length,0);assert.equal(f.$('sms-comparison-current').textContent,'');
}
for(const reply of [detail(id,null),{}, {...detail(other),data:[256]}, {...detail(other),text:'x'.repeat(4097)}]){
 const f=fixture(async()=>reply);f.manager.select(id,detail());assert.equal(await f.manager.review.compare(),false);assert.equal(f.$('sms-comparison-prior').textContent,'');assert.equal(f.commands.length,1);
}
for(const invalidate of [f=>f.manager.reset(),f=>f.manager.select(other,detail(other,id)),f=>f.manager.select(null)]){
 for(const fails of [false,true]){
  const gate=deferred(),f=fixture(()=>gate.promise);f.manager.select(id,detail());const pending=f.manager.review.compare();invalidate(f);const text=f.$('sms-comparison-state').textContent;
  if(fails)gate.reject(Error('old access revoked'));else gate.resolve(detail(other,null));assert.equal(await pending,false);assert.equal(f.$('sms-comparison-prior').textContent,'');assert.equal(f.$('sms-comparison-state').textContent,text);
 }
}
{
 const gate=deferred();const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:gate.promise);await f.manager.permissions();f.manager.select(id,detail());
 const pending=f.manager.review.compare(true);f.manager.review.setOwner(false);gate.resolve(detail(other,null));assert.equal(await pending,false);assert.equal(f.$('sms-comparison-prior').textContent,'');
}
{
 const old=deferred(),fresh=deferred();let n=0;const f=fixture(()=>++n===1?old.promise:fresh.promise);f.manager.select(id,detail());const a=f.manager.review.compare();await f.manager.review.compare();assert.equal(n,1);
 f.manager.select(other,detail(other,id));const b=f.manager.review.compare();old.resolve(detail(other,null));assert.equal(await a,false);assert.equal(f.$('sms-compare').disabled,true,'old completion cannot release new request');fresh.resolve(detail(id,null));assert.equal(await b,true);assert.equal(f.$('sms-compare').disabled,false);
}
{
 const gate=deferred();const f=fixture(async c=>c.op==='sms_management_status'?{available:true}:c.op==='sms_detail'?gate.promise:c.op==='deleted_inbox'?page():{sms_id:id,deleted:true});await f.manager.permissions();f.manager.select(id,detail());
 const comparison=f.manager.review.compare();await f.manager.deleteSelected();gate.resolve(detail(other,null));assert.equal(await comparison,false);assert.equal(f.$('sms-comparison').hidden,true);assert.equal(f.$('sms-comparison-prior').textContent,'');assert.equal(f.commands.filter(c=>c.op==='delete_sms').length,1);
}
{
 const f=fixture(async()=>({...detail(other,null),data:[0,10,255],text:''}));f.manager.select(id,{...detail(),data:[0,10,255],text:''});assert.equal(await f.manager.review.compare(),true);assert.match(f.$('sms-comparison-prior').textContent,/000aff/);
 f.manager.select(other,detail(other,null));assert.equal(f.$('sms-comparison').hidden,true);assert.equal(f.$('sms-comparison-current').textContent,'');assert.equal(f.$('sms-comparison-prior').textContent,'');
}
console.log('SMS management and candidate review: read-only comparison, explicit trash reads, bounded DTOs, selection/logout/revocation races, consent, restore and uncertain writes passed');

// Workspace recovery is explicit. Verify both directions, changed and unchanged.
for(const deleted of [true,false])for(const applied of [true,false]){
 const button=new Element(),target=deleted?'deleted_sms_detail':'sms_detail',source=deleted?'sms_detail':'deleted_sms_detail';
 let detail='unknown',trashOK=true,inboxOK=true;
 const f=fixture(async c=>{
  if(c.op==='sms_management_status')return {available:true};
  if(c.op==='deleted_inbox'){if(!trashOK)throw Error('offline');return page();}
  assert.equal(c.sms_id,id);
  if(c.op==='delete_sms'||c.op==='restore_sms')throw Error('missing response');
  assert.ok([source,target].includes(c.op));
  if(detail==='unknown'||c.op!==(applied?target:source))throw Error('not available');
  return {summary:{id:detail}};
 },{reviewButton:button});
 f.manager.reloadInbox=async()=>inboxOK;
 await f.manager.permissions();f.manager.select(id);
 if(deleted)await f.manager.deleteSelected();else await f.manager.restore(id);
 assert.equal(button.hidden,false);assert.equal(f.manager.uncertain,true);
 await f.manager.loadTrash(true);assert.equal(f.manager.uncertain,true);
 await button.onclick();assert.equal(f.manager.uncertain,true);
 detail=other;await button.onclick();assert.equal(f.manager.uncertain,true);
 detail=id;inboxOK=false;await button.onclick();assert.equal(f.manager.uncertain,true);
 inboxOK=true;trashOK=false;await button.onclick();assert.equal(f.manager.uncertain,true);
 trashOK=true;await Promise.all([button.onclick(),button.onclick()]);
 assert.equal(button.hidden,true);assert.equal(f.manager.uncertain,false);
 const message=f.$('sms-management-state').textContent;
 assert.match(message,applied?/已核对，该短信在/:/仍在.*可重新操作/);
 assert.ok(message.includes(deleted===applied?'回收站':'收件箱'));
 assert.equal(f.commands.filter(c=>['delete_sms','restore_sms'].includes(c.op)).length,1);
}
{
 const f=fixture();await f.manager.permissions();f.manager.reloadInbox=async()=>false;
 await f.manager.restore(id);
 assert.match(f.$('sms-management-state').textContent,/操作已确认，列表刷新未完成/);
 assert.equal(f.manager.uncertain,false);
}
{
 const gate=deferred(),button=new Element();
 const f=fixture(async c=>{
  if(c.op==='sms_management_status')return {available:true};
  if(c.op==='sms_detail')return gate.promise;
  throw Error('unconfirmed');
 },{reviewButton:button});
 await f.manager.permissions();await f.manager.restore(id);
 const pending=button.onclick();await new Promise(resolve=>setImmediate(resolve));
 f.manager.reset();gate.reject(Error('old session'));await pending;
 assert.equal(button.hidden,true);assert.equal(f.reloads,0);
 assert.equal(f.commands.at(-1).op,'sms_detail');
}
console.log('PASS single SMS reconciliation checks both folders, matching IDs, failed lists, session changes and no resubmission');

// The server's fresh-owner decision must be rechecked on every explicit write.
for(const restore of [false,true]){
 for(const offline of [false,true]){
  let checks=0;const f=fixture(async c=>{if(c.op==='sms_management_status'){if(++checks===1)return {available:true};if(offline)throw Error('offline');return {available:false};}throw Error('mutation must not be submitted');});
  await f.manager.permissions();f.manager.select(id);if(restore)await f.manager.restore(id);else await f.manager.deleteSelected();
  assert.equal(f.commands.filter(c=>['delete_sms','restore_sms'].includes(c.op)).length,0);assert.equal(f.manager.uncertain,false);assert.match(f.$('sms-management-state').textContent,/操作未提交/);assert.equal(f.$('delete-sms').disabled,true);
 }
}
for(const invalidate of [f=>f.manager.reset(),f=>f.manager.select(other)]){
 const gate=deferred();let checks=0;const f=fixture(async c=>c.op==='sms_management_status'?(++checks===1?{available:true}:gate.promise):Promise.reject(Error('no mutation allowed')));
 await f.manager.permissions();f.manager.select(id);const changing=f.manager.deleteSelected();invalidate(f);gate.resolve({available:true});await changing;
 assert.equal(f.commands.filter(c=>c.op==='delete_sms').length,0);assert.equal(f.manager.uncertain,false);assert.equal(f.manager.active,null);
}
{
 let checks=0;const f=fixture(async c=>{if(c.op==='sms_management_status'){checks++;return {available:true};}throw Error('post-submit response lost');});await f.manager.permissions();f.manager.select(id);await f.manager.deleteSelected();
 assert.equal(checks,2);assert.equal(f.manager.uncertain,true);await f.manager.deleteSelected();assert.equal(f.commands.filter(c=>c.op==='delete_sms').length,1,'no retry after a write may have reached the server');
}
console.log('Fresh-owner write preflight: expired/offline checks, selection/logout races, no mutation before approval and unchanged uncertain-write lock passed');
// "全部标为已读": every listed message is marked read, across pages, in order.
const rateLimited=()=>Object.assign(Error('rate limited'),{httpStatus:429});
const smsId=n=>`00000000-0000-4000-8000-${String(n).padStart(12,'0')}`;
const inbox=(all,after)=>{const start=after?Number(after.seq):0,messages=all.slice(start,start+16);return {messages:messages.map(id=>({id})),cursor:{db_epoch:id,seq:String(start+messages.length)}};};
{
 const all=Array.from({length:20},(_,n)=>smsId(n+1));const f=fixture(async c=>c.op==='inbox'?inbox(all,c.after):{ok:true});
 await f.$('sms-read-all').onclick();await new Promise(r=>setTimeout(r,0));
 assert.deepEqual(f.commands.filter(c=>c.op==='inbox').map(c=>c.after?.seq??null),[null,'16']);
 assert.deepEqual(f.commands.filter(c=>c.op==='notification_read').map(c=>[c.entity,c.record_id]),all.map(x=>['sms',x]));
 assert.match(f.$('sms-read-state').textContent,/已将 20 条/);assert.equal(f.$('sms-read-all').disabled,false);assert.equal(f.manager.reading,false);
}
{
 const f=fixture(async c=>c.op==='inbox'?inbox([],null):{});await f.manager.markAllRead();
 assert.equal(f.commands.filter(c=>c.op==='notification_read').length,0);assert.equal(f.$('sms-read-state').textContent,'收件箱没有短信');
}
{
 // Marks are paced one per second so the whole page stays under Edge's 120 requests a minute.
 const all=Array.from({length:95},(_,n)=>smsId(n+1));const f=fixture(async c=>c.op==='inbox'?inbox(all,c.after):{ok:true});
 await f.manager.markAllRead();
 assert.equal(f.sleeps.length,94);assert.ok(f.sleeps.every(ms=>ms===1000));
 const ops=f.commands.map(c=>c.op);assert.ok(ops.indexOf('sleep')>ops.indexOf('notification_read'));
 for(let i=1;i<ops.length;i++)if(ops[i]==='notification_read'&&ops[i-1]==='notification_read')assert.fail('two marks without a pause');
 assert.match(f.$('sms-read-state').textContent,/已将 95 条/);
}
{
 // Only HTTP 429 waits for the rate window and retries the same record once.
 const all=[smsId(1),smsId(2),smsId(3)];let failures=0;
 const f=fixture(async c=>{if(c.op==='inbox')return inbox(all,c.after);if(c.record_id===all[1]&&failures++===0)throw rateLimited();return {ok:true};});
 await f.manager.markAllRead();
 assert.deepEqual(f.commands.filter(c=>c.op==='notification_read').map(c=>c.record_id),[all[0],all[1],all[1],all[2]]);
 assert.ok(f.sleeps.includes(61000));assert.match(f.$('sms-read-state').textContent,/已将 3 条/);
}
{
 // A second failure on the same record stops; earlier marks stay, nothing further is sent.
 const all=[smsId(1),smsId(2),smsId(3)];let attempts=0;
 const f=fixture(async c=>{if(c.op==='inbox')return inbox(all,c.after);if(c.record_id===all[1])throw attempts++===0?rateLimited():Error('offline');return {ok:true};});
 await f.manager.markAllRead();
 assert.deepEqual(f.commands.filter(c=>c.op==='notification_read').map(c=>c.record_id),[all[0],all[1],all[1]]);
 assert.match(f.$('sms-read-state').textContent,/已标记 1 条.*offline/);assert.equal(f.$('sms-read-all').disabled,false);
}
for(const error of [Error('offline'),Object.assign(Error('denied'),{coreCode:'denied'}),
 Object.assign(Error('busy'),{coreCode:'busy'}),Object.assign(Error('forbidden'),{httpStatus:403})]){
 const f=fixture(async c=>{if(c.op==='inbox')return inbox([id,other],null);throw error;});
 await f.manager.markAllRead();
 assert.deepEqual(f.commands.filter(c=>c.op==='notification_read').map(c=>c.record_id),[id]);
 assert.deepEqual(f.sleeps,[]);
 assert.match(f.$('sms-read-state').textContent,/没有全部完成.*已标记 0 条/);
 assert.ok(f.$('sms-read-state').textContent.includes(error.message));
 assert.equal(f.$('sms-read-all').disabled,false);
}
for(const ack of [undefined,null,{},{ok:false},{ok:'true'}]){
 const seen=[];
 const f=fixture(async c=>c.op==='inbox'?inbox([id,other,smsId(3)],null):c.record_id===id?{ok:true}:ack);
 f.manager.onRead=value=>seen.push(value);
 await f.manager.markAllRead();
 assert.deepEqual(seen,[id]);
 assert.deepEqual(f.commands.filter(c=>c.op==='notification_read').map(c=>c.record_id),[id,other]);
 assert.deepEqual(f.sleeps,[1000]);
 assert.match(f.$('sms-read-state').textContent,/没有全部完成.*已标记 1 条.*未确认/);
}
{
 let attempts=0;
 const f=fixture(async c=>{if(c.op==='inbox')return inbox([id],null);if(!attempts++)throw rateLimited();return {ok:false};});
 await f.manager.markAllRead();
 assert.deepEqual(f.sleeps,[61000]);
 assert.equal(attempts,2);
 assert.match(f.$('sms-read-state').textContent,/已标记 0 条.*未确认/);
}
{
 // Logout during the rate-limit wait abandons the run without another request or status text.
 const all=[smsId(1),smsId(2)];let f;
 f=fixture(async c=>{if(c.op==='inbox')return inbox(all,c.after);if(c.record_id===all[0])throw rateLimited();return {ok:true};});
 const original=f.manager.sleep;f.manager.sleep=async ms=>{if(ms===61000)f.manager.reset();return original(ms);};
 await f.manager.markAllRead();
 assert.deepEqual(f.commands.filter(c=>c.op==='notification_read').map(c=>c.record_id),[all[0]]);
 assert.equal(f.$('sms-read-state').textContent,'');assert.equal(f.manager.reading,false);
}
for(const malformed of [{},{messages:[{id:'bad'}]},{messages:Array(17).fill({id})}]){
 const f=fixture(async c=>c.op==='inbox'?malformed:{});await f.manager.markAllRead();
 assert.equal(f.commands.filter(c=>c.op==='notification_read').length,0);assert.match(f.$('sms-read-state').textContent,/没有全部完成/);
}
{
 // Endless paging is bounded.
 const f=fixture(async c=>c.op==='inbox'?{messages:Array.from({length:16},(_,n)=>({id:smsId(n)})),cursor:{db_epoch:id,seq:'1'}}:{});await f.manager.markAllRead();
 assert.equal(f.commands.filter(c=>c.op==='inbox').length,64);assert.equal(f.commands.filter(c=>c.op==='notification_read').length,0);assert.match(f.$('sms-read-state').textContent,/短信过多/);
}
{
 // Second click while running is ignored; logout/reset abandons the run without writing state.
 const gate=deferred();const f=fixture(async c=>c.op==='inbox'?gate.promise:{});
 const pending=f.manager.markAllRead();await f.manager.markAllRead();assert.equal(f.commands.filter(c=>c.op==='inbox').length,1);assert.equal(f.$('sms-read-all').disabled,true);
 f.manager.reset();assert.equal(f.$('sms-read-all').disabled,false);gate.resolve(inbox([smsId(1)],null));await pending;
 assert.equal(f.commands.filter(c=>c.op==='notification_read').length,0);assert.equal(f.$('sms-read-state').textContent,'');assert.equal(f.manager.reading,false);
}
console.log('sms mark-all-read checks passed');
