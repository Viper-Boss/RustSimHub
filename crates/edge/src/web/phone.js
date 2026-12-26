// SPDX-License-Identifier: AGPL-3.0-only
// Daily controls use the same durable operation journal, lease and AudioLink.
// Polling only observes/renews this client's lease; it never dials or answers.
// Sound that breaks during a call is connected again while this client still
// controls that call. Every attempt passes the same checks as the button.
const POLL_MS=4000;
const ANSWER_CHECK_MS=350;
const FAST_ANSWER_MS=10500;
const HOLD_MS=8000;
const PREFLIGHT_MS=25000;
const NUMBER_MS=8000;
const OVERLOAD_BACKOFF_MS=10000;
const RECOVERY_TRIES=8;
const RECOVERY_WAIT_MS=2000;
const RECOVERY_LIMIT_MS=60000;

const uuid=value=>typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
const states=['prepared','submitting','submitted','cancelled','unknown'];
const terminal=value=>['submitted','cancelled'].includes(value?.state);
const actionLabels={dial:'拨号',accept:'接听',reject:'拒接',hangup:'挂断',dtmf:'发送按键'};
const names={outgoing_pending:'正在发起',dialing:'正在拨号',ringing_out:'对方响铃',ringing_in:'来电响铃',active:'通话中',held:'保持中',waiting:'等待中',ended:'已结束'};
function operation(result,id,line){
 const op=result?.operation;
 if(!uuid(op?.id)||op.id!==id||!states.includes(op.state)||!Number.isSafeInteger(op.line)||op.line<=0||line!==undefined&&op.line!==line||op.call_id!==null&&!uuid(op.call_id))throw Error('通话操作响应不匹配，请查询原操作');
 return op;
}
export { operation as checkedCallOperation };
function boundLease(value,call,line){
 return value&&value.call_id===call&&value.line===line&&/^[a-f0-9]{64}$/.test(value.boot)&&Number.isSafeInteger(value.generation)&&value.generation>0&&Number.isInteger(value.expires_in_seconds)&&value.expires_in_seconds>0&&value.expires_in_seconds<=30?{...value}:null;
}
function temporaryReadError(error){
 return error?.coreCode==='busy'||[429,502,503,504].includes(error?.httpStatus)||
  error?.name==='AbortError'||error instanceof TypeError;
}
export class DailyPhone {
 constructor(options){
  Object.assign(this,options);this.env=options.env||globalThis;this.ensureSession=options.ensureSession||(()=>Promise.resolve());this.$=id=>this.document.getElementById(id);this.generation=0;this.action=0;this.enabled=false;this.working=false;this.managing=false;this.calls=[];
  this.$('phone-dial').onclick=()=>this.run(()=>this.begin('dial'));
  this.$('phone-hangup').onclick=()=>this.hangup();
  this.$('phone-refresh').onclick=()=>void this.refresh().catch(error=>this.say(error.message));
  this.$('phone-missed-ack').onclick=()=>this.run(()=>this.acknowledgeMissed());
  this.$('phone-query').onclick=()=>this.run(()=>this.query());
  this.$('phone-close').onclick=()=>this.run(()=>this.close());
  this.$('phone-connect').onclick=()=>this.run(()=>this.connect());
  this.$('phone-tone-send').onclick=()=>{
   const key=this.$('phone-tone').value.toUpperCase();
   return this.run(()=>this.begin('dtmf',this.lease?.call_id,key));
  };
  if(this.reviewContext){
   this.$('phone-manual-kind').onchange=()=>this.renderManual();
   this.$('phone-manual-prepare').onclick=()=>this.run(()=>this.prepareManual());
   this.$('phone-manual-submit').onclick=()=>this.run(()=>this.submitManual());
   this.$('phone-manual-cancel').onclick=()=>this.run(()=>this.cancelManual());
  }
  this.audio.onlost=()=>this.soundLost();
  this.$('phone-muted').onchange=()=>{this.audio.mute(this.$('phone-muted').checked);this.render();};
  this.$('phone-play').onclick=()=>void this.audio.play().catch(()=>this.say('浏览器暂停播放，请检查声音设备'));
  this.render();
 }
 now(){return this.env.performance?.now()??Date.now();}
 current(g,a){if(!this.enabled||g!==this.generation||a!==undefined&&a!==this.action)throw Error('本次电话操作已停止');}
 loseControl(message){
  this.lease=null;this.managing=false;this.confirmedControl=false;this.setLease(null);
  this.clearLeaseTimers();
  void this.closeMedia();
  if(message)this.say(message);
  this.render();
 }
 activeRef(){return this.getActiveCall?.()||this.activeCallRef||null;}
 async saveActiveCall(value,g,a){
  this.activeCallRef=value;
  if(this.setActiveCall){this.current(g,a);await this.setActiveCall(value,()=>this.current(g,a));this.current(g,a);}
 }
 leaseRemainingMs(){
  if(!this.lease)return 0;
  return this.lease.expires_in_seconds*1000-(this.now()-this.lastRenew);
 }
 leaseRenewalDue(){
  if(!this.lease)return false;
  const ttl=this.lease.expires_in_seconds*1000;
  const elapsed=this.now()-this.lastRenew;
  const remaining=ttl-elapsed;
  return remaining<=10_000 || elapsed>=Math.min(8000,Math.floor(ttl/2));
 }
 clearLeaseTimers(){
  this.env.clearTimeout?.(this.renewTimer);
  this.env.clearTimeout?.(this.expiryTimer);
  this.renewTimer=this.expiryTimer=null;
 }
 expireControl(){
  if(!this.lease||this.hasLiveLease())return false;
  this.loseControl('通话控制已到期，声音已关闭。请查询原通话操作。');
  return true;
 }
 scheduleLeaseRenewal(){
  this.clearLeaseTimers();
  if(!this.enabled||!this.lease||this.expireControl()||!this.env.setTimeout)return;
  const remaining=this.leaseRemainingMs();
  const expected=this.lease,g=this.generation;
  // Expiry is independent of refresh, in-flight renewal and HTTP backoff.
  // A timer queued before a successful renewal must not stop the new lease.
  const current=()=>this.enabled&&g===this.generation&&this.lease===expected;
  this.expiryTimer=this.env.setTimeout(()=>{
   if(current())this.expireControl();
  },Math.ceil(remaining));
  if(!this.confirmedControl)return;
  const ttl=this.lease.expires_in_seconds*1000;
  const wait=remaining<=10_000?0:Math.max(0,Math.min(remaining-10_000,Math.min(8000,Math.floor(ttl/2))));
  this.renewTimer=this.env.setTimeout(()=>{
   if(!current())return;
   this.renewTimer=null;
   if(this.confirmedControl&&this.now()>=this.nextPollAt){
    void this.renewLeaseIfDue(g);
   }
  },wait);
 }
 async renewLeaseIfDue(g,rethrowTemporary=false,force=false){
  if(!this.enabled||g!==this.generation||!this.lease||this.expireControl())return;
  if(!this.token()||!this.confirmedControl||this.renewing===this.lease)return;
  if(!force&&!this.leaseRenewalDue())return;
  const old=this.lease,requestedAt=this.now();this.renewing=old;
  try{
   const result=await this.request({op:'renew_call',lease:old});
   if(!this.enabled||g!==this.generation||this.lease!==old||this.expireControl())return;
   const renewed=boundLease(result.lease,old.call_id,old.line);
   if(!renewed||renewed.boot!==old.boot||renewed.generation!==old.generation){
    this.loseControl('控制租约失去确认；声音已关闭');return;
   }
   this.lease=renewed;this.setLease(renewed);this.lastRenew=requestedAt;
   this.scheduleLeaseRenewal();
  }catch(error){
   if(!this.enabled||g!==this.generation||this.lease!==old||this.expireControl())return;
   this.backoff(error);
   if(rethrowTemporary&&temporaryReadError(error)&&this.hasLiveLease())throw error;
   if(!temporaryReadError(error)||!this.hasLiveLease())this.loseControl('控制租约失去确认；声音已关闭');
  }finally{if(this.renewing===old)this.renewing=null;}
 }
 observeCallStatus(status){
  // Older controllers omit control_api. The current Core explicitly reports
  // false when the live catalogue can be read but calls cannot be controlled.
  const hold=status?.available!==true?'电话状态暂未确认，请稍后刷新':status.control_api===false?'电话只读，设备未启用通话控制':'';
  if(hold===(this.controlHold||''))return;
  this.controlHold=hold;
  this.observedFingerprint=null;
  if(this.enabled&&!this.working&&!this.managing){
   this.say(hold||'电话状态已更新，请核对当前通话。');
   this.render();
  }
 }
 say(text){this.$('phone-state').textContent=text;}
 token(){return this.context(null)?.token;}
 hasLiveLease(){return !!this.lease&&this.now()-this.lastRenew<this.lease.expires_in_seconds*1000;}
 stopAnswerWatch(){
  if(this.answerTimer!=null)this.env.clearInterval(this.answerTimer);
  this.answerTimer=null;
 }
 watchAnswer(){
  this.stopAnswerWatch();
  if(this.audioAttempted||!this.stream||!this.confirmedControl)return;
  const {call_id,line}=this.lease,started=this.now();
  // Incoming calls prime a local microphone without a remote preconnection.
  // Give that stream the same bounded wait, including during status backoff.
  const until=this.preflightUntil??=started+PREFLIGHT_MS;
  let reading=false,next=started;
  const waiting=()=>this.answerTimer===timer&&this.enabled&&this.token()&&this.confirmedControl&&
   this.lease?.call_id===call_id&&this.lease.line===line&&this.hasLiveLease()&&
   this.stream&&!this.audioAttempted&&this.now()<until;
  // Keep the normal line, lease and media checks on their own cadence. A
  // read-only hint can wake refresh sooner, never authorize audio by itself.
  const timer=this.env.setInterval(async()=>{
   if(this.answerTimer!==timer)return;
   if(!waiting()){this.stopAnswerWatch();this.expirePreflight();return;}
   const now=this.now();
   if(reading||this.polling||this.working||this.blocked()||this.pollWhen?.()===false||now<this.nextPollAt||now<next)return;
   reading=true;
   next=now+(now-started>=FAST_ANSWER_MS?3*ANSWER_CHECK_MS:0);
   try{
    const status=await this.request({op:'call_status'});
    if(!waiting()||this.now()<this.nextPollAt)return;
    const own=Array.isArray(status?.live_calls)&&status.live_calls.find(call=>call?.id===call_id&&call.line===line);
    if(status?.available===true&&own?.availability==='observed'&&
       (own.modem_state===4&&own.state==='active'||own.modem_state===7))await this.refresh();
   }catch(error){
    if(waiting())this.backoff(error);
   }finally{reading=false;}
  },ANSWER_CHECK_MS);
  this.answerTimer=timer;
 }
 stopRecovery(){this.env.clearInterval?.(this.recovery?.timer);this.recovery=null;}
 // After a network change: bounded in tries and time, and over as soon as the
 // call, its control or this page's wish for sound ends.
 soundLost(){
  if(!this.enabled||!this.confirmedControl||!this.hasLiveLease())return;
  this.stopRecovery();
  if(this.stream)for(const track of this.stream.getTracks())track.stop();
  this.stream=null;
  const recovery=this.recovery={id:this.lease.call_id,tries:0,until:this.now()+RECOVERY_LIMIT_MS,next:this.now()};
  recovery.timer=this.env.setInterval(()=>void this.recoverSound(recovery),500);
  this.say('声音中断，网络恢复后会自动重新连接，不会重新拨号。');
  void this.recoverSound(recovery);
 }
 async recoverSound(recovery){
  if(this.recovery!==recovery)return;
  if(!this.enabled||!this.confirmedControl||!this.hasLiveLease()||this.lease.call_id!==recovery.id||this.audio.state==='active')return this.stopRecovery();
  if(this.now()>=recovery.until||recovery.tries>=RECOVERY_TRIES){
   this.stopRecovery();this.say('声音没有自动恢复。电话可能仍在进行，请检查网络后点「连接声音」。');this.render();return;
  }
  if(this.working||this.blocked()||this.polling||this.now()<recovery.next||this.now()<this.nextPollAt)return;
  ++recovery.tries;
  let microphone=true;
  await this.run(async()=>{
   try{await this.connect(recovery);}
   catch(error){microphone=!['NotAllowedError','NotFoundError','NotReadableError'].includes(error?.name);throw error;}
  });
  if(this.recovery!==recovery)return;
  if(this.audio.state==='active'){this.stopRecovery();this.say('声音已自动恢复');}
  else if(!microphone){this.stopRecovery();this.say('浏览器没有再次允许使用麦克风。电话可能仍在进行，请点「连接声音」。');}
  else{recovery.next=this.now()+RECOVERY_WAIT_MS;this.say('声音中断，正在等待网络恢复。电话没有重新拨号。');}
 }
 closeMedia(recovery=null){this.stopAnswerWatch();if(!recovery||recovery!==this.recovery)this.stopRecovery();if(this.stream)for(const track of this.stream.getTracks())track.stop();this.stream=null;this.preflightUntil=null;
  const banner=this.$('phone-audio-state');
  if(banner){banner.textContent='';banner.classList?.remove('call-audio-status');}
  return this.audio.stop();}
 // Silence at the start of this call, or '' when it was not measured.
 soundDelay(){
  const id=this.lease?.call_id,heard=this.audio.heardAt,since=mark=>mark?.id===id&&heard>=mark.at?((heard-mark.at)/1000).toFixed(1)+' 秒':'';
  const active=heard==null||!id?'':since(this.activeSeen);
  if(!active)return '';
  const clicked=since(this.answered);
  return '接通到出声 '+active+(clicked?' · 点接听到出声 '+clicked:'');
 }
 expirePreflight(){
  if(this.audioAttempted||!['ready','primed'].includes(this.audio.state)||this.preflightUntil==null||this.now()<this.preflightUntil)return false;
  this.audioAttempted=true;void this.closeMedia();
  this.say('尚未接通，已释放麦克风。接通后请点「连接声音」。');this.render();return true;
 }
 backoff(error){if(error?.httpStatus===429)this.nextPollAt=this.now()+OVERLOAD_BACKOFF_MS;}
 reset(){
  this.enabled=false;++this.generation;++this.action;this.working=false;this.managing=false;this.confirmedControl=false;this.connectedCall=null;this.lease=null;this.activeCallRef=null;this.renewing=null;this.setLease(null);this.calls=[];this.snapshot=null;this.polling=null;this.audioAttempted=false;this.observedFingerprint=null;this.number=null;this.numberRead=null;this.nextPollAt=0;this.manualDraft=null;
  this.clearLeaseTimers();
  this.env.clearInterval(this.timer);void this.closeMedia();this.say('请先登录，来电会在这里显示。');this.render();
 }
 start(){
  this.reset();this.enabled=true;this.say(this.controlHold||'已登录，等待来电或输入号码拨号。');
  const poll=()=>{
   if(this.expireControl())return;
   if(this.pollWhen?.()===false)return;
   if(this.lease&&this.confirmedControl&&this.now()>=this.nextPollAt)void this.renewLeaseIfDue(this.generation);
   if(!this.working)this.expirePreflight();
   if(this.now()>=this.nextPollAt)void this.refresh().catch(error=>this.say(error.message));
  };
  this.timer=this.env.setInterval(poll,POLL_MS);poll();this.render();
 }
 async run(fn){
  if(this.working)return;
  if(!this.enabled||!this.token()){this.say('请先登录');return;}
  if(this.blocked()){this.say('其他操作正在进行，请稍后再试');return;}
  const g=this.generation,a=++this.action;this.working=true;this.render();
  try{await fn();}catch(error){if(g===this.generation&&a===this.action){if(!this.managing)void this.closeMedia(this.recovery);this.say(error.message||'操作未确认，请查询原操作');}}
  finally{if(g===this.generation&&a===this.action){this.working=false;this.render();}}
 }
 async requestCurrent(command,g,a){
  // The Core can briefly be reading the SIM for another panel. Retry only
  // side-effect-free observations, never a prepare, submit or lease renewal.
  const read=['line_status','call_status','call_operation'].includes(command.op);
  for(const delay of [0,220,560]){
   if(delay)await new Promise(resolve=>this.env.setTimeout(resolve,delay));
   this.current(g,a);
   try{
    const result=await this.request(command);this.current(g,a);return result;
   }catch(error){
    this.current(g,a);
    if(!read||error?.coreCode!=='busy'||delay===560)throw error;
   }
  }
 }
 async persist(value,g,a){this.current(g,a);await this.setPending(value,()=>this.current(g,a));this.current(g,a);}
 async snapshotNow(g,a){
  const line=await this.requestCurrent({op:'line_status'},g,a);
  if(line.status!=='ready'||!Number.isSafeInteger(line.line)||line.line<=0)throw Error('SIM 尚未就绪');
  let status;
  try{status=await this.requestCurrent({op:'call_status'},g,a);}
  catch(error){
   this.current(g,a);
   this.observeCallStatus({available:false});
   this.onCallStatus?.({available:false});
   throw error;
  }
  this.observeCallStatus(status);
  this.onCallStatus?.(status);
  if(status?.available===false)throw Object.assign(Error('电话状态暂未确认，请稍后刷新'),{coreCode:'busy'});
  if(status?.available!==true||!Array.isArray(status.live_calls)||status.live_calls.length>64)throw Error('电话状态暂未确认，请稍后刷新');
  const seen=new Set();
  for(const call of status.live_calls){
   if(!uuid(call?.id)||seen.has(call.id)||call.line!==line.line||call.availability!=='observed'||![0,1,2].includes(call.direction)||!Number.isInteger(call.modem_state)||call.modem_state<0||call.modem_state>7||!names[call.state])throw Error('实时电话目录已变化，请刷新');
   seen.add(call.id);
  }
  const live=status.live_calls.filter(call=>call.modem_state!==7);
  if(status.active_calls!==live.length)throw Error('电话数量尚未确认，请刷新');
  return {line:line.line,calls:live,all:status.live_calls};
 }
 async detail(id,snapshot,g,a){
  const result=await this.requestCurrent({op:'call_detail',call_id:id},g,a);
  if(result.id!==id||result.line!==snapshot.line||result.availability!=='observed'||typeof result.number!=='string'||result.number.length>256)throw Error('当前呼叫详情已变化，请刷新');
  return result;
 }
 async refresh(){
  if(!this.enabled||!this.token()||this.working||this.blocked()||this.polling)return;
  const g=this.generation,a=this.action,marker={};this.polling=marker;
  try{
   if(this.managing&&this.confirmedControl){await this.ensureSession();this.current(g,a);}
   const snapshot=await this.snapshotNow(g,a);this.current(g,a);this.snapshot=snapshot;this.calls=snapshot.calls;
   const fingerprint=snapshot.calls.map(call=>call.id+':'+call.modem_state).join(',');
   if(fingerprint!==this.observedFingerprint){this.observedFingerprint=fingerprint;this.say(this.controlHold&&!this.lease?this.controlHold:snapshot.calls.length?snapshot.calls.some(call=>call.modem_state===3)?'有来电，请接听或拒接。':snapshot.calls.some(call=>call.modem_state===4)?'电话已接通。':snapshot.calls.some(call=>call.modem_state===5)?'通话保持中。':'正在等待电话接通…':'已登录，当前没有通话。');}
   if(this.lease){
    const own=snapshot.calls.find(call=>call.id===this.lease.call_id);
    if(snapshot.line!==this.lease.line)throw Error('SIM 线路已变化；声音已关闭，请核对原操作');
    if(!own){
     const ended=snapshot.all.find(call=>call.id===this.lease.call_id&&call.modem_state===7);
     if(!ended)throw Error('当前通话失去确认；声音已关闭，请查询原操作');
     this.activeCallRef=null;void this.setActiveCall?.(null);this.loseControl();this.say(this.connectedCall===ended.id?'电话已结束':'通话已结束，未观察到接通。');this.connectedCall=null;
    }else{
     if(!this.hasLiveLease())throw Error('控制租约已到期；声音已关闭');
     if(this.confirmedControl&&this.now()-this.lastRenew>=8000){
      await this.renewLeaseIfDue(g,true);this.current(g,a);
      if(!this.lease)return;
     }
     if(own.modem_state===4&&own.state==='active'){this.connectedCall=own.id;if(!this.audioAttempted)this.activeSeen={id:own.id,at:this.now()};}
     this.expirePreflight();
     // Observation may finish a prepared connection, never request a new microphone.
     if(this.confirmedControl&&own.state==='active'&&own.modem_state===4&&!this.audioAttempted&&
        this.stream&&['ready','primed'].includes(this.audio.state)){
      this.audioAttempted=true;this.stopAnswerWatch();
      try{await this.audio.start(this.context(this.lease),{stream:this.stream});this.current(g,a);}
      catch(error){this.current(g,a);this.say('电话已接通，声音未连接：'+error.message+'；可手动连接声音');}
     }else if(this.audio.state==='ready'&&this.now()>=this.nextHold){
      this.nextHold=this.now()+HOLD_MS;
      try{await this.audio.hold();this.current(g,a);}catch(error){this.current(g,a);this.audioAttempted=true;void this.closeMedia();this.say('尚未接通，已释放麦克风。接通后请点「连接声音」。');}
     }
    }
   }
   const selected=this.lease?this.calls.find(call=>call.id===this.lease.call_id):this.calls[0];
   if(this.number?.id!==selected?.id||this.number?.line!==snapshot.line)this.number=null;
   if(selected&&(this.numberRead?.id!==selected.id||this.now()>=this.numberRead.after)){
    this.numberRead={id:selected.id,after:this.now()+NUMBER_MS};
    try{const info=await this.detail(selected.id,snapshot,g,a);this.current(g,a);this.number={id:info.id,line:info.line,value:info.number};}
    catch(error){this.current(g,a);if(!temporaryReadError(error))throw error;this.backoff(error);}
   }
   if(!selected)this.numberRead=null;
   this.render();
  }catch(error){
   if(g===this.generation&&a===this.action&&this.enabled){
    this.backoff(error);
    if(temporaryReadError(error)&&this.token()&&this.confirmedControl&&this.hasLiveLease()){
     this.calls=[];this.snapshot=null;this.observedFingerprint=null;this.expirePreflight();
     this.say('电话状态暂未更新，正在核对本次通话。');
     this.render();return;
    }
    this.calls=[];this.snapshot=null;this.observedFingerprint=null;
    if(this.lease){this.loseControl();}
    this.say(error.message||'电话状态暂未确认');this.render();
   }
  }finally{if(this.polling===marker)this.polling=null;}
 }
 async slot(g,a,cleanup=false){
  const old=this.getPending();if(!old)return null;
  if(old.type!=='call')throw Error('请先完成或查询短信操作');
  const result=await this.requestCurrent({op:'call_operation',operation_id:old.id},g,a);
  const op=operation(result,old.id,old.line);
  if(terminal(op)&&!old.prior_operation){
   await this.archiveKnown({...old,state:op.state});this.current(g,a);await this.persist(null,g,a);return null;
  }
  if(cleanup&&this.lease&&op.call_id===this.lease.call_id&&old.action!=='hangup')return {...old,state:op.state,call_id:op.call_id};
  throw Error('上一笔电话操作需要查询或关闭，未再次提交');
 }
 async input(g,a){
  if(!this.audioReady())throw Error('此浏览器尚未启用通话声音');
  this.say('请允许麦克风，声音准备完成后才会拨号或接听');
  const stream=await this.audio.input();
  try{this.current(g,a);}catch(error){for(const track of stream.getTracks())track.stop();throw error;}
  this.stream=stream;return stream;
 }
 checkCallTarget(action,target,snapshot){
  if(action!=='hangup'&&this.controlHold)throw Error(this.controlHold);
  if(action==='dial'&&snapshot.calls.length)throw Error('还有未结束的电话，请先处理');
  const call=snapshot.calls.find(row=>row.id===target);
  if(['accept','reject'].includes(action)&&(snapshot.calls.length!==1||this.lease||
    call?.direction!==1||call.modem_state!==3||call.state!=='ringing_in'))
   throw Error('这通来电已变化，请刷新后核对');
  if(['hangup','dtmf'].includes(action)&&(!this.lease||target!==this.lease.call_id||snapshot.line!==this.lease.line||!call))
   throw Error('当前电话控制权未确认');
  if(action==='dtmf'&&(!this.confirmedControl||!this.hasLiveLease()||call.modem_state!==4||call.state!=='active'))
   throw Error('请等待通话接通并确认控制权，再发送按键');
 }
 reviewGuard(context){
  if(context==null||this.reviewContext?.()!==context)throw Error('电话页面已变化，请查询原操作');
 }
 async begin(action,target=null,key='',manual=null){
  const g=this.generation,a=this.action;
  const payload=action==='dial'?this.$('phone-number').value.trim():action==='dtmf'?key:'';
  // Fence one-click starts until dispatch. A submitted call must still receive
  // its lease and keep working in the background, including emergency hangup.
  const starting=manual===null&&(action==='dial'||action==='accept');
  const popup=starting&&action==='accept'&&this.answerContext?.(target);
  const view=starting?(popup||this.reviewContext?.()):null;
  let audioPrepared=false,expectedLine=null;
  if(starting){this.activeSeen=null;this.answered=action==='accept'?{id:target,at:this.now()}:null;}
  const check=()=>{
   if(action==='dtmf'&&(!this.lease||!this.confirmedControl||!this.hasLiveLease())){
    this.loseControl('控制租约已到期；声音已关闭');
    throw Error('控制租约已到期；声音已关闭');
   }
   if(!starting)return;
   if(popup){
    if(this.answerContext(target)!==popup)throw Error('来电已变化，请重新确认');
   }else if(this.reviewContext)this.reviewGuard(view);
   if(action==='dial'&&this.$('phone-number').value.trim()!==payload)throw Error('号码已变化，未拨号');
   if(action==='dial'&&this.preflightUntil!=null&&this.now()>=this.preflightUntil)throw Error('声音准备已到期，未拨号');
   if(audioPrepared){
    const tracks=this.stream?.getAudioTracks?.()||[];
    const wanted=action==='dial'?['ready']:['ready','primed'];
    if(!tracks.length||tracks.some(track=>track.readyState==='ended'||track.stopped===true)||!wanted.includes(this.audio.state)||(this.audio.pc&&['failed','closed','disconnected'].includes(this.audio.pc.connectionState))){
     void this.closeMedia();
     throw Error('通话声音或麦克风已断开，已取消本次操作；请重试或使用手动操作');
    }
   }
  };
  check();
  if(['dial','accept','dtmf'].includes(action)){await this.ensureSession();this.current(g,a);check();}
  if(action==='dial'&&(payload.length>32||!/^\+?[0-9]{3,32}$/.test(payload)))throw Error('请输入有效的拨出号码');
  if(action==='dtmf'&&!/^[0-9ABCD*#]$/.test(payload))throw Error('每次发送一个按键：0–9、*、#、A–D');
  if(action==='dtmf'&&this.lease&&this.confirmedControl&&this.now()-this.lastRenew>=8000){
   await this.renewLeaseIfDue(g);this.current(g,a);check();
  }
  const prior=await this.slot(g,a,action==='hangup');
  let snapshot=action==='dtmf'&&manual===null?{line:this.lease?.line,calls:this.calls}:await this.snapshotNow(g,a);
  this.checkCallTarget(action,target,snapshot);
  expectedLine=snapshot.line;
  if(action==='dial'&&this.confirmDestination&&!this.confirmDestination(payload,expectedLine))throw Error('已取消拨号');
  if(starting){
   check();
   const stream=await this.input(g,a);check();
   await this.ensureSession();this.current(g,a);check();
   if(action==='dial'){
    this.preflightUntil=this.now()+PREFLIGHT_MS;
    this.say('正在连接通话声音…');
    await this.audio.connect(this.context(null),{stream});this.nextHold=this.now();
   }else{
    // Never costs the call: without a connection this is ready for a later one.
    this.preflightUntil=this.now()+PREFLIGHT_MS;
    await this.audio.preanswer(this.context(null),{stream});this.nextHold=this.now()+HOLD_MS;
   }
   audioPrepared=true;
   this.current(g,a);check();snapshot=await this.snapshotNow(g,a);
   if(snapshot.line!==expectedLine){
    void this.closeMedia();
    throw Error('等待期间 SIM 卡或线路已变化，已取消本次操作并释放音频，请重新核对 SIM 卡');
   }
   this.checkCallTarget(action,target,snapshot);
   check();
  }
  if(manual!==null)this.reviewGuard(manual);
  const actual=action==='reject'?'hangup':action;
  let prepared;
  try{prepared=await this.requestCurrent({op:'prepare_call',line_epoch:snapshot.line,idempotency_key:this.env.crypto.randomUUID(),action:actual,call_id:target,payload},g,a);}
  catch(error){if(action==='dtmf'&&error?.coreCode==='busy')throw Error('当前电话服务繁忙，按键未提交，请稍后再按。');throw error;}
  const op=operation(prepared,prepared.operation?.id,snapshot.line);
  if(op.state!=='prepared'||op.call_id!==target)throw Error('电话操作未准备成功');
  const pending={type:'call',action:actual,id:op.id,line:snapshot.line,call_id:op.call_id,state:'prepared',
   submit_started:false,daily_phone:true,...(manual!==null?{manual:true}:{}),
   ...(action==='reject'?{rejection:true}:{}),...(prior?{prior_operation:prior}:{})};
  await this.persist(pending,g,a);
  if(manual!==null){
   const number=this.number?.id===target?this.number.value:null;
   const targetLabel=number||target?.slice(-8)||'';
   this.manualDraft={id:op.id,action,payload,targetLabel};
   this.say('电话操作已准备。核对目标后可确认提交一次。');
   return;
  }
  await this.submitPrepared(action,pending,g,a,check);
 }
 async submitPrepared(action,pending,g,a,check=()=>{}){
  const {id,line,action:actual}=pending;
  check();
  const started={...pending,submit_started:true};
  await this.persist(started,g,a);
  this.manualDraft=null;
  check();
  this.say({dial:'正在拨号…',accept:'正在接听…',reject:'正在拒接…',hangup:'正在挂断…',dtmf:'正在发送按键…'}[action]);
  let result;
  try{result=await this.requestCurrent({op:'submit_call',operation_id:id,lease:action==='reject'?null:this.lease||null,urgent:actual==='hangup'},g,a);}
  catch(error){if(action==='dtmf')throw Error('按键结果未确认，回执已保留。请先查询这次结果。');throw error;}
  const submitted=operation(result,id,line);
  if(pending.call_id!==null&&submitted.call_id!==pending.call_id)throw Error('通话目标回执不匹配，请查询原操作');
  const lease=boundLease(result.lease,submitted.call_id,line),receivedAt=this.now();
  pending={...started,state:submitted.state,call_id:submitted.call_id};await this.persist(pending,g,a);
  if(['dial','accept'].includes(action)&&lease){
   this.lease=lease;this.managing=true;this.setLease(lease);this.lastRenew=receivedAt;this.confirmedControl=submitted.state==='submitted';this.audioAttempted=!!pending.manual||!this.confirmedControl;
   this.watchAnswer();this.scheduleLeaseRenewal();
   if(submitted.state==='submitted')await this.saveActiveCall({...pending,state:'submitted',call_id:submitted.call_id,line},g,a);
   if(!this.lease||this.expireControl())return;
  }
  if(submitted.state!=='submitted'){if(action!=='dtmf')void this.closeMedia();throw Error('本次电话操作结果未确认，请查询；不会自动重试');}
  if(['dial','accept'].includes(action)&&!lease)throw Error('本次控制权尚未确认，请查询原操作；不会再次拨号或接听');
  if(action==='dtmf'){
   await this.archiveKnown(pending);this.current(g,a);
   await this.persist(null,g,a);
   this.say('按键已发送');
  }else if(actual==='hangup'){
   this.loseControl();await this.saveActiveCall(null,g,a);
   this.say(action==='reject'?'来电已拒接':'电话已挂断');
  }else this.say('已提交，正在观察接通状态…');
 }
 async prepareManual(){
  const context=this.reviewContext();
  this.reviewGuard(context);
  const action=this.$('phone-manual-kind').value;
  if(!Object.hasOwn(actionLabels,action))throw Error('请选择有效的通话操作');
  const incoming=this.calls.find(call=>call.direction===1&&call.modem_state===3);
  const target=action==='dial'?null:['accept','reject'].includes(action)?incoming?.id:this.lease?.call_id;
  if(action!=='dial'&&!target)throw Error('目标通话尚未确认，请刷新');
  await this.begin(action,target,this.$('phone-manual-tone').value.toUpperCase(),context);
 }
 async submitManual(){
  const g=this.generation,a=this.action,op=this.getPending(),draft=this.manualDraft,context=this.reviewContext();
  const check=()=>{
   this.reviewGuard(context);
   if(draft?.action==='dtmf'&&(!this.hasLiveLease()||!this.confirmedControl||this.lease.call_id!==op.call_id))
    throw Error('当前通话控制权已失效，未发送按键');
  };
  check();
  if(!op?.manual||op.state!=='prepared'||op.submit_started||draft?.id!==op.id)throw Error('请查询或取消原操作');
  const {action,payload}=draft;
  const detail=[payload,draft.targetLabel].filter(Boolean).join(' · ');
  if(!this.confirmManual(actionLabels[action]+(detail?' · '+detail:'')+'？'))return;
  const snapshot=await this.snapshotNow(g,a);
  check();
  if(snapshot.line!==op.line||this.getPending()!==op)throw Error('线路或操作已变化，未提交');
  this.checkCallTarget(action,op.call_id,snapshot);
  if(action==='hangup'||action==='reject')void this.closeMedia();
  await this.submitPrepared(action,op,g,a,check);
 }
 async cancelManual(){
  const g=this.generation,a=this.action,old=this.getPending();
  if(!old?.manual||old.submit_started||old.state!=='prepared')throw Error('请先查询原通话操作');
  const reply=await this.requestCurrent({op:'cancel_prepared_call',operation_id:old.id},g,a);
  const result=operation(reply,old.id,old.line);
  if(result.state!=='cancelled'||result.call_id!==old.call_id)throw Error('取消结果尚未确认，请查询原操作');
  this.manualDraft=null;
  await this.archiveKnown({...old,state:'cancelled'});
  this.current(g,a);
  await this.persist(old.prior_operation||null,g,a);
  this.say('已取消准备的通话操作');
 }
 renderManual(){
  if(!this.reviewContext)return;
  const op=this.getPending(),select=this.$('phone-manual-kind'),action=select.value;
  const ready=this.enabled&&!!this.token()&&!this.blocked()&&!this.working;
  const incoming=this.calls.length===1&&this.calls[0].direction===1&&this.calls[0].modem_state===3&&!this.lease;
  const own=this.calls.find(call=>call.id===this.lease?.call_id);
  const valid={dial:this.canDial?.()!==false&&!this.calls.length&&!this.lease&&!this.managing,accept:incoming,reject:incoming,
   hangup:!!own,dtmf:!!own&&own.modem_state===4&&this.confirmedControl&&this.hasLiveLease()};
  const pending=op?.type==='call'&&op.manual&&op.state==='prepared'&&!op.submit_started;
  const draft=pending&&this.manualDraft?.id===op.id?this.manualDraft:null;
  const details=this.$('phone-manual-state');
  const label=actionLabels[draft?.action || (op?.rejection?'reject':op?.action)];
  const target=[draft?.payload,draft?.targetLabel].filter(Boolean).join(' · ');
  details.textContent=pending?(draft?('已准备 '+label+(target?' · '+target:'')):'已恢复准备回执，可查询或取消。'):
   (op?.manual&&op.submit_started?'已有提交回执，请查询原操作。':'拨号使用上方号码。来电和按键使用当前通话。');
  select.disabled=!!pending||this.working;
  this.$('phone-manual-tone-field').hidden=action!=='dtmf';
  this.$('phone-manual-tone').readOnly=!!pending||this.working;
  const unresolved=op&&(op.type!=='call'||!terminal(op)||!!op.prior_operation);
  this.$('phone-manual-prepare').disabled=!ready||!!this.controlHold&&action!=='hangup'||!valid[action]||!!pending||(unresolved&&action!=='hangup');
  this.$('phone-manual-submit').hidden=!pending;
  this.$('phone-manual-submit').disabled=!ready||!draft||!!this.controlHold&&draft.action!=='hangup';
  this.$('phone-manual-cancel').hidden=!pending;
  this.$('phone-manual-cancel').disabled=!ready;
 }
 hangup(){
  // Cancel setup/permission work immediately; a late permission grant or reply
  // cannot submit or overwrite a newer hangup. Lost submits remain journaled.
  this.audioAttempted=true;
  if(this.working){++this.action;this.working=false;void this.closeMedia();if(!this.lease){this.say('已停止本地准备；若提交已发出，请查询原操作，设备租约到期后清理');this.render();return Promise.resolve();}}
  if(!this.lease){void this.closeMedia();this.say('没有可确认控制权的通话；请查询当前操作');return Promise.resolve();}
  const target=this.lease.call_id,g=this.generation;void this.closeMedia();return this.run(async()=>{
   const pending=this.getPending();
   if(pending?.manual&&pending.state==='prepared'&&!pending.submit_started)await this.cancelManual();
   let retain=false;
   try{await this.begin('hangup',target);}
   catch(error){
    const journal=this.getPending();
    retain=temporaryReadError(error)&&this.hasLiveLease()&&!(journal?.action==='hangup'&&journal.submit_started);
    if(!retain)throw error;
    this.backoff(error);this.say('电话状态暂未更新；挂断未提交，请稍后手动再按。');
   }finally{if(!retain&&g===this.generation&&this.lease?.call_id===target){this.loseControl();}}});
 }
 async query(){
  const g=this.generation,a=this.action,pending=this.getPending(),fromActive=pending?.type!=='call'&&this.activeRef()?.type==='call';
  const old=fromActive?this.activeRef():pending;
  if(old?.type!=='call')throw Error('没有待查询的电话操作');
  const snapshot=await this.snapshotNow(g,a);const result=await this.requestCurrent({op:'call_operation',operation_id:old.id},g,a);
  const op=operation(result,old.id,old.line??snapshot.line),receivedAt=this.now();
  const updated={...old,state:op.state,call_id:op.call_id,line:op.line};
  if(!fromActive)await this.persist(updated,g,a);
  const live=op.line===snapshot.line&&snapshot.calls.some(call=>call.id===op.call_id);
  const lease=live?boundLease(result.lease,op.call_id,snapshot.line):null;
  if(lease){
   // A read of the same live operation preserves the user's pending audio intent.
   // Restored control after a reload or lease change still requires manual audio.
   const previous=this.lease;
   const sameControl=this.confirmedControl&&op.state==='submitted'&&this.hasLiveLease()&&
    previous.call_id===lease.call_id&&previous.line===lease.line&&
    previous.boot===lease.boot&&previous.generation===lease.generation;
   if(!sameControl){
    this.audioAttempted=true;
    if(previous)void this.closeMedia();
   }
   this.lease=lease;this.managing=true;this.setLease(lease);this.lastRenew=receivedAt;this.confirmedControl=op.state==='submitted';this.scheduleLeaseRenewal();
   if(op.state==='submitted'&&['dial','accept'].includes(old.action))await this.saveActiveCall(updated,g,a);
   if(!this.lease||this.expireControl())return;
  }else if(op.line!==snapshot.line||!live||!lease){
   await this.saveActiveCall(null,g,a);
   if(this.lease?.call_id===op.call_id)this.loseControl();
  }
  this.say('操作状态：'+({submitted:'已提交',cancelled:'已取消',prepared:'尚未提交',unknown:'结果未确认',submitting:'结果待确认'}[op.state])+'；没有重复提交');
 }
 async close(){
  const g=this.generation,a=this.action,old=this.getPending();if(old?.type!=='call'||this.managing)throw Error('请先结束电话并查询结果');
  const result=await this.requestCurrent({op:'call_operation',operation_id:old.id},g,a);let op=operation(result,old.id,old.line);
  if(old.manual&&op.state==='prepared'&&!old.submit_started){await this.cancelManual();return;}
  if(op.state==='prepared'){
   const result=await this.requestCurrent({op:'cancel_prepared_call',operation_id:old.id},g,a);op=operation(result,old.id,old.line);if(op.state!=='cancelled')throw Error('取消结果尚未确认');
   await this.persist({...old,state:'cancelled'},g,a);
  }
  if(old.prior_operation||!terminal(op)){
   const snapshot=await this.snapshotNow(g,a);if(snapshot.calls.length||!uuid(op.call_id))throw Error('电话尚未确认结束，请保留原操作');
   const detail=await this.requestCurrent({op:'call_detail',call_id:op.call_id},g,a);
   if(detail.id!==op.call_id||!(detail.state==='ended'&&detail.availability==='observed'||detail.state==='reconciling'&&detail.availability==='reconciling'&&detail.modem_state===7))throw Error('原电话尚未确认结束，请保留操作');
   await this.archivePending({...old,state:op.state,ended_call_id:op.call_id,manual_archive:true});this.current(g,a);await this.persist(null,g,a);this.say('已核对电话结束并保留不确定回执；没有再次提交');return;
  }
  await this.slot(g,a);this.say('已保存回执并关闭本次电话操作');
 }
 async connect(recovery=null){
  const g=this.generation,a=this.action,lease=this.lease;if(!lease||!this.confirmedControl||!this.hasLiveLease())throw Error('请先查询并确认当前电话控制权');
  await this.ensureSession();this.current(g,a);
  if(this.leaseRenewalDue()){
   await this.renewLeaseIfDue(g,true,true);this.current(g,a);
   if(!this.lease||!this.confirmedControl||!this.hasLiveLease())throw Error('当前通话控制权已失效，已取消声音连接');
  }
  const activeLease=this.lease;
  if(!activeLease||!this.confirmedControl||!this.hasLiveLease())throw Error('当前通话控制权已失效，已取消声音连接');
  const snapshot=await this.snapshotNow(g,a);this.current(g,a);
  if(!this.hasLiveLease()||!this.confirmedControl||this.lease.call_id!==activeLease.call_id||snapshot.line!==activeLease.line||!snapshot.calls.some(call=>call.id===activeLease.call_id&&call.modem_state===4))throw Error('请等待电话接通');
  try{
   const stream=await this.input(g,a);
   await this.ensureSession();this.current(g,a);
   if(!this.lease||this.lease.call_id!==activeLease.call_id||this.lease.line!==activeLease.line||this.lease.boot!==activeLease.boot||this.lease.generation!==activeLease.generation||!this.confirmedControl||!this.hasLiveLease()){
    throw Error('当前通话控制权已失效，已取消声音连接');
   }
   const after=await this.snapshotNow(g,a);this.current(g,a);
   if(after.line!==activeLease.line||!after.calls.some(call=>call.id===activeLease.call_id&&call.modem_state===4&&call.state==='active')){
    throw Error('通话或线路已变化，已取消声音连接');
   }
   if(!this.hasLiveLease()||stream.getAudioTracks().some(track=>track.readyState==='ended'||track.stopped===true)){
    throw Error('通话控制权或麦克风已失效，已取消声音连接');
   }
   this.activeSeen=null;
   await this.audio.start(this.context(this.lease),{stream});this.current(g,a);this.audioAttempted=true;this.scheduleLeaseRenewal();this.say('通话声音通道已建立');
  }
  catch(error){if(g===this.generation&&a===this.action)void this.closeMedia(recovery);throw error;}
 }
 // Clears the missed-call indicator. Core decides which calls are missed and still
 // unread, including those from before a restart, exactly as it does for the light.
 async acknowledgeMissed(){
  const g=this.generation,a=this.action;
  const line=await this.requestCurrent({op:'line_status'},g,a);
  if(line.status!=='ready'||!Number.isSafeInteger(line.line)||line.line<=0)throw Error('SIM 尚未就绪');
  const ids=[];let before=null;
  for(let page=0;;page++){
   if(page===64)throw Error('通话记录过多，请在“手动调试与设备管理”中逐条确认');
   const result=await this.requestCurrent({op:'calls_recent',before,limit:16},g,a);
   if(!Array.isArray(result?.calls)||result.calls.length>16||result.calls.some(call=>!uuid(call?.id)))throw Error('通话列表已变化，请稍后再试');
   for(const call of result.calls)if(call.line===line.line&&call.missed===true&&call.read!==true)ids.push(call.id);
   if(result.calls.length<16)break;
   before=result.cursor;
  }
  for(const id of ids)await this.requestCurrent({op:'notification_read',entity:'calls',record_id:id},g,a);
  this.say(ids.length?`已确认 ${ids.length} 通来电，未接提示会停止`:'没有需要确认的未接来电');
 }
 render(){
  const online=this.enabled&&!!this.token(),blocked=this.blocked(),pending=this.getPending();
  const inCall=online&&(!!this.lease||this.calls.length>0);
  const keypad=this.$('c-ph-keys'),keypadTitle=inCall?'通话按键':'拨号';
  keypad.dataset.mode=inCall?'call':'dial';
  keypad.setAttribute('aria-label',inCall?'通话按键':'拨号键盘');
  if(this.$('c-ph-keypad-title').textContent!==keypadTitle)this.$('c-ph-keypad-title').textContent=keypadTitle;
  this.$(this.keypadInputId||'c-ph-num').readOnly=inCall;
  this.$('c-ph-back').disabled=inCall;
  this.$('phone-dial').disabled=!online||!!this.controlHold||blocked||this.working||this.managing||!!this.calls.length||this.canDial?.()===false;
  this.$('phone-hangup').disabled=!online||!this.lease&&!this.working;
  this.$('phone-query').disabled=!online||blocked||this.working||(pending?.type!=='call'&&this.activeRef()?.type!=='call');
  this.$('phone-close').disabled=!online||blocked||this.working||this.managing||pending?.type!=='call';
  const connected=this.confirmedControl&&this.hasLiveLease()&&this.calls.some(call=>call.id===this.lease.call_id&&call.modem_state===4&&call.state==='active');
  this.$('phone-connect').disabled=!online||blocked||this.working||!connected||this.audio.state!=='closed';
  this.$('phone-play').disabled=!online||this.audio.state!=='active';
  this.$('phone-tone-send').disabled=!online||!!this.controlHold||blocked||this.working||!connected;
  this.$('phone-missed-ack').disabled=!online||blocked||this.working;
  this.renderManual();
  this.$('phone-muted').checked=this.audio.muted===true;
  const list=this.$('phone-live');list.replaceChildren();
  for(const call of this.calls){
   const row=this.document.createElement('div');row.className='phone-call';const label=this.document.createElement('p');
   const number=this.number?.id===call.id?this.number.value:'未读取号码';label.textContent=`${call.direction===1?'来电':'呼出'} · ${number||'未知号码'} · ${names[call.state]}`;row.append(label);
   if(call.direction===1&&call.modem_state===3){for(const [action,text] of [['accept','接听'],['reject','拒接']]){const button=this.document.createElement('button');button.textContent=text;button.disabled=!online||!!this.controlHold||blocked||this.working||this.managing;button.onclick=()=>this.run(()=>this.begin(action,call.id));row.append(button);}}
   if(this.lease?.call_id===call.id){const sound=this.document.createElement('p');sound.textContent=this.audio.state==='active'?(this.audio.playbackMessage?.()||'声音已连接'):this.audio.state==='closed'?(connected?'请点击「连接声音」':'等待运营商接通'):this.audio.lastMessage||'正在准备声音';row.append(sound);}
   list.append(row);
  }
  this.onRender?.();
 }
}
