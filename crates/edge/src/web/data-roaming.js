// SPDX-License-Identifier: AGPL-3.0-only
import { transientReadError } from './console.js';

export function bindDataRoaming({$,auth,signedIn,sessionEpoch,run,login}) {
 let dataRoaming=null,roamingRead=null,roamingWrite=null,roamingIntent=null,roamingNeedsLogin=false,roamingMessage='';
 const roamingDialog=$('data-roaming-dialog'),roamingAck=$('data-roaming-ack');
 const roamingSubmit=$('data-roaming-submit'),roamingToggle=$('data-roaming-toggle'),roamingStatus=$('data-roaming-state');
 function drawDataRoaming(){
  const enabled=dataRoaming?.enabled===true;
  roamingToggle.setAttribute('aria-checked',dataRoaming?.available===true?String(enabled):'false');
  $('data-roaming-label').textContent=dataRoaming?.available===true?(enabled?'开启':'关闭'):dataRoaming?.available===false?'不可用':'未读取';
  roamingToggle.disabled=!signedIn()||dataRoaming?.available!==true||!!roamingWrite||roamingNeedsLogin;
  $('data-roaming-login').hidden=!roamingNeedsLogin;
  roamingStatus.textContent=roamingMessage||(!signedIn()?'请用所有者身份登录。':
   dataRoaming?.available===true?(enabled?'国际数据漫游已开启。':'国际数据漫游已关闭。'):
   (dataRoaming?.reason||(dataRoaming?.available===false?'设备当前未提供漫游设置。':'正在同步设备状态…')));
 }
 function resetDataRoaming(){
  dataRoaming=null;roamingRead=null;roamingWrite=null;roamingIntent=null;roamingNeedsLogin=false;roamingMessage='';
  if(roamingDialog.open)roamingDialog.close();
  drawDataRoaming();
 }
 function roamingError(error,fallback){
  if(['denied','owner_reauthentication_required'].includes(error?.coreCode)){
   roamingNeedsLogin=true;
   return '请验证所有者身份后重试。';
  }
  return fallback;
 }
 async function readDataRoaming(){
  if(!signedIn()||roamingWrite||roamingRead)return;
  const epoch=sessionEpoch(),job={};
  const valid=()=>roamingRead===job&&epoch===sessionEpoch()&&signedIn();
  roamingRead=job;roamingMessage='';drawDataRoaming();
  try{
   let info;
   for(const delay of [0,180,550,1100]){
    if(delay)await new Promise(resolve=>setTimeout(resolve,delay));
    if(!valid())return;
    try{info=await auth({op:'data_roaming_status'});break;}
    catch(error){if(!transientReadError(error)||delay===1100)throw error;}
   }
   if(!valid())return;
   if(info?.available===true&&(typeof info.enabled!=='boolean'||typeof info.version!=='string'))throw Error('漫游状态无效');
   dataRoaming=info;
   roamingNeedsLogin=false;
  }catch(error){
   if(!valid())return;
   dataRoaming=null;
   roamingMessage=roamingError(error,'暂时无法同步漫游状态，稍后自动重试。');
  }finally{
   if(roamingRead===job){roamingRead=null;drawDataRoaming();}
  }
 }
 async function setDataRoaming(enabled,expected){
  if(roamingWrite||dataRoaming?.available!==true||
   dataRoaming.version!==expected||dataRoaming.enabled===enabled)return;
  const epoch=sessionEpoch(),job={};
  const valid=()=>roamingWrite===job&&epoch===sessionEpoch()&&signedIn();
  roamingRead=null;roamingWrite=job;roamingMessage='正在等待设备确认…';drawDataRoaming();
  let submitted=false;
  try{
   let confirmation=null;
   if(enabled){
    const prepared=await auth({op:'prepare_data_roaming'});if(!valid())return;
    if(prepared?.version!==expected){
     dataRoaming=null;roamingMessage='SIM 或蜂窝数据配置已变更，正在重新同步。';return;
    }
    if(!/^[0-9a-f]{32}$/.test(prepared.confirmation??''))throw Error('设备未给出有效确认');
    confirmation=prepared.confirmation;
   }
   submitted=true;
   const result=await auth({op:'set_data_roaming',enabled,confirmation});if(!valid())return;
   if(result?.state!=='pending'||typeof result.request_id!=='string')throw Error('设备没有确认接收请求');
   for(let index=0;index<12;index++){
    await new Promise(resolve=>setTimeout(resolve,1250));if(!valid())return;
    let info;
    try{info=await auth({op:'data_roaming_status'});}
    catch(error){if(transientReadError(error))continue;throw error;}
    if(!valid())return;
    if(info?.last_request_id!==result.request_id)continue;
    dataRoaming=info;
    roamingMessage=info.applied===true&&info.enabled===enabled?'':'设备未应用漫游设置。';
    return;
   }
   throw Error('设备尚未回复');
  }catch(error){
   if(!valid())return;
   if(submitted)dataRoaming=null;
   roamingMessage=roamingError(error,submitted?'操作结果待核对，设备状态将自动同步。':'暂时无法确认开启，请稍后重试。');
  }finally{
   if(roamingWrite===job){roamingWrite=null;drawDataRoaming();}
  }
 }
 async function toggleDataRoaming(){
  if(roamingToggle.disabled||roamingDialog.open)return;
  if(dataRoaming.enabled){await setDataRoaming(false,dataRoaming.version);return;}
  if(!confirm('开启国际数据漫游可能产生高额费用。是否继续？'))return;
  roamingIntent={epoch:sessionEpoch(),version:dataRoaming.version};
  roamingAck.checked=false;roamingSubmit.disabled=true;roamingDialog.returnValue='';roamingDialog.showModal();
 }
 roamingAck.onchange=()=>{roamingSubmit.disabled=!roamingAck.checked;};
 roamingDialog.addEventListener('close',()=>{
  const intent=roamingIntent,allowed=roamingDialog.returnValue==='enable'&&roamingAck.checked;
  roamingIntent=null;roamingAck.checked=false;roamingSubmit.disabled=true;
  if(allowed&&intent?.epoch===sessionEpoch())void run(()=>setDataRoaming(true,intent.version));
 });
 $('data-roaming-toggle').onclick=()=>run(toggleDataRoaming);
 $('data-roaming-login').onclick=()=>run(async()=>{await login();await readDataRoaming();});
 function poll(){if(!roamingNeedsLogin&&!roamingDialog.open)return readDataRoaming();}
 drawDataRoaming();
 return {read:readDataRoaming,reset:resetDataRoaming,poll};
}
