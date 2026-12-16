// SPDX-License-Identifier: AGPL-3.0-only
import { transientReadError } from './console.js';

const REQUEST_ID=/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
function checkedState(info){
 if(typeof info?.available!=='boolean'||(info.available&&
    (typeof info.enabled!=='boolean'||typeof info.version!=='string'||!info.version.trim())))
  throw Error('漫游状态无效');
 return info;
}
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const WAIT_MS=10_000;
const GRANT_DEFAULT_MS=60_000;

export function bindDataRoaming({$,auth,signedIn,sessionEpoch,run,login,lineKey=()=>null,delay=sleep,
 now=()=>performance.now(),startTimer=setInterval,stopTimer=clearInterval}) {
 let unresolved=null;
 let dataRoaming=null,roamingRead=null,roamingWrite=null,roamingIntent=null,roamingNeedsLogin=false,roamingMessage='';
 const roamingDialog=$('data-roaming-dialog'),roamingForm=$('data-roaming-form');
 const roamingTitle=$('data-roaming-confirm-title'),roamingStep=$('data-roaming-step');
 const roamingNote=$('data-roaming-confirm-note');
 const roamingSubmit=$('data-roaming-submit'),roamingToggle=$('data-roaming-toggle'),roamingStatus=$('data-roaming-state');
 const roamingAck=$('data-roaming-ack');
 const lineInvalid=intent=>intent.line!==null&&(lineKey()!==intent.line||lineKey()==='not-ready');
 function drawDataRoaming(){
  const enabled=dataRoaming?.enabled===true;
  const lineBlocked=lineKey()==='not-ready';
  roamingToggle.setAttribute('aria-checked',dataRoaming?.available===true?String(enabled):'false');
  $('data-roaming-label').textContent=dataRoaming?.available===true?(enabled?'开启':'关闭'):dataRoaming?.available===false?'不可用':'未读取';
  roamingToggle.disabled=!signedIn()||lineBlocked||dataRoaming?.available!==true||!!roamingRead||!!roamingWrite||roamingNeedsLogin;
  $('data-roaming-login').hidden=!roamingNeedsLogin;
  const needsManualAck=!!unresolved&&!unresolved.id&&dataRoaming?.available===true&&!roamingWrite&&!roamingNeedsLogin;
  if(roamingAck){roamingAck.hidden=!needsManualAck;roamingAck.disabled=!!roamingRead||!!roamingWrite;}
  const current=dataRoaming?.available===true?
   (enabled?'普通蜂窝数据配置允许漫游，不代表正在漫游。':'普通蜂窝数据配置禁止漫游。'):
   (dataRoaming?.reason||(dataRoaming?.available===false?'设备当前未提供漫游设置。':'正在同步设备状态…'));
  const unresolvedNote=!unresolved?'':
   unresolved.id?'上次操作结果待核对。':
   dataRoaming?.available===true?'（上次请求未收到受理回执，无关联 ID，请核对当前读数后确认，不会重发。）':'上次操作结果待核对。';
  roamingStatus.textContent=roamingMessage||(!signedIn()?'请用所有者身份登录。':
   (dataRoaming?.available===true&&unresolved&&!unresolved.id?`当前读数：${current}${unresolvedNote}`:unresolvedNote+current));
 }
 function closeConfirmation(){
  if(roamingIntent?.timer!=null)stopTimer(roamingIntent.timer);
  roamingIntent=null;
  roamingSubmit.disabled=true;
  if(roamingDialog.open)roamingDialog.close();
 }
 function resetDataRoaming(){
  dataRoaming=null;roamingRead=null;roamingWrite=null;roamingNeedsLogin=false;roamingMessage='';
  if(!signedIn()||unresolved?.epoch!==sessionEpoch())unresolved=null;
  closeConfirmation();
  drawDataRoaming();
 }
 function roamingError(error,fallback){
  if(['denied','owner_reauthentication_required'].includes(error?.coreCode)||[401,403].includes(error?.httpStatus)){
   roamingNeedsLogin=true;dataRoaming=null;
   return '请验证所有者身份后重试。';
  }
  if(['stale','conflict','precondition_failed','version_mismatch','line_unavailable'].includes(error?.coreCode)||error?.httpStatus===409){
   dataRoaming=null;
   return 'SIM 或漫游状态已变更，请重新核对当前设置。';
  }
  return fallback;
 }
 function syncLine(){
  if(roamingIntent&&lineInvalid(roamingIntent)){
   closeConfirmation();
   dataRoaming=null;
   roamingMessage='SIM 线路已变更或不可用，已取消开启，请重新核对。';
   drawDataRoaming();
   return;
  }
  if(lineKey()==='not-ready'&&dataRoaming){
   dataRoaming=null;
   drawDataRoaming();
  }
 }
 function acceptState(info){
  dataRoaming=checkedState(info);
  if(roamingIntent&&(dataRoaming.version!==roamingIntent.version||dataRoaming.enabled!==false)){
   closeConfirmation();
  }
  roamingNeedsLogin=false;
  roamingMessage='';
  if(!unresolved)return;
  if(unresolved.epoch!==sessionEpoch()){unresolved=null;return;}
  if(!unresolved.id||info.last_request_id!==unresolved.id)return;
  const expected=unresolved;
  unresolved=null;
  if(info.available!==true)roamingMessage='设备未应用漫游设置。'+(info.reason||'请稍后重新核对。');
  else if(info.version!==expected.version)roamingMessage='SIM 或普通数据配置已更换，请核对当前设置。';
  else if(info.applied!==true||info.enabled!==expected.enabled)roamingMessage='设备未应用漫游设置。';
 }
 async function readDataRoaming(){
  if(!signedIn()||roamingWrite||roamingRead)return;
  const epoch=sessionEpoch(),job={};
  const valid=()=>roamingRead===job&&epoch===sessionEpoch()&&signedIn();
  roamingRead=job;roamingMessage='';drawDataRoaming();
  try{
   let info;
   for(const wait of [0,180,550,1100]){
    if(wait)await delay(wait);
    if(!valid())return;
    try{info=await auth({op:'data_roaming_status'});break;}
    catch(error){if(!transientReadError(error)||wait===1100)throw error;}
   }
   if(!valid())return;
   acceptState(info);
  }catch(error){
   if(!valid())return;
   dataRoaming=null;
   roamingMessage=roamingError(error,'暂时无法同步漫游状态，稍后自动重试。');
  }finally{
   if(roamingRead===job){roamingRead=null;drawDataRoaming();}
  }
 }
 async function setDataRoaming(enabled,expected,confirmation=null){
  if(!signedIn()||roamingNeedsLogin||roamingRead||roamingWrite||dataRoaming?.available!==true||
   dataRoaming.version!==expected||dataRoaming.enabled===enabled||
   (enabled&&!/^[0-9a-f]{32}$/.test(confirmation??'')))return;
  const epoch=sessionEpoch(),job={};
  const valid=()=>roamingWrite===job&&epoch===sessionEpoch()&&signedIn();
  roamingRead=null;roamingWrite=job;roamingMessage='正在等待设备确认…';drawDataRoaming();
  try{
   unresolved={epoch,version:expected,enabled,id:null};
   const result=await auth({op:'set_data_roaming',enabled,confirmation});if(!valid())return;
   if(result?.state!=='pending'||typeof result.request_id!=='string'||!REQUEST_ID.test(result.request_id))
    throw Error('设备没有确认接收请求');
   unresolved.id=result.request_id;
   for(let index=0;index<12;index++){
    await delay(1250);if(!valid())return;
    let info;
    try{info=await auth({op:'data_roaming_status'});}
    catch(error){if(transientReadError(error))continue;throw error;}
    if(!valid())return;
    if(info?.last_request_id!==result.request_id)continue;
    acceptState(info);
    return;
   }
   throw Error('设备尚未回复');
  }catch(error){
   if(!valid())return;
   dataRoaming=null;
   if(!unresolved?.id&&(['denied','owner_reauthentication_required','busy'].includes(error?.coreCode)||
      [401,403].includes(error?.httpStatus)))unresolved=null;
   roamingMessage=roamingError(error,'操作结果待核对，设备状态将自动同步。');
  }finally{
   if(roamingWrite===job){roamingWrite=null;drawDataRoaming();}
  }
 }
 async function toggleDataRoaming(){
  if(roamingToggle.disabled||roamingDialog.open)return;
  if(dataRoaming.enabled){await setDataRoaming(false,dataRoaming.version);return;}
  roamingIntent={epoch:sessionEpoch(),version:dataRoaming.version,line:lineKey()};
  roamingStep.textContent='数据漫游 · 1 / 2';
  roamingTitle.textContent='开启数据漫游？';
  roamingNote.textContent='使用漫游数据可能产生额外费用，以运营商账单为准。';
  roamingSubmit.textContent='继续';
  roamingSubmit.disabled=false;
  roamingDialog.showModal();
 }
 const isCurrent=intent=>roamingIntent===intent&&roamingDialog.open&&signedIn()&&
  sessionEpoch()===intent.epoch&&!lineInvalid(intent)&&dataRoaming?.available===true&&
  dataRoaming?.version===intent.version&&dataRoaming.enabled===false;
 function showConfirmationTime(intent){
  if(roamingIntent!==intent)return;
  if(!isCurrent(intent)){
   const changed=lineInvalid(intent);
   closeConfirmation();
   if(changed){roamingMessage='SIM 线路已变更或不可用，已取消开启，请重新核对。';drawDataRoaming();}
   return;
  }
  const time=now();
  if(time>=intent.expires){
   closeConfirmation();
   roamingMessage='确认已过期，请重新开启。';drawDataRoaming();
   return;
  }
  const left=Math.max(0,Math.ceil((intent.ready-time)/1000));
  roamingSubmit.textContent=left?`确定（${left} 秒）`:'确定';
  roamingSubmit.disabled=left>0;
 }
 async function confirmRoaming(){
  const intent=roamingIntent;
  if(!intent||!isCurrent(intent)||roamingSubmit.disabled)return;
  if(intent.confirmation){
   const time=now();
   if(time<intent.ready)return;
   if(time>=intent.expires){showConfirmationTime(intent);return;}
   closeConfirmation();
   await setDataRoaming(true,intent.version,intent.confirmation);
   return;
  }

  roamingSubmit.disabled=true;
  try{
   const prepared=await auth({op:'prepare_data_roaming'});
   if(!isCurrent(intent)){
    if(roamingIntent===intent)closeConfirmation();
    return;
   }
   if(prepared?.version!==intent.version){
    dataRoaming=null;closeConfirmation();
    roamingMessage='SIM 或蜂窝数据配置已变更，正在重新同步。';drawDataRoaming();
    return;
   }
   if(!/^[0-9a-f]{32}$/.test(prepared.confirmation??''))throw Error('设备未给出有效确认');
   const lifetime=prepared.expires_in_seconds==null?GRANT_DEFAULT_MS:prepared.expires_in_seconds*1000;
   if(!Number.isFinite(lifetime)||lifetime<=WAIT_MS)throw Error('确认有效期不足');
   const time=now();
   intent.confirmation=prepared.confirmation;
   intent.ready=time+WAIT_MS;
   intent.expires=time+lifetime;
   roamingStep.textContent='数据漫游 · 2 / 2';
   roamingTitle.textContent='确认开启数据漫游';
   roamingNote.textContent='等待 10 秒后点击「确定」，授权当前 SIM 使用漫游数据。';
   showConfirmationTime(intent);
   intent.timer=startTimer(()=>showConfirmationTime(intent),250);
  }catch(error){
   if(!isCurrent(intent))return;
   closeConfirmation();
   roamingMessage=roamingError(error,'暂时无法准备开启，请稍后重试。');drawDataRoaming();
  }
 }
 roamingForm.addEventListener('submit',event=>{
  if(event.submitter!==roamingSubmit)return;
  event.preventDefault();
  void run(confirmRoaming);
 });
 roamingDialog.addEventListener('close',()=>{
  if(!roamingDialog.open)closeConfirmation();
 });
 $('data-roaming-toggle').onclick=()=>run(toggleDataRoaming);
 $('data-roaming-login').onclick=()=>run(async()=>{await login();await readDataRoaming();});
 if(roamingAck)roamingAck.onclick=()=>{unresolved=null;roamingMessage='';drawDataRoaming();};
 function poll(){if(!roamingNeedsLogin&&!roamingDialog.open)return readDataRoaming();}
 drawDataRoaming();
 return {read:readDataRoaming,reset:resetDataRoaming,poll,syncLine};
}
