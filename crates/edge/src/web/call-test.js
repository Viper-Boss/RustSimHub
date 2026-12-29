// SPDX-License-Identifier: AGPL-3.0-only
// A user click authorizes one fixed 10010 call. No retry, resume or lease renewal.
const OBSERVE_MS=2000;
const HOLD_MS=8000;
const PREFLIGHT_MS=25000;

export async function archiveEndedOperation({pending,request,archivePending,setPending,current}){
 current();
 if(pending?.type!=='call'||!['dial','hangup'].includes(pending.action)||!pending.submit_started)throw Error('只能归档已提交且已结束的不确定呼叫');
 const result=await request({op:'call_operation',operation_id:pending.id});current();const operation=result.operation;
 // The public operation response deliberately omits action and payload.
 if(operation?.id!==pending.id||!['unknown','submitting'].includes(operation.state)||!operation.call_id)throw Error('当前操作不符合归档条件；请查询结果');
 const status=await request({op:'call_status'});current();if(status.available!==true||status.active_calls!==0)throw Error('仍有未结束或未确认的呼叫，不能归档');
 const call=await request({op:'call_detail',call_id:operation.call_id});current();
 const ended=call.state==='ended'&&call.availability==='observed';
 // A Core restart invalidates current availability but preserves the last
 // observed modem state. Terminal state 7 is history, never authority for a
 // new modem action; the fresh empty catalogue above is also required.
 const previouslyEnded=call.state==='reconciling'&&call.availability==='reconciling'&&call.modem_state===7;
 if(call.id!==operation.call_id||!(ended||previouslyEnded))throw Error('尚未确认这笔呼叫已结束，不能归档');
 await archivePending({...pending,state:operation.state,ended_call_id:operation.call_id,manual_archive:true});current();
 await setPending(null);current();
}
function matchingLease(result,line){
 const l=result?.lease;
 return l&&l.call_id===result.operation?.call_id&&typeof l.call_id==='string'&&l.call_id.length>0&&l.line===line&&Number.isSafeInteger(l.generation)&&l.generation>0&&/^[a-f0-9]{64}$/.test(l.boot)&&Number.isInteger(l.expires_in_seconds)&&l.expires_in_seconds>0&&l.expires_in_seconds<=30?l:null;
}
function liveCalls(status,line){
 if(status.available!==true||!Array.isArray(status.live_calls)||status.live_calls.length>64)throw Error('当前设备未提供可确认的实时呼叫目录，请更新后再测试');
 const seen=new Set();
 for(const call of status.live_calls){
  if(!call||typeof call.id!=='string'||!/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i.test(call.id)||seen.has(call.id)||call.line!==line||call.availability!=='observed'||!Number.isInteger(call.modem_state)||call.modem_state<0||call.modem_state>7)throw Error('实时呼叫目录已变化，未自动接听');
  seen.add(call.id);
 }
 return status.live_calls;
}
function observedCall(status,lease){
 if(status?.available!==true)throw Error('电话状态暂未确认');
 if(status.live_calls===undefined||lease.line===undefined)return undefined;
 const calls=liveCalls(status,lease.line);
 if(status.active_calls!==calls.filter(call=>call.modem_state!==7).length)throw Error('电话数量尚未确认');
 return calls.find(call=>call.id===lease.call_id)||null;
}
function matchesCall(call,lease,state,modemState){
 return call?.id===lease.call_id&&(lease.line===undefined||call.line===lease.line)&&
  call.availability==='observed'&&call.state===state&&call.modem_state===modemState;
}
export class CallTest {
 constructor(options){Object.assign(this,options);this.env=options.env||globalThis;this.running=false;this.lease=null;}
 say(text){this.notify(text,this.running);}
 now(){return this.env.performance?.now()??Date.now();}
 check(){if(this.cancelled)throw Error('测试已停止');}
 async step(promise){const value=await Promise.race([promise,this.aborted]);this.check();return value;}
 async pause(ms){await this.step(new Promise(resolve=>{this.waitTimer=this.env.setTimeout(resolve,ms);}));}
 async observedEnded(lease,current=()=>true){
  try{
   const status=await this.request({op:'call_status'});if(!current())return false;
   const live=observedCall(status,lease);
   if(live)return matchesCall(live,lease,'ended',7);
   const call=await this.request({op:'call_detail',call_id:lease.call_id});
   return current()&&matchesCall(call,lease,'ended',7);
  }
  catch{return false;}
 }
 async confirmEnded(lease){
  // Read-only reconciliation may lag the single hangup response. Bound the
  // whole observation, including stalled HTTP; never submit another hangup.
  let expired=false,timer;
  const timeout=new Promise(resolve=>{timer=this.env.setTimeout(()=>{expired=true;resolve(false);},3000);});
  const observing=(async()=>{
   for(let attempt=0;attempt<3&&!expired;attempt++){
    if(await this.observedEnded(lease,()=>!expired))return true;
    if(attempt<2&&!expired)await new Promise(resolve=>this.env.setTimeout(resolve,750));
   }
   return false;
  })();
  try{return await Promise.race([observing,timeout]);}
  finally{expired=true;this.env.clearTimeout(timer);}
 }
 async incomingCall(line,initial){
  const before=new Set(liveCalls(initial,line.line).map(call=>call.id));
  // Local preparation has no server session, ticket or PCM. A remote
  // preconnection has an absolute 30s limit, so it waits for the ringing.
  await this.step(this.audio.prime(this.stream));
  this.deadlineTimer=this.env.setTimeout(()=>{this.error='等待来电超时，未接听任何电话';void this.stop();},120000);
  this.say('声音已准备好，请用另一部手机拨入；两分钟内自动接听一次新来电');
  while(true){
   const status=await this.step(this.request({op:'call_status'}));
   const current=await this.step(this.request({op:'line_status'}));
   if(current.status!=='ready'||current.line!==line.line)throw Error('SIM 线路已变化，未自动接听');
   const calls=liveCalls(status,line.line),incoming=calls.filter(call=>!before.has(call.id)&&call.direction===1&&call.state==='ringing_in'&&call.modem_state===3);
   if(incoming.length===1&&status.active_calls===1){
    const call=await this.step(this.request({op:'call_detail',call_id:incoming[0].id}));
    if(call.id!==incoming[0].id||call.line!==line.line||call.availability!=='observed'||call.direction!==1||call.state!=='ringing_in'||call.modem_state!==3)throw Error('来电状态已变化，未自动接听');
    this.env.clearTimeout(this.deadlineTimer);
    await this.step(this.audio.preanswer(this.context(null),{stream:this.stream}));
    return call;
   }
   if(status.active_calls!==0)throw Error('出现其他或多个呼叫，未自动接听，请先结束后重试');
   await this.pause(3000);
  }
 }
 flags(){return this.incoming?{test_incoming:true}:{test10010:true};}
 async start(mode='outgoing'){
  if(this.running)return;
  if(!['outgoing','incoming'].includes(mode))return;
  this.incoming=mode==='incoming';
  this.outcome=null;
  const generation=(this.generation||0)+1;this.generation=generation;
  this.running=true;this.cancelled=false;this.finishing=null;this.lease=null;this.stream=null;this.dialStarted=false;this.error=null;this.endedObserved=false;this.callActiveAt=null;this.audioDelayMs=null;this.uncertainDial=null;
  this.aborted=new Promise((_,reject)=>{this.abort=()=>reject(Error('测试已停止'));});this.aborted.catch(()=>{});
  this.say('正在准备测试，请允许麦克风…');
  try{
   // Ask before dialing so a slow permission prompt cannot consume the call.
   const input=this.audio.input().then(stream=>{if(this.cancelled||generation!==this.generation){for(const track of stream.getTracks())track.stop();}else this.stream=stream;return stream;});
   await this.step(input);await this.step(this.login());
   const old=this.getPending();
   if(old){
    const result=await this.step(this.request({op:old.type==='call'?'call_operation':'sms_operation',operation_id:old.id}));
    const state=old.type==='call'?result.operation?.state:result.state;
    if(!['submitted','cancelled'].includes(state)&&!(state==='prepared'&&!old.submit_started)){
     if(old.type==='call'&&old.action==='hangup'&&state==='prepared'){
      const cancelled=await this.step(this.request({op:'cancel_prepared_call',operation_id:old.id}));
      if(cancelled.operation?.state!=='cancelled')throw Error('旧挂断的撤销结果未确认；不会再次拨号');
     }else{
     // An old hangup may stay uncertain across a Core restart. Keep its receipt
     // instead of resubmitting it; only an exact, currently observed ended call
     // permits a NEW user-requested test. Unknown dial/SMS still block.
     const callId=result.operation?.call_id;
     if(old.type!=='call'||old.action!=='hangup'||!callId||!['prepared','submitting','unknown'].includes(state)||typeof this.archivePending!=='function'||!await this.step(this.observedEnded({call_id:callId})))throw Error('上一笔操作结果未确认；请在手动调试中查询，不会再次拨号');
     await this.step(this.archivePending({...old,state,ended_call_id:callId}));
     }
    }
    if(old.prior_operation){
     if(typeof this.archivePending!=='function')throw Error('不确定拨号记录尚未保存，不能开始新测试');
     await this.step(this.archivePending({...old,cleanup_receipt:true}));
    }
    await this.step(this.setPending(null));
   }
   const status=await this.step(this.request({op:'call_status'}));
   if(status.available!==true||status.active_calls!==0)throw Error('设备有未结束或未确认的呼叫，请先结束它');
   const line=await this.step(this.request({op:'line_status'}));
   if(line.status!=='ready')throw Error('SIM 尚未就绪');
   let target=null,preflightUntil=null,nextHold=Infinity;
   if(this.incoming)target=await this.incomingCall(line,status);
   else{
    this.say('正在提前连接加密声音，完成后自动拨打 10010…');
    // The device expires a preconnection regardless of polling. Start the
    // local budget before negotiation, with time left for cleanup.
    preflightUntil=this.now()+PREFLIGHT_MS;
    await this.step(this.audio.connect(this.context(null),{stream:this.stream}));
    nextHold=this.now()+HOLD_MS;
   }
   const checkPreflight=()=>{
    if(preflightUntil!==null&&this.now()>=preflightUntil)throw Error('声音预连接已到期，未启用通话声音');
   };
   checkPreflight();
   const action=this.incoming?'accept':'dial';
   const prepared=await this.step(this.request({op:'prepare_call',line_epoch:line.line,idempotency_key:this.env.crypto.randomUUID(),action,call_id:target?.id||null,payload:this.incoming?'':'10010'}));
   if(prepared.operation?.state!=='prepared'||this.incoming&&prepared.operation.call_id!==target.id)throw Error('测试操作未准备成功');
   const pending={type:'call',action,id:prepared.operation.id,state:'prepared',submit_started:false,...this.flags()};
   await this.step(this.setPending({...pending}));
   // Durable marker precedes the only submission, including lost replies/reload.
   checkPreflight();pending.submit_started=true;await this.step(this.setPending({...pending}));checkPreflight();
   // Keep the 30-second device limit; reserve 3 seconds for one hangup and
   // observer confirmation instead of racing lease expiry at second 30.
   this.dialStarted=true;this.deadline=this.now()+27000;
   this.deadlineTimer=this.env.setTimeout(()=>{void this.stop();},27000);
   this.say(this.incoming?'正在接听本次新来电，约30秒后自动结束…':'正在拨打 10010，约 30 秒后自动结束…');
   const result=await this.step(this.request({op:'submit_call',operation_id:pending.id,lease:null,urgent:false}));
   // An uncertain dial may still own a valid lease. Retain only the exact
   // returned call binding for one bounded hangup, never to dial again or open PCM.
   this.lease=matchingLease(result,line.line);
   if(this.incoming&&(result.operation?.id!==pending.id||this.lease?.call_id!==target.id))this.lease=null;
   if(this.lease)this.onLease(this.lease);
   pending.state=this.incoming&&!this.lease?'unknown':result.operation?.state||'unknown';await this.step(this.setPending({...pending}));
   if(pending.state!=='submitted'||!this.lease){this.uncertainDial={...pending};throw Error(this.incoming?'接听结果未确认；不会再次接听，请查询当前操作':'拨号结果未确认；不会重拨，请查询当前操作');}
   while(true){
    checkPreflight();
    let call;
    try{
     const status=await this.step(this.request({op:'call_status'}));
     call=observedCall(status,this.lease);
     // Older controllers did not include their live entries in the reply.
     if(call===undefined)call=await this.step(this.request({op:'call_detail',call_id:this.lease.call_id}));
    }catch(error){
     if(this.cancelled||error?.httpStatus!==429&&error?.coreCode!=='busy')throw error;
     this.say('电话状态读取繁忙，稍后核对本次通话…');
     await this.pause(Math.min(5000,Math.max(0,(preflightUntil??this.deadline)-this.now())));
     continue;
    }
    checkPreflight();
    if(matchesCall(call,this.lease,'active',4)){this.callActiveAt=this.now();break;}
    if(matchesCall(call,this.lease,'ended',7))throw Error('电话已结束，未连接声音');
    if(this.now()>=nextHold&&preflightUntil-this.now()>7000){
     await this.step(this.audio.hold());nextHold=this.now()+HOLD_MS;
    }
    this.say(this.incoming?'正在等待接听确认…':'声音已准备好，等待 10010 接通…');
    await this.pause(Math.min(OBSERVE_MS,Math.max(0,(preflightUntil??this.deadline)-this.now())));
   }
   this.say('已接通，正在自动连接声音…');
   await this.step(this.audio.start(this.context(this.lease),{stream:this.stream}));
   this.audioDelayMs=this.now()-this.callActiveAt;
   while(true){
    const left=Math.max(0,Math.ceil((this.deadline-this.now())/1000));
    this.say(this.audio.state==='active'?`声音已连接 · ${left} 秒后自动结束`:'声音已中断；正在结束本次测试');
    if(this.audio.state!=='active'){
     this.endedObserved=await this.step(this.observedEnded(this.lease));
     if(this.endedObserved)break;
     throw Error('声音提前中断'+(this.audio.lastMessage?'：'+this.audio.lastMessage:''));
    }
    await this.pause(1000);
   }
  }catch(error){if(!this.cancelled)this.error=error.message||'测试失败';}
  finally{await this.finish(true);}
 }
 stop(hangup=true){if(!this.running)return Promise.resolve();this.cancelled=true;this.abort();return this.finish(hangup);}
 finish(hangup){
  if(this.finishing)return this.finishing;
  this.finishing=(async()=>{
   this.env.clearTimeout(this.waitTimer);this.env.clearTimeout(this.deadlineTimer);
   const lease=this.lease;this.lease=null;this.onLease(null);
   if(this.stream)for(const track of this.stream.getTracks())track.stop();this.stream=null;
   // Close the microphone immediately; server cleanup must not delay this.
   const closing=this.audio.stop();
   let confirmed=this.endedObserved,alreadyEnded=confirmed;
   if(hangup&&lease){
    if(!confirmed)try{
    this.say('正在挂断并关闭声音…');
    const prepared=await this.request({op:'prepare_call',line_epoch:lease.line,idempotency_key:this.env.crypto.randomUUID(),action:'hangup',call_id:lease.call_id,payload:''});
    if(prepared.operation?.state!=='prepared')throw Error('挂断未准备成功');
    const pending={type:'call',action:'hangup',id:prepared.operation.id,state:'prepared',submit_started:true,...this.flags()};
    if(this.uncertainDial)pending.prior_operation=this.uncertainDial;
    await this.setPending({...pending});
    const result=await this.request({op:'submit_call',operation_id:pending.id,lease,urgent:true});
    pending.state=result.operation?.state||'unknown';await this.setPending({...pending});
   }catch{ /* Never retry an uncertain submit. The unrenewed Core lease expires. */ }
    // A rejected prepare or a lost submit reply must not skip read-only proof.
    if(!confirmed)confirmed=await this.confirmEnded(lease);
   }
   await closing;this.running=false;
   this.outcome={uncertain:this.dialStarted&&!confirmed,failed:!!this.error};
   const cleanup=this.dialStarted&&!confirmed?'；挂断尚未确认，设备租约到期后清理，请勿立即重拨':'';
   const ended=alreadyEnded?'电话已结束':'电话已挂断';
   // A successful dial submission and hangup do not prove the call connected.
   // Keep the no-ACTIVE outcome explicit even when the deadline stops the run.
   const outcome=this.error?'测试停止：'+this.error+(confirmed?'；'+ended:''):this.dialStarted&&!Number.isFinite(this.callActiveAt)?'测试结束：未观察到电话接通，未启用通话声音'+(confirmed?'；'+ended:''):confirmed?'测试已结束，'+ended:'测试已停止';
   this.say(outcome+cleanup+(Number.isFinite(this.audioDelayMs)?`；观察接通后接音 ${(this.audioDelayMs/1000).toFixed(1)} 秒`:''));
   this.error=null;
  })();return this.finishing;
 }
}
