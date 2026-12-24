// SPDX-License-Identifier: AGPL-3.0-only
// No recording here (see workspace/call-recorder.js), and no new media
// negotiation or automatic dialing on network loss.
const MEDIA_STAGES={
 connect:'声音预连接',prepare:'通话声音协商',poll:'核对声音连接',
 activate:'启用通话声音',stop:'关闭声音',
};
// How long a ringing call may wait for its sound before it is answered anyway.
const ANSWER_LIMIT_MS=3000;
// A lost status reply is not a lost call: the device checks control on its own.
const MONITOR_GRACE_MS=10000;
export class AudioLink {
 constructor(audio,notify=()=>{},env=globalThis){this.audio=audio;this.notify=notify;this.env=env;this.generation=0;this.controllers=new Set();this.waiters=new Set();this.context=null;this.session=null;this.pc=null;this.stream=null;this.state='closed';this.muted=false;this.heardAt=null;
  const sync=()=>{if(this.state==='active'&&audio.srcObject)this.say('active',this.playbackMessage());};
  audio.addEventListener?.('pause',sync);
  audio.addEventListener?.('playing',sync);
 }
 playbackMessage(){
  if(!this.audio.srcObject)return '已连接，等待对方声音';
  return this.audio.paused?'浏览器暂停了播放，请点击“播放声音”':'声音已连接';
 }
 current(g){if(g!==this.generation)throw Error('声音连接已取消');}
 say(state,text){this.state=state;this.lastMessage=text;this.notify(text,state);}
 async send(context,session,command,g,cleanup=false){
  if(!cleanup)this.current(g);
  const controller=new this.env.AbortController();if(!cleanup)this.controllers.add(controller);
  const timer=this.env.setTimeout(()=>controller.abort(),cleanup?1500:7000);const id=this.env.crypto.randomUUID();
  try{
   const response=await this.env.fetch('/api/media/v1',{method:'POST',headers:{'Content-Type':'application/json','X-RustSimHub-Request':'2'},body:JSON.stringify({protocol:1,id,token:context.token,lease:context.lease,command:{...command,session}}),signal:controller.signal,credentials:'omit',cache:'no-store',redirect:'error',keepalive:cleanup});
   if(!cleanup)this.current(g);
   if(!response.ok){
    let code;
    const offer=command.op==='connect'||command.op==='prepare';
    if(!cleanup&&(response.status===400&&offer||response.status===410)){
     try{code=(await response.json())?.error;}catch{}
     this.current(g);
    }
    const stage=MEDIA_STAGES[command.op]||'声音请求';
    let hint='请检查当前通话与局域网连接。';
    if(response.status===400&&offer&&code==='media_no_peer_candidate'){
     hint='浏览器提供的语音地址与设备看到的连接不匹配。请在同一局域网内直接打开设备的 HTTPS 地址，避开代理或远程转发。';
    }else if(response.status===410&&code==='media_preflight_expired'){
     hint='此次声音预连接已过期。请先核对当前通话状态。';
    }else if(response.status===400&&command.op==='poll'&&!context.lease){
     hint='声音预连接可能已经结束。请先核对当前通话状态。';
    }
    const error=Error(`${stage}未获确认（HTTP ${response.status}）。${hint}`);
    error.status=response.status;
    throw error;
   }
   const value=await response.json();if(!cleanup)this.current(g);
   if(value.protocol!==1||value.id!==id||value.result?.session!==session)throw Error('声音响应不匹配');
   return value.result;
  }finally{this.env.clearTimeout(timer);this.controllers.delete(controller);}
 }
 wait(ms,g){return new Promise((resolve,reject)=>{const cancel=()=>{this.env.clearTimeout(timer);this.waiters.delete(cancel);reject(Error('声音连接已取消'));};const timer=this.env.setTimeout(()=>{this.waiters.delete(cancel);try{this.current(g);resolve();}catch(error){reject(error);}},ms);this.waiters.add(cancel);});}
 async poll(g){
  for(let attempt=0;;attempt++){try{return await this.send(this.context,this.session,{op:'poll'},g);}catch(error){if(error.status!==429||attempt>=2)throw error;await this.wait(100*(attempt+1),g);}}
 }
 ice(pc,g){
  if(pc.iceGatheringState==='complete')return Promise.resolve();
  return new Promise((resolve,reject)=>{
   const finish=(error)=>{this.env.clearTimeout(timer);pc.removeEventListener('icegatheringstatechange',changed);this.waiters.delete(cancel);if(error)reject(error);else resolve();};
   const changed=()=>{if(pc.iceGatheringState==='complete')finish();};const cancel=()=>finish(Error('声音连接已取消'));
   const timer=this.env.setTimeout(()=>finish(Error('声音地址收集超时；没有自动重连')),4000);
   pc.addEventListener('icegatheringstatechange',changed);this.waiters.add(cancel);
   try{this.current(g);changed();}catch(error){finish(error);}
  });
 }
 async input(){
  if(this.env.isSecureContext!==true||!this.env.navigator?.mediaDevices?.getUserMedia||!this.env.RTCPeerConnection||!this.env.RTCRtpSender?.getCapabilities)throw Error('请使用受信任的 HTTPS 和支持语音的浏览器');
  return this.env.navigator.mediaDevices.getUserMedia({audio:{echoCancellation:true,noiseSuppression:true,autoGainControl:true},video:false});
 }
 async peer(stream,g){
   this.current(g);this.stream=stream;const tracks=stream.getAudioTracks();if(tracks.length!==1||tracks[0].readyState==='ended')throw Error('未取得单个麦克风输入');
   tracks[0].enabled=false;
   const pc=new this.env.RTCPeerConnection({iceServers:[],bundlePolicy:'max-bundle',rtcpMuxPolicy:'require'});this.pc=pc;
   const transceiver=pc.addTransceiver(tracks[0],{direction:'sendrecv'});
   const codecs=this.env.RTCRtpSender.getCapabilities('audio')?.codecs?.filter(c=>c.mimeType.toLowerCase()==='audio/opus')||[];
   if(!codecs.length||typeof transceiver.setCodecPreferences!=='function')throw Error('此浏览器暂不能协商所需的音频格式');transceiver.setCodecPreferences(codecs);
   tracks[0].onended=()=>{if(g===this.generation){void this.stop();this.say('closed','麦克风已关闭');}};
   pc.ontrack=event=>{if(g!==this.generation)return;this.audio.srcObject=event.streams[0]||new this.env.MediaStream([event.track]);this.audio.play().catch(()=>{if(g===this.generation&&this.audio.paused)this.say(this.state,this.playbackMessage());});};
   pc.onconnectionstatechange=()=>{
    if(g!==this.generation)return;
    if(pc.connectionState==='connected'){
     if(this.interrupted){
      this.env.clearTimeout(this.interrupted.timer);this.interrupted=null;
      if(this.state==='active'&&this.context?.lease){
       for(const track of stream.getAudioTracks())track.enabled=!this.muted;
       this.say('active',this.playbackMessage());
      }
     }
     return;
    }
    const fail=()=>{if(g===this.generation&&this.standby){this.standby(Error('声音连接已断开'));return;}if(g===this.generation){void this.stop();this.say('closed','声音连接已断开，请检查网络后手动重连');}};
    if(pc.connectionState==='disconnected'&&this.state==='active'&&this.context?.lease){
     if(this.interrupted)return;
     for(const track of stream.getAudioTracks())track.enabled=false;
     this.interrupted={timer:this.env.setTimeout(fail,3000)};
     this.say('active','网络短暂中断，麦克风已暂停，正在等待原声音连接恢复');
    }else if(['failed','closed','disconnected'].includes(pc.connectionState))fail();
   };
   const offer=await pc.createOffer();this.current(g);await pc.setLocalDescription(offer);this.current(g);await this.ice(pc,g);this.current(g);
   const sdp=pc.localDescription?.sdp;if(!sdp||sdp.length>16384)throw Error('声音协商信息无效');
   return {pc,stream,sdp,generation:g};
 }
 async prime(stream){
  const closing=this.stop(),g=this.generation;
  try{
   await closing;this.current(g);
   if(this.env.isSecureContext!==true)throw Error('请使用受信任的 HTTPS 和支持语音的浏览器');
   this.say('priming','正在准备本地声音连接…');
   // Only local SDP/ICE. No credentials, remote signaling or PCM before ACTIVE.
   const prepared=await this.peer(stream,g);this.current(g);this.prepared=prepared;this.say('primed','本地声音连接已准备好');
  }catch(error){for(const track of stream.getTracks())track.stop();if(g===this.generation){void this.stop();this.say('closed',error.message||'声音准备失败');}throw error;}
 }
 async negotiate(prepared,g,op){
   const {pc,sdp}=prepared;
   const answer=await this.send(this.context,this.session,{op,offer:sdp},g);this.current(g);if(typeof answer.answer!=='string'||!answer.answer.length)throw Error('声音协商未获得有效应答');
   await pc.setRemoteDescription({type:'answer',sdp:answer.answer});this.current(g);
   const end=this.now()+8000;
   while(true){const snapshot=await this.poll(g);this.current(g);if(snapshot.phase==='verified'&&!snapshot.pcm_opened)return;if(snapshot.phase!=='handshaking'||this.now()>=end)throw Error('声音握手未完成；没有自动重试');await this.wait(200,g);}
 }
 async connect(context,{stream}){
  const priming=this.prime(stream),g=this.generation;
  try{
   await priming;this.current(g);
   if(!context?.token||context.lease)throw Error('请先登录并准备空闲线路');
   this.context={token:context.token,lease:null};this.session=this.env.crypto.randomUUID().replaceAll('-','');
   const prepared=this.prepared;this.say('connecting','正在提前连接加密声音，完成后才拨号…');
   await this.negotiate(prepared,g,'connect');this.current(g);
   this.prepared={...prepared,remote:true,token:context.token};this.say('ready','加密声音已就绪，等待电话接通');
  }catch(error){if(g===this.generation){void this.stop();this.say('closed',error.message||'声音预连接失败');}throw error;}
 }
 // Connect before answering, so the caller's first words are not lost to the
 // handshake. The call matters more: without a connection, keep the microphone
 // and prepare locally, exactly as when the handshake follows the answer.
 async preanswer(context,{stream,limit=ANSWER_LIMIT_MS}){
  if(this.stream===stream)this.stream=null;
  await this.prime(stream);
  const g=this.generation,prepared=this.prepared;let timer;
  try{
   if(!context?.token||context.lease)throw Error('请先登录');
   this.context={token:context.token,lease:null};this.session=this.env.crypto.randomUUID().replaceAll('-','');
   this.say('connecting','正在连接加密声音，随后接听…');
   const broken=new Promise((_,reject)=>{this.standby=reject;timer=this.env.setTimeout(()=>reject(Error('声音连接超时')),limit);});
   await Promise.race([this.negotiate(prepared,g,'connect'),broken]);this.current(g);
   this.standby=null;
   this.prepared={...prepared,remote:true,token:context.token};this.say('ready','加密声音已就绪，正在接听');
  }catch(error){
   if(g!==this.generation)throw error;
   this.stream=null;void this.stop();
   await this.prime(stream);
  }finally{this.env.clearTimeout(timer);}
 }
 async hold(){
  const g=this.generation;
  try{if(!this.prepared?.remote||this.state!=='ready')throw Error('声音预连接已结束');const snapshot=await this.poll(g);this.current(g);if(snapshot.phase!=='verified'||snapshot.pcm_opened)throw Error('声音预连接已过期；没有自动重连');}
  catch(error){if(g===this.generation){void this.stop();this.say('closed',error.message||'声音预连接失去确认');}throw error;}
 }
 async start(context,{stream:provided=null}={}){
  const prepared=provided&&this.prepared?.stream===provided&&this.prepared.generation===this.generation&&this.prepared.pc===this.pc&&(!this.prepared.remote||this.prepared.token===context?.token)?this.prepared:null;
  const closing=prepared?Promise.resolve():this.stop(),g=this.generation;this.prepared=null;
  try{
  await closing;this.current(g);
  if(this.env.isSecureContext!==true)throw Error('请使用受信任的 HTTPS 和支持语音的浏览器');
  if(!context?.token||!context.lease)throw Error('请先登录并取得当前通话的控制租约');
  this.context={token:context.token,lease:{...context.lease}};if(!prepared?.remote)this.session=this.env.crypto.randomUUID().replaceAll('-','');
  this.say('opening','正在等待麦克风权限…');
   const stream=provided||await this.input();
   if(g!==this.generation){for(const track of stream.getTracks())track.stop();throw Error('声音连接已取消');}
   const local=prepared||await this.peer(stream,g);this.current(g);
   if(stream.getAudioTracks().some(track=>track.readyState==='ended'))throw Error('麦克风已关闭');
   this.say('handshaking','正在建立加密声音连接…');
   if(!prepared?.remote)await this.negotiate(local,g,'prepare');
   const end=this.now()+8000;let snapshot;
   // Exactly one activation. A lost reply is closed, never resubmitted.
   snapshot=await this.send(this.context,this.session,{op:'activate'},g);this.current(g);
   while(snapshot.phase==='authorizing'){await this.wait(100,g);snapshot=await this.poll(g);this.current(g);if(this.now()>=end)throw Error('声音授权未完成；没有自动重试');}
   if(snapshot.phase!=='active'||snapshot.pcm_opened!==true||snapshot.failure)throw Error('当前通话的声音未就绪');
   if(['closed','failed','disconnected'].includes(this.pc?.connectionState))throw Error('声音连接不可用');
   for(const track of stream.getAudioTracks())track.enabled=!this.muted;
   this.say('active',this.playbackMessage());void this.monitor(g);void this.listen(g);return snapshot;
  }catch(error){if(provided)for(const track of provided.getTracks())track.stop();if(g===this.generation){void this.stop();this.say('closed',error.message||'声音连接失败');}throw error;}
 }
 // When the browser first played sound from the device. Counters only.
 async listen(g){
  const pc=this.pc;
  try{
   for(let attempt=0;pc?.getStats&&attempt<150;attempt++){
    const stats=await pc.getStats();this.current(g);let playing=false;
    stats.forEach(r=>{if(r.type==='inbound-rtp'&&(r.kind||r.mediaType)==='audio'&&r.packetsReceived>0&&r.jitterBufferEmittedCount>0)playing=true;});
    if(playing&&!this.audio.paused){this.heardAt=this.now();return;}
    await this.wait(100,g);
   }
  }catch{}
 }
 now(){return this.env.performance?.now()??Date.now();}
 async monitor(g){
  let confirmed=this.now();
  try{while(g===this.generation){await this.wait(1000,g);let snapshot;
   try{snapshot=await this.poll(g);confirmed=this.now();}
   catch(error){
    // Any answer from the device, a refusal included, still ends the sound.
    if(g!==this.generation||!(error instanceof TypeError||error?.name==='AbortError')||
     this.pc?.connectionState!=='connected'||this.now()-confirmed>=MONITOR_GRACE_MS)throw error;
    continue;
   }
   this.current(g);if(snapshot.phase!=='active'||snapshot.pcm_opened!==true||snapshot.failure){void this.stop();this.say('closed','声音连接已结束；请检查当前通话后手动重连');return;}}}
  catch(error){if(g===this.generation){void this.stop();this.say('closed',`声音连接失去确认${Number.isInteger(error.status)?`（HTTP ${error.status}）`:''}，麦克风已关闭`);}}
 }
 stop(){
  // While the tracks still run, so a recorder can take the last sound.
  if(this.state==='active')this.onstop?.();
  if(this.interrupted){this.env.clearTimeout(this.interrupted.timer);this.interrupted=null;}
  const context=this.context,session=this.session;++this.generation;this.context=null;this.session=null;this.prepared=null;this.standby?.(Error('声音连接已取消'));this.standby=null;this.heardAt=null;
  for(const controller of this.controllers)controller.abort();this.controllers.clear();for(const cancel of [...this.waiters])cancel();this.waiters.clear();
  const pc=this.pc;this.pc=null;if(pc){for(const t of pc.getTransceivers())try{t.stop();}catch{}try{pc.close();}catch{}}
  const stream=this.stream;this.stream=null;if(stream)for(const track of stream.getTracks())track.stop();
  if(this.audio.srcObject)for(const track of this.audio.srcObject.getTracks())track.stop();this.audio.pause();this.audio.srcObject=null;this.state='closed';
  if(context&&session)return this.send(context,session,{op:'stop'},this.generation,true).catch(()=>{});return Promise.resolve();
 }
 mute(muted){this.muted=!!muted;if(this.stream)for(const track of this.stream.getAudioTracks())track.enabled=this.state==='active'&&!this.interrupted&&!this.muted;}
 updateAuthentication(previous,next){
  if(!/^[a-f0-9]{64}$/.test(previous)||!/^[a-f0-9]{64}$/.test(next)||previous===next)throw Error('声音登录续期无效');
  if(this.context&&this.context.token!==previous||this.prepared?.remote&&this.prepared.token!==previous)throw Error('声音登录会话已变化');
  if(this.context)this.context={...this.context,token:next};
  if(this.prepared?.remote)this.prepared={...this.prepared,token:next};
 }
 async play(){if(this.audio.srcObject)await this.audio.play();}
}
