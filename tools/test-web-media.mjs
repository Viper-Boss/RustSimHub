// SPDX-License-Identifier: AGPL-3.0-only
// Browser lifecycle behavior only. This does not claim real WebRTC/PCM acceptance.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {webcrypto} from 'node:crypto';
const bytes=await readFile(new URL('../crates/edge/src/web/media.js',import.meta.url));
const {AudioLink}=await import('data:text/javascript;base64,'+bytes.toString('base64'));
const turn=()=>new Promise(resolve=>setImmediate(resolve));
const context={token:'a'.repeat(64),lease:{call_id:'synthetic',boot:'b'.repeat(64),generation:1,line:1,expires_in_seconds:30}};
function deferred(){let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return{promise,resolve,reject};}
const RELAY={urls:'turns:relay.example.org:5349?transport=tcp',username:'1800003600:rsh',credential:'synthetic'};
function setup(options={}){
 const input={enabled:true,stopped:false,readyState:'live',stop(){this.stopped=true;this.readyState='ended';}};
 const output={stopped:false,stop(){this.stopped=true;}};
 const stream={getTracks:()=>[input],getAudioTracks:()=>[input]};const audio={srcObject:null,paused:false,play:async()=>{},pause(){this.paused=true;}};
 const events=new EventTarget();
 audio.addEventListener=events.addEventListener.bind(events);
 if(options.blockPlayback){
  audio.paused=true;
  audio.play=async()=>{throw new DOMException('blocked','NotAllowedError');};
 }
 const calls=[],peers=[],requests=[];let getMedia=0,pollBusy=options.pollBusy||0,monitorBusy=options.monitorBusy||0,activated=false,forcedPhase=null,overRelay=false;
 class Peer {
  constructor(config){this.relay=config.iceTransportPolicy==='relay';assert.deepEqual(config.iceServers,this.relay?[RELAY]:[]);assert.equal(options.noRelay&&this.relay,options.noRelay?false:undefined);this.iceGatheringState=options.slowIce?'gathering':'complete';this.connectionState='new';this.localDescription=null;this.closed=false;this.stopped=false;this.listeners=new Set();peers.push(this);}
  addTransceiver(track,init){assert.equal(track,input);assert.equal(init.direction,'sendrecv');const transceiver={setCodecPreferences(codecs){assert.equal(codecs.length,1);assert.equal(codecs[0].mimeType,'audio/opus');},stop:()=>{this.stopped=true;}};this.transceiver=transceiver;return transceiver;}
  getTransceivers(){return[this.transceiver];}
  async createOffer(){this.offers=(this.offers||0)+1;return options.offer?options.offer.promise:{type:'offer',sdp:'synthetic_sdp'};}
  addEventListener(name,fn){assert.equal(name,'icegatheringstatechange');this.listeners.add(fn);}
  removeEventListener(name,fn){assert.equal(name,'icegatheringstatechange');this.listeners.delete(fn);}
  async setLocalDescription(value){this.localDescription=value;}
  async setRemoteDescription(value){assert.equal(value.type,'answer');this.connectionState='connected';this.ontrack?.({streams:[{getTracks:()=>[output]}],track:output});}
  close(){this.closed=true;this.connectionState='closed';this.onconnectionstatechange?.();}
 }
 const env={isSecureContext:true,crypto:webcrypto,AbortController,RTCPeerConnection:Peer,RTCRtpSender:{getCapabilities:()=>({codecs:[{mimeType:'audio/opus'},{mimeType:'audio/PCMU'}]})},navigator:{mediaDevices:{getUserMedia:async constraints=>{getMedia++;assert.equal(constraints.video,false);return options.permission?options.permission.promise:stream;}}},MediaStream:class{},setTimeout:(fn,ms)=>setTimeout(fn,ms===200||ms===1000&&options.fastMonitor?1:ms),clearTimeout};
 env.fetch=async(path,request)=>{
  assert.equal(path,'/api/media/v1');assert.equal(request.credentials,'omit');assert.equal(request.cache,'no-store');const body=JSON.parse(request.body);calls.push(body.command.op);requests.push(body);assert(!('peer_key' in body.command)&&!('ticket' in body.command));
  if(!activated&&body.command.op!=='stop')assert.equal(input.enabled,false);
  if(body.command.op==='connect'&&options.connectWait)await options.connectWait.promise;
  const rejected=options.reject?.(body);
  if(rejected)return{ok:false,status:rejected.status,json:async()=>rejected.body};
  if(options.activateError&&body.command.op==='activate')throw Error('synthetic lost reply');
  if(body.command.op==='poll'&&pollBusy-->0)return{ok:false,status:options.pollStatus||429};
  if(body.command.op==='activate'&&options.activateStatus)return{ok:false,status:options.activateStatus};
  if(body.command.op==='poll'&&activated&&monitorBusy-->0)return{ok:false,status:options.monitorStatus||429};
  if(body.command.op==='relay')return{ok:true,json:async()=>({protocol:1,id:body.id,result:{session:body.command.session,phase:'closed',relay:{url:options.relayUrl||RELAY.urls,username:RELAY.username,credential:RELAY.credential,expires_in_seconds:3600}}})};
  if(body.command.op==='connect'||body.command.op==='prepare')overRelay=body.command.relay===true;
  const blocked=options.directBlocked&&!overRelay&&body.command.op==='poll';
  const phase=blocked?options.directBlocked:forcedPhase||(body.command.op==='poll'&&activated?'active':{connect:'handshaking',prepare:'handshaking',poll:'verified',activate:'active',stop:'closed'}[body.command.op]);
  if(body.command.op==='activate')activated=true;
  if(body.command.op==='stop')activated=false;
  return{ok:true,json:async()=>({protocol:1,id:options.wrongId?'wrong':body.id,result:{session:body.command.session,phase,answer:['prepare','connect'].includes(body.command.op)?'synthetic_answer':null,pcm_opened:phase==='active',failure:null,...(options.unnamed&&!overRelay?{peer_unnamed:true}:{})}})};
 };
 const states=[];const link=new AudioLink(audio,(text,state)=>states.push(state),env);
 return{link,input,output,stream,audio,events,calls,peers,env,requests,phase:value=>{forcedPhase=value;},getMedia:()=>getMedia,states};
}
{
 const f=setup({blockPlayback:true});
 await f.link.start(context,{stream:f.stream});
 assert.equal(f.link.state,'active');
 assert.match(f.link.lastMessage,/点击“播放声音”/);
 f.audio.paused=false;f.events.dispatchEvent(new Event('playing'));
 assert.equal(f.link.lastMessage,'声音已连接');
 f.audio.paused=true;f.events.dispatchEvent(new Event('pause'));
 assert.match(f.link.lastMessage,/点击“播放声音”/);
 await f.link.stop();
 f.events.dispatchEvent(new Event('pause'));
 assert.equal(f.link.state,'closed');
}
{
 const f=setup();await f.link.connect({token:context.token,lease:null},{stream:f.stream});assert.equal(f.link.state,'ready');assert.equal(f.input.enabled,false);f.link.mute(false);assert.equal(f.input.enabled,false);await f.link.hold();assert(f.requests.every(r=>r.lease===null));assert.equal(f.calls.filter(c=>c==='activate').length,0);
 await f.link.start(context,{stream:f.stream});assert.equal(f.link.state,'active');assert(f.input.enabled);assert.equal(f.peers.length,1);assert.equal(f.peers[0].offers,1);assert.equal(f.calls.filter(c=>c==='connect').length,1);assert.equal(f.calls.filter(c=>c==='prepare').length,0);assert.equal(f.calls.filter(c=>c==='activate').length,1);await f.link.stop();
}
{
 const connectWait=deferred(),f=setup({connectWait});const connecting=f.link.connect({token:context.token,lease:null},{stream:f.stream}).catch(e=>e);await turn();await f.link.stop();connectWait.resolve();assert.match((await connecting).message,/取消/);assert.equal(f.link.state,'closed');assert(f.input.stopped&&f.peers[0].closed);assert.equal(f.calls.filter(c=>c==='activate').length,0);
}
{
 const f=setup();await f.link.connect({token:context.token,lease:null},{stream:f.stream});f.phase('closed');await assert.rejects(f.link.hold(),/过期/);assert(f.input.stopped&&f.peers[0].closed);assert.equal(f.calls.filter(c=>c==='activate').length,0);
}
{
 const f=setup();await f.link.connect({token:context.token,lease:null},{stream:f.stream});await assert.rejects(f.link.start({...context,token:'c'.repeat(64)},{stream:f.stream}),/麦克风/);assert(f.input.stopped);assert.equal(f.calls.filter(c=>c==='activate').length,0);
}
{
 const f=setup();await f.link.prime(f.stream);assert.equal(f.link.state,'primed');assert.equal(f.calls.length,0);assert.equal(f.getMedia(),0);assert.equal(f.link.context,null);
 const peer=f.peers[0];await f.link.start(context,{stream:f.stream});assert.equal(f.peers.length,1);assert.equal(peer.offers,1);assert.equal(f.calls.filter(c=>c==='activate').length,1);assert.equal(f.input.stopped,false);await f.link.stop();assert(peer.closed&&f.input.stopped);
}
{
 const f=setup({slowIce:true});const priming=f.link.prime(f.stream).catch(error=>error);await turn();const peer=f.peers[0];assert.equal(peer.listeners.size,1);
 const late=[...peer.listeners];await f.link.stop();peer.iceGatheringState='complete';for(const changed of late)changed();assert.match((await priming).message,/取消/);assert.equal(peer.listeners.size,0);assert.equal(f.calls.length,0);assert.equal(f.link.prepared,null);assert(peer.closed&&f.input.stopped);
}
{
 const offer=deferred(),f=setup({offer});const priming=f.link.prime(f.stream).catch(error=>error);await turn();await f.link.stop();offer.resolve({type:'offer',sdp:'late'});
 assert.match((await priming).message,/取消/);assert.equal(f.calls.length,0);assert.equal(f.link.prepared,null);assert(f.input.stopped&&f.peers[0].closed);
}
{
 const f=setup();f.link.mute(true);await f.link.start(context);assert.equal(f.input.enabled,false);assert.equal(f.link.state,'active');assert.equal(f.calls.filter(c=>c==='activate').length,1);
 f.link.mute(false);assert.equal(f.input.enabled,true);await f.link.stop();assert(f.input.stopped&&f.output.stopped&&f.peers[0].closed&&f.peers[0].stopped);assert.equal(f.audio.srcObject,null);assert.equal(f.link.state,'closed');assert.equal(f.calls.filter(c=>c==='stop').length,1);
}
{
 const f=setup();const result=f.link.start(context).catch(error=>error);await f.link.stop();assert.match((await result).message,/取消/);assert.equal(f.getMedia(),0);assert.equal(f.calls.length,0);
}
{
 const permission=deferred(),f=setup({permission});const result=f.link.start(context).catch(error=>error);await turn();assert.equal(f.getMedia(),1);await f.link.stop();permission.resolve(f.stream);assert.match((await result).message,/取消/);assert(f.input.stopped);assert.equal(f.peers.length,0);assert.equal(f.calls.filter(c=>c!=='stop').length,0);
}
{
 const f=setup({activateError:true});await assert.rejects(f.link.start(context));await turn();assert(f.input.stopped&&f.peers[0].closed);assert.equal(f.calls.filter(c=>c==='activate').length,1);assert.equal(f.calls.filter(c=>c==='stop').length,1);assert.equal(f.link.state,'closed');
}
{
 const f=setup({wrongId:true});await assert.rejects(f.link.start(context),/不匹配/);await turn();assert(f.input.stopped&&f.peers[0].closed);assert.equal(f.calls.filter(c=>c==='activate').length,0);
}
{
 const f=setup({pollBusy:2});await f.link.start(context);assert.equal(f.link.state,'active');assert.equal(f.calls.filter(c=>c==='poll').length,3);assert.equal(f.calls.filter(c=>c==='activate').length,1);await f.link.stop();
}
{
 const f=setup({pollBusy:10});await assert.rejects(f.link.start(context),/HTTP 429/);assert.equal(f.calls.filter(c=>c==='poll').length,3);assert.equal(f.calls.filter(c=>c==='activate').length,0);assert(f.input.stopped);
}
{
 const f=setup({pollBusy:10,pollStatus:403});await assert.rejects(f.link.start(context),/HTTP 403/);assert.equal(f.calls.filter(c=>c==='poll').length,1);assert(f.input.stopped);
}
{
 const f=setup({activateStatus:429});await assert.rejects(f.link.start(context),/HTTP 429/);assert.equal(f.calls.filter(c=>c==='activate').length,1);assert(f.input.stopped);
}
{
 const f=setup({monitorBusy:2,fastMonitor:true});await f.link.start(context);await new Promise(resolve=>setTimeout(resolve,180));assert.equal(f.link.state,'active');assert.equal(f.calls.filter(c=>c==='activate').length,1);assert.equal(f.calls.filter(c=>c==='stop').length,0);await f.link.stop();
}
{
 const f=setup({monitorBusy:2,monitorStatus:403,fastMonitor:true});await f.link.start(context);await new Promise(resolve=>setTimeout(resolve,20));assert.equal(f.link.state,'closed');assert(f.input.stopped);assert.match(f.link.lastMessage,/HTTP 403/);assert.equal(f.calls.filter(c=>c==='activate').length,1);
}
{
 const f=setup();f.env.isSecureContext=false;await assert.rejects(f.link.start(context),/HTTPS/);assert.equal(f.getMedia(),0);assert.equal(f.calls.length,0);
}
{
 const f=setup();await f.link.start(context);const pc=f.peers[0];
 pc.connectionState='disconnected';pc.onconnectionstatechange();await turn();
 assert.equal(f.input.enabled,false);assert.equal(f.link.state,'active');
 f.link.mute(false);assert.equal(f.input.enabled,false);
 pc.connectionState='connected';pc.onconnectionstatechange();assert.equal(f.input.enabled,true);
 f.link.mute(true);pc.connectionState='disconnected';pc.onconnectionstatechange();
 pc.connectionState='connected';pc.onconnectionstatechange();assert.equal(f.input.enabled,false);
 assert.equal(f.calls.filter(c=>c==='activate').length,1);
 pc.connectionState='failed';pc.onconnectionstatechange();await turn();
 assert(f.input.stopped);assert.equal(f.link.state,'closed');
}
{
 const f=setup();await f.link.start(context);
 let expire;
 const schedule=f.link.env.setTimeout;
 f.link.env.setTimeout=(fn,ms)=>ms===3000?(expire=fn,123):schedule(fn,ms);
 f.peers[0].connectionState='disconnected';f.peers[0].onconnectionstatechange();
 expire();await turn();
 assert(f.input.stopped);assert.equal(f.link.state,'closed');
 assert.equal(f.calls.filter(c=>c==='activate').length,1);
}
{
 const f=setup();await f.link.start(context);const pc=f.link.pc,session=f.link.session,g=f.link.generation,stream=f.link.stream;
 f.link.updateAuthentication(context.token,'e'.repeat(64));assert.equal(f.link.pc,pc);assert.equal(f.link.session,session);assert.equal(f.link.generation,g);assert.equal(f.link.stream,stream);assert.equal(f.link.state,'active');
 await f.link.poll(g);assert.equal(f.requests.at(-1).token,'e'.repeat(64));assert.equal(f.calls.filter(c=>c==='activate').length,1);
 assert.throws(()=>f.link.updateAuthentication(context.token,'f'.repeat(64)),/已变化/);assert.equal(f.link.context.token,'e'.repeat(64));await f.link.stop();
}
{
 const f=setup();await f.link.connect({token:context.token,lease:null},{stream:f.stream});f.link.updateAuthentication(context.token,'e'.repeat(64));
 await f.link.start({...context,token:'e'.repeat(64)},{stream:f.stream});assert.equal(f.peers.length,1);assert.equal(f.calls.filter(c=>c==='connect').length,1);assert.equal(f.calls.filter(c=>c==='prepare').length,0);assert.equal(f.calls.filter(c=>c==='activate').length,1);await f.link.stop();
}
{
 const f=setup({reject:({command})=>command.op==='connect'?{status:400,body:{error:'media_no_relay_candidate',offer:'private_sdp'}}:null});
 await assert.rejects(f.link.connect({token:context.token,lease:null},{stream:f.stream}),error=>
  error.status===400&&/声音预连接未获确认.*没有连上声音中继/.test(error.message)&&!/private_sdp/.test(error.message));
 assert.deepEqual(f.calls,['connect','stop']);assert(f.input.stopped&&f.peers[0].closed);
}
// Behind a tunnel or router without a relay: tried once, then a useful reason.
{
 const f=setup({unnamed:true,directBlocked:'closed'});
 await assert.rejects(f.link.connect({token:context.token,lease:null},{stream:f.stream}),/隧道、代理或路由转换.*HTTPS 地址/);
 assert.deepEqual(f.calls,['connect','poll','stop']);assert(f.input.stopped);assert.equal(f.peers.length,1);
}
{
 const f=setup({unnamed:true});await f.link.start(context);assert.equal(f.link.path,'direct');await f.link.stop();assert.equal(f.link.path,null);
}
// Direct does not get through: the relay once, on the same microphone, and only
// then activated. The next connection goes there straight away.
for(const op of ['connect','prepare']){
 const f=setup({directBlocked:'closed'});f.link.relayAvailable=true;
 if(op==='connect')await f.link.connect({token:context.token,lease:null},{stream:f.stream});
 await f.link.start(context,{stream:f.stream});
 assert.equal(f.link.state,'active');assert.equal(f.link.path,'relay');assert(!f.input.stopped&&f.input.enabled);
 assert.deepEqual(f.calls.slice(0,6),[op,'poll','stop','relay',op,'poll']);
 assert.equal(f.calls.filter(c=>c==='activate').length,1);
 assert.deepEqual(f.peers.map(p=>[p.relay,p.closed]),[[false,true],[true,false]]);
 const sessions=f.requests.filter(r=>r.command.op===op).map(r=>r.command.session);assert.notEqual(sessions[0],sessions[1]);
 assert.equal(f.requests.find(r=>r.command.op==='relay').lease===null,op==='connect');
 await f.link.stop();f.calls.length=0;f.input.readyState='live';f.input.stopped=false;f.input.enabled=false;
 await f.link.start(context,{stream:f.stream});assert.deepEqual(f.calls.slice(0,3),['relay','prepare','poll']);
 await f.link.stop();
}
// A relay that fails is not tried again on the spot, nor replaced by direct.
{
 let down=false;const f=setup({directBlocked:'closed',reject:({command})=>down&&command.relay?{status:503}:null});f.link.relayAvailable=true;
 await f.link.start(context,{stream:f.stream});await f.link.stop();
 down=true;f.calls.length=0;f.input.readyState='live';f.input.stopped=false;f.input.enabled=false;
 await assert.rejects(f.link.start(context,{stream:f.stream}),error=>error.status===503);
 assert.deepEqual(f.calls,['relay','prepare','stop']);
}
// A refusal by the device is never answered with another path.
for(const status of [401,403,409,429]){
 const f=setup({reject:({command})=>command.op==='prepare'?{status}:null});f.link.relayAvailable=true;
 await assert.rejects(f.link.start(context),error=>error.status===status);assert.deepEqual(f.calls,['prepare','stop']);assert(!f.link.relayed());
}
// The chosen route holds in both directions, and a failed relay stays failed.
{
 const f=setup({directBlocked:'closed',noRelay:true});f.link.relayAvailable=true;f.link.setRoute('direct');f.link.setRoute('anything');
 await assert.rejects(f.link.start(context),/握手未完成/);assert(!f.calls.includes('relay'));assert.equal(f.peers.length,1);
}
{
 const f=setup({reject:({command})=>command.op==='relay'?{status:503}:null});f.link.relayAvailable=true;f.link.setRoute('relay');
 await assert.rejects(f.link.start(context),/中继暂时不可用/);assert(!f.calls.includes('prepare'));assert(f.input.stopped);
}
for(const relayUrl of ['turn:relay.example.org:5349?transport=tcp','turns:relay.example.org@elsewhere:1?transport=tcp','https://relay.example.org','turns:relay.example.org:5349']){
 const f=setup({relayUrl});f.link.setRoute('relay');await assert.rejects(f.link.start(context),/中继响应无效/);assert(!f.peers.some(p=>p.relay));
}
// Answering never depends on the relay: the microphone stays, and what follows
// the answer may still use it.
{
 let down=true;const f=setup({reject:({command})=>down&&command.op==='relay'?{status:503}:null});f.link.relayAvailable=true;f.link.setRoute('relay');
 await f.link.preanswer({token:context.token,lease:null},{stream:f.stream});
 assert.equal(f.link.state,'primed');assert(!f.input.stopped);assert(!f.calls.includes('connect'));
 down=false;await f.link.start(context,{stream:f.stream});assert.equal(f.link.path,'relay');assert.equal(f.link.state,'active');await f.link.stop();
}
{
 const f=setup();f.link.relayAvailable=true;f.link.setRoute('relay');
 await f.link.preanswer({token:context.token,lease:null},{stream:f.stream});assert.equal(f.link.state,'ready');
 await f.link.start(context,{stream:f.stream});assert.equal(f.link.path,'relay');assert.equal(f.calls.filter(c=>c==='relay').length,1);await f.link.stop();
}
{
 const f=setup({directBlocked:'closed'});f.link.relayAvailable=true;
 await f.link.preanswer({token:context.token,lease:null},{stream:f.stream});assert.equal(f.link.state,'primed');assert(f.link.relayed());assert(!f.input.stopped);await f.link.stop();
}
// Only sound that was running for a call can be lost; closing it is not a loss.
{
 const f=setup();let lost=0;f.link.onlost=()=>{++lost;assert.equal(f.link.state,'closed');};
 await f.link.start(context,{stream:f.stream});await f.link.stop();assert.equal(lost,0);
}
{
 const f=setup();let lost=0;f.link.onlost=()=>++lost;
 await f.link.start(context,{stream:f.stream});f.link.pc.connectionState='failed';f.link.pc.onconnectionstatechange();
 assert.equal(lost,1);assert.equal(f.link.state,'closed');assert(f.input.stopped);
}
{
 const f=setup();let lost=0;f.link.onlost=()=>++lost;
 await f.link.connect({token:context.token,lease:null},{stream:f.stream});f.link.pc.connectionState='failed';f.link.pc.onconnectionstatechange();
 assert.equal(lost,0);assert.equal(f.link.state,'closed');
}
{
 const f=setup({reject:({command})=>command.op==='prepare'?{status:400,body:{error:'confidential_backend_text'}}:null});
 await assert.rejects(f.link.start(context),error=>
  error.status===400&&/通话声音协商未获确认/.test(error.message)&&!/confidential_backend_text|避开代理/.test(error.message));
 assert.deepEqual(f.calls,['prepare','stop']);
}
for(const [status,code,hint] of [[410,'media_preflight_expired',/已过期/],[400,'request_denied',/可能已经结束/]]){
 let expire=false;
 const f=setup({reject:({command})=>expire&&command.op==='poll'?{status,body:{error:code}}:null});
 await f.link.connect({token:context.token,lease:null},{stream:f.stream});
 expire=true;
 await assert.rejects(f.link.hold(),error=>error.status===status&&/核对声音连接/.test(error.message)&&hint.test(error.message));
 assert(f.input.stopped&&f.peers[0].closed);assert.equal(f.calls.filter(op=>op==='activate').length,0);
}
console.log('Web media lifecycle passed: single activation, authentication rotation without reconnect, late permission cancellation, mute, close, lost replies, identity and secure-context gates');

// The audio device and the call can stop independently. Never show a closed
// device as a working microphone just because the transport is still active.
for(const fault of [{pcm_opened:false}, {failure:'synthetic_failure'}]){
 for(const during of ['activate','monitor']){
  const f=setup();
  const fetch=f.env.fetch;
  const observed=deferred();
  f.env.fetch=async (url,req)=>{
   const reply=await fetch(url,req);
   const op=JSON.parse(req.body).command.op;
   if((during==='activate'&&op==='activate')||(during==='monitor'&&op==='poll'&&f.link.state==='active')){
    const payload=await reply.json();Object.assign(payload.result,fault);
    observed.resolve();return {...reply,json:async()=>payload};
   }
   return reply;
  };
  if(during==='activate'){
   await assert.rejects(f.link.start(context),/未就绪/);
   assert(!f.states.includes('active'));
  }else{
   const wait=f.link.wait.bind(f.link);
   f.link.wait=(ms,g)=>ms===1000?wait(1,g):wait(ms,g);
   await f.link.start(context);
   await observed.promise;await turn();
  }
  assert.equal(f.link.state,'closed',during+' must verify that PCM is open');
  assert(f.input.stopped && f.output.stopped && f.peers[0].closed);
  assert.equal(f.audio.srcObject,null);
  assert.equal(f.calls.filter(c=>c==='activate').length,1);
  assert.equal(f.calls.filter(c=>c==='stop').length,1);
  assert.equal(f.getMedia(),1);
  assert(!f.link.lastMessage.includes('synthetic_failure'));
 }
}
console.log('PASS audio rejects contradictory activation and closes on device loss without reconnecting');
// A stale monitor must neither use the new session nor close its microphone.
{
 const f=setup(),response=deferred(),entered=deferred();
 await f.link.start(context);
 const old=f.link.generation;
 const wait=f.link.wait,poll=f.link.poll;
 f.link.wait=async()=>{};
 f.link.poll=()=>{entered.resolve();return response.promise;};
 const monitor=f.link.monitor(old);
 await entered.promise;
 f.link.wait=wait;f.link.poll=poll;
 await f.link.stop();
 f.input.stopped=false;f.input.readyState='live';
 await f.link.start({...context,token:'c'.repeat(64)});
 response.resolve({phase:'closed',pcm_opened:false});
 await monitor;
 assert.equal(f.link.state,'active');
 assert.equal(f.input.stopped,false);
 const before=f.calls.length;
 await assert.rejects(f.link.poll(old),/取消/);
 assert.equal(f.calls.length,before,'stale poll reached the next session');
 await f.link.stop();
}
console.log('PASS stale monitor isolation');

// Answering: connect first, but never lose a ringing call to a failed connection.
{
 const f=setup();await f.link.preanswer({token:context.token,lease:null},{stream:f.stream});
 assert.equal(f.link.state,'ready');assert.equal(f.input.enabled,false);assert(f.requests.every(r=>r.lease===null));
 await f.link.start(context,{stream:f.stream});
 assert.deepEqual(f.calls.filter(c=>c!=='poll'),['connect','activate']);assert.equal(f.peers.length,1);assert(f.input.enabled);
 await f.link.stop();
}
{
 // The automatic test prepares locally while it waits, then connects on ringing.
 const f=setup();await f.link.prime(f.stream);await f.link.preanswer({token:context.token,lease:null},{stream:f.stream});
 assert.equal(f.link.state,'ready');assert.equal(f.input.stopped,false);assert(f.peers[0].closed&&!f.peers[1].closed);await f.link.stop();assert(f.input.stopped);
}
async function answersAnyway(f,answering){
 await answering;
 assert.equal(f.link.state,'primed');assert.equal(f.input.stopped,false);assert.equal(f.input.enabled,false);assert.equal(f.getMedia(),0);
 assert.equal(f.peers.length,2);assert(f.peers[0].closed&&!f.peers[1].closed);
 assert.equal(f.link.context,null);
 await f.link.start(context,{stream:f.stream});assert.equal(f.link.state,'active');assert(f.input.enabled);
 assert.equal(f.calls.filter(c=>c==='connect').length,1);assert.equal(f.calls.filter(c=>c==='prepare').length,1);assert.equal(f.calls.filter(c=>c==='activate').length,1);
 await f.link.stop();assert(f.input.stopped);
}
for(const status of [403,409,429,503]){
 const f=setup({reject:({command})=>command.op==='connect'?{status,body:{}}:null});
 await answersAnyway(f,f.link.preanswer({token:context.token,lease:null},{stream:f.stream}));
}
{
 const connectWait=deferred(),f=setup({connectWait});
 await answersAnyway(f,f.link.preanswer({token:context.token,lease:null},{stream:f.stream,limit:20}));
 // The late reply of the abandoned attempt changes nothing.
 connectWait.resolve();await turn();assert.equal(f.link.state,'closed');
}
{
 const connectWait=deferred(),f=setup({connectWait});
 const answering=f.link.preanswer({token:context.token,lease:null},{stream:f.stream});await turn();await turn();
 f.peers[0].connectionState='failed';f.peers[0].onconnectionstatechange();
 await answersAnyway(f,answering);
}
{
 const connectWait=deferred(),f=setup({connectWait});
 const answering=f.link.preanswer({token:context.token,lease:null},{stream:f.stream}).catch(e=>e);await turn();await turn();await f.link.stop();
 assert.match((await answering).message,/取消|abort/i);assert.equal(f.link.state,'closed');assert(f.input.stopped);assert.equal(f.peers.length,1,'cancelling is not a failed connection');
}
{
 const connectWait=deferred(),f=setup({connectWait});
 const answering=f.link.preanswer({token:context.token,lease:null},{stream:f.stream}).catch(e=>e);await turn();await turn();
 f.input.readyState='ended';f.input.onended();assert((await answering) instanceof Error);assert.equal(f.link.state,'closed');assert.equal(f.peers.length,1);
}
{
 // Once connected, a lost connection closes the sound as it always did.
 const f=setup();await f.link.preanswer({token:context.token,lease:null},{stream:f.stream});
 f.peers[0].connectionState='failed';f.peers[0].onconnectionstatechange();assert.equal(f.link.state,'closed');assert(f.input.stopped);
}
console.log('PASS connects before answering and answers anyway');

// A lost status reply on a weak network is not the device ending the sound.
async function monitored(error,{connected=true,lasting=false}={}){
 const f=setup();let clock=0,failures=0,polls=0;f.env.performance={now:()=>clock};
 const wait=f.link.wait.bind(f.link);f.link.wait=(ms,g)=>{if(ms!==1000)return wait(ms,g);clock+=ms;return new Promise((a,b)=>setImmediate(()=>g===f.link.generation?a():b(Error('done'))));};
 const poll=f.link.poll.bind(f.link);
 f.link.poll=async g=>{if(f.link.state!=='active')return poll(g);polls++;if(lasting||failures<5){failures++;throw error;}return poll(g);};
 await f.link.start(context);f.peers[0].connectionState=connected?'connected':'connecting';
 for(let i=0;i<60&&f.link.state==='active'&&polls<14;i++)await turn();
 const result={state:f.link.state,failures,clock,stopped:f.input.stopped};await f.link.stop();return result;
}
for(const error of [new TypeError('Failed to fetch'),new DOMException('late','AbortError')]){
 const r=await monitored(error);assert.equal(r.state,'active');assert.equal(r.failures,5);
 const lost=await monitored(error,{lasting:true});assert.equal(lost.state,'closed');assert(lost.stopped);assert.equal(lost.clock,10000);
 const gone=await monitored(error,{connected:false});assert.equal(gone.state,'closed');assert.equal(gone.failures,1);
}
for(const error of [Object.assign(Error('refused'),{status:403}),Object.assign(Error('down'),{status:503}),Error('声音响应不匹配')]){
 const r=await monitored(error);assert.equal(r.state,'closed');assert.equal(r.failures,1);assert(r.stopped);
}
console.log('PASS sound survives lost replies for ten seconds, never a refusal');

{
for(const paused of [false,true]){
 const f=setup();let clock=0,reads=0;f.env.performance={now:()=>clock};
 const rows=[[{type:'outbound-rtp',kind:'audio'}],[{type:'inbound-rtp',kind:'audio',packetsReceived:0,jitterBufferEmittedCount:960}],
  [{type:'inbound-rtp',kind:'video',packetsReceived:9,jitterBufferEmittedCount:9}],[{type:'inbound-rtp',kind:'audio',packetsReceived:3,jitterBufferEmittedCount:0}],
  [{type:'inbound-rtp',kind:'audio',packetsReceived:3,jitterBufferEmittedCount:960}]];
 const wait=f.link.wait.bind(f.link);f.link.wait=(ms,g)=>{clock+=ms;return ms===1000?wait(ms,g):turn();};
 const peer=f.link.peer.bind(f.link);f.link.peer=async(...a)=>{const r=await peer(...a);r.pc.getStats=async()=>rows[Math.min(reads++,rows.length-1)];return r;};
 f.audio.play=async()=>{f.audio.paused=paused;};await f.link.start(context);for(let i=0;i<20;i++)await turn();
 if(paused)assert.equal(f.link.heardAt,null,'A paused page has played nothing');else assert.equal(reads,rows.length,'Only packets that were played count');
 f.audio.paused=false;await turn();await turn();await turn();assert.equal(typeof f.link.heardAt,'number');
 const total=reads;for(let i=0;i<5;i++)await turn();assert.equal(reads,total,'Stops once known');
 await f.link.stop();assert.equal(f.link.heardAt,null);
}}
console.log('PASS first sound is what the browser played, from counters only');
