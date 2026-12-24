// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { bindBluetooth } from '../crates/edge/src/web/bluetooth.js';

function harness(initialToken, server, confirmation = true) {
 const nodes = new Map(), requests = [];
 const $ = id => {
  if (!nodes.has(id)) nodes.set(id,{attrs:new Map(),setAttribute(name,value){this.attrs.set(name,value);}});
  return nodes.get(id);
 };
 const state={token:initialToken,epoch:0};
 const send = command => { requests.push(command); return server(command); };
 const panel=bindBluetooth({
  $,auth:send,nasAuth:(op,fields)=>send({op:'nas_bluetooth',request:{...fields,op,token:state.token}}),
  signedIn:()=>!!state.token,sessionEpoch:()=>state.epoch,login:async()=>{},
  confirm:()=>confirmation,delay:async()=>{},clock:()=>0,timers:{setTimeout:()=>1,clearTimeout(){}}
 });
 return {state,$,requests,read:panel.read,apply:()=>$('bt-mode-apply').onclick(),reset:panel.reset};
}
const healthy = {mode:'airsim',effective:'airsim',healthy:true,can_switch:true,nas_configured:false};
{
 const h = harness(null, () => {throw Error('unexpected command');});
 await h.read();
 assert.equal(h.requests.length,0);
 assert.equal(h.$('bt-mode-login').hidden,false);
 assert.equal(h.$('bt-mode-airsim').disabled,true);
}
{
 let attempts = 0;
 const h = harness('owner', () => {
  if (++attempts < 2) throw {coreCode:'busy'};
  return healthy;
 });
 await h.read();
 assert.equal(h.requests.length,2);
 assert.ok(h.requests.every(request => request.op==='bluetooth_mode_status'));
 assert.equal(h.$('bt-mode-login').hidden,true);
 assert.equal(h.$('bt-mode-airsim').disabled,false);
 assert.equal(h.$('bt-airsim-state').textContent,'使用中');
 assert.equal(h.$('bt-mode-nassimhub').disabled,true);
 assert.equal(h.$('bt-mode-apply').disabled,true);
}
{
 let calls = 0;
 const h = harness('owner', command => {
  if (command.op==='bluetooth_mode_set') {
   assert.equal(command.expected,'airsim');
   assert.equal(command.mode,'nassimhub');
   calls++;
   return {mode:'airsim',pending:'nassimhub',nas_configured:true};
  }
  if(calls===1)return {...healthy,mode:'nassimhub',effective:'nassimhub',nas_configured:true};
  return {...healthy,nas_configured:true};
 });
 await h.read();h.$('bt-mode-nassimhub').onclick();
 assert.equal(h.$('bt-mode-apply').disabled,false);
 await h.apply();
 assert.equal(calls,1);
 assert.equal(h.$('bt-nas-state').textContent,'使用中');
}
{
 const h = harness('owner', command => {
  if(command.op==='bluetooth_mode_set')throw {coreCode:'owner_reauthentication_required'};
  return {...healthy,nas_configured:true};
 });
 await h.read();h.$('bt-mode-nassimhub').onclick();await h.apply();
 assert.equal(h.$('bt-mode-login').hidden,false);
 assert.equal(h.$('bt-mode-apply').disabled,true);
 assert.match(h.$('bt-mode-status').textContent,/重新验证/);
 assert.equal(h.requests.filter(request=>request.op==='bluetooth_mode_set').length,1);
}
{
 let done;
 const h = harness('owner', () => new Promise(resolve=>{done=resolve;}));
 const first=h.read();await h.read();
 assert.equal(h.requests.length,1);
 h.state.token=null;h.state.epoch++;h.reset();
 done(healthy);await first;
 assert.equal(h.$('bt-mode-airsim').disabled,true);
 assert.equal(h.$('bt-mode-login').hidden,false);
}
{
 const id='a'.repeat(24);
 let bound=true;
 const h=harness('owner',command=>{
  if(command.op==='bluetooth_mode_status')return {...healthy,mode:'nassimhub',effective:'nassimhub',nas_configured:true};
  assert.equal(command.op,'nas_bluetooth');
  const request=command.request;
  assert.equal(request.token,'owner');
  if(request.op==='airsim_status')return {enabled:true,pairings:bound?[{id}]:[]};
  if(request.op==='airsim_revoke'){assert.equal(request.pairing_id,id);bound=false;return {revoked:true};}
  assert.equal(request.op,'airsim_open_pairing');
  assert.equal(bound,false);
  return {code:'000042',expires_at:200};
 });
 await h.read();await h.$('bt-nas-binding-read').onclick();
 assert.equal(h.$('bt-nas-binding-code').disabled,true);
 assert.equal(h.$('bt-nas-binding-revoke').hidden,false);
 await h.$('bt-nas-binding-code').onclick();
 assert.equal(h.requests.filter(c=>c.request?.op==='airsim_open_pairing').length,0);
 await h.$('bt-nas-binding-revoke').onclick();
 assert.equal(h.$('bt-nas-binding-revoke').hidden,true);
 assert.equal(h.$('bt-nas-binding-code').disabled,false);
 await h.$('bt-nas-binding-code').onclick();
 assert.match(h.$('bt-nas-binding-status').textContent,/000042/);
 h.state.token=null;h.reset();
 assert.equal(h.$('bt-nas-binding-read').disabled,true);
 assert.doesNotMatch(h.$('bt-nas-binding-status').textContent,/000042/);
}
{
 let failure=null;
 const h=harness('owner',command=>{
  if(failure)throw failure;
  if(command.op==='bluetooth_mode_status')return {...healthy,mode:'nassimhub',effective:'nassimhub',nas_configured:true};
  return {enabled:true,pairings:[{id:'a'.repeat(24)}]};
 });
 await h.read();
 await h.$('bt-nas-binding-read').onclick();
 failure={httpStatus:403};
 await h.$('bt-nas-binding-read').onclick();
 assert.equal(h.$('bt-mode-login').hidden,false);
 assert.match(h.$('bt-mode-status').textContent,/重新验证/);
 assert.equal(h.$('bt-nas-state').textContent,'待查询');
 assert.equal(h.$('bt-nas-binding-revoke').disabled,true);
 failure=null;
 await h.$('bt-mode-login').onclick();
 assert.equal(h.$('bt-nas-state').textContent,'使用中');
 assert.equal(h.$('bt-mode-login').hidden,true);
 failure=Error('offline');
 await h.read();
 assert.equal(h.$('bt-nas-state').textContent,'待查询');
 assert.equal(h.$('bt-mode-airsim').disabled,true);
 assert.equal(h.$('bt-mode-read').disabled,false);
}
{
 let release,entered;
 const started=new Promise(resolve=>{entered=resolve;});
 const h=harness('owner',command=>{
  if(command.op==='bluetooth_mode_status')return {...healthy,mode:'nassimhub',effective:'nassimhub',nas_configured:true};
  if(command.request.op==='airsim_status')return {enabled:true,pairings:[]};
  assert.equal(command.request.op,'airsim_open_pairing');
  return new Promise(resolve=>{release=resolve;entered();});
 });
 await h.read();await h.$('bt-nas-binding-read').onclick();const pending=h.$('bt-nas-binding-code').onclick();
 await started;h.state.epoch++;h.reset();release({code:'012345',expires_at:200});await pending;
 assert.doesNotMatch(h.$('bt-nas-binding-status').textContent,/012345/);
}
for (const scenario of ['cancel','changed','uncertain','ok']) {
 const selected='a'.repeat(24);
 let reads=0, revoked=false, issued=false;
 const h=harness('owner',command=>{
  const req=command.request;
  if (!req) return healthy;
  if (req.op==='airsim_status') {
   reads++;
   return {enabled:true,pairings:revoked?[]:[{id:scenario==='changed'&&reads>1?'b'.repeat(24):selected}]};
  }
  if (req.op==='airsim_revoke') {
   assert.equal(req.pairing_id,selected);
   revoked=true;
   return {revoked:scenario!=='uncertain'};
  }
  assert.equal(req.op,'airsim_open_pairing');
  assert.equal(revoked,true);
  issued=true;
  return {code:'012345',expires_in_seconds:60};
 },scenario!=='cancel');
 await h.read();
 await h.$('bt-nas-binding-read').onclick();
 await h.$('bt-nas-binding-standby').onclick();
 assert.equal(revoked,['ok','uncertain'].includes(scenario));
 assert.equal(issued,scenario==='ok');
 assert.equal(h.$('bt-nas-binding-status').textContent.includes('012345'),issued);
}
console.log('Bluetooth mode UI passed: current session, busy retry, pending read, unconfigured NAS, single confirmed switch, recent-owner requirement and logout fencing.');
