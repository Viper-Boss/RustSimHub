// SPDX-License-Identifier: AGPL-3.0-only
import { prove, unhex, hex } from './proof.js';
import { AudioLink } from './media.js';
import { CallTest, archiveEndedOperation } from './call-test.js';
import { ConfigurationIndicator } from './indicator.js';
import { NetworkPanel } from './network.js';
import { EventSync } from './event-sync.js';
import { SmsManager, smsListText, smsDetailText } from './sms-management.js';
import { DailyPhone } from './phone.js';
import { SessionKeeper, forgetTabSession, readTabSession, saveTabSession } from './session.js';
import { ForwardingPanel, ForwardingQuickTest, ForwardingHistory, historyPendingInput, pendingInput as forwardingPendingInput } from './forwarding.js';
import { ApConfigurator, pendingInput as apPendingInput } from './ap-wifi.js';
import { deriveSeed, importKeyPair, publicKey as seedPublicKey, tryIdentity } from './password.js';
import { ClientsPanel } from './clients.js';
import { TestCenter } from './test-center.js';
import { OperationReceipt } from './operation-receipt.js';
import { DiagnosticPanel } from './diagnostics.js';
import { ConfigurationState } from './configuration-state.js';
import { NknProductPanel, pendingInput as nknPendingInput, archiveInput as nknArchiveInput } from './nkn-product.js';
import { UsageStatsPanel, bindUsageCounts } from './usage-stats.js';
import { UpdatePackage } from './update-package.js';
import { ConsoleDashboard, transientReadError } from './console.js';
import { NasBridgePanel, pendingInput as nasPendingInput, receiptInput as nasReceiptInput, readJournal as readNasJournal, clearJournal as clearNasJournal } from './nas-bridge.js';
const $=id=>document.getElementById(id);
const scopes=['status.read','sms.read','calls.read'];
let key, publicKey, token=null, busy=false, pending=null, lease=null;
let dailyPhone=null;
let nasBridgePanel=null,authenticatedDevicePin=null;
let apConfigurator=null;
let inboxCursor=null, callsCursor=null,smsView=0,smsPreview=0,callsView=0,callsPreview=0;
let historyCursor=null, historySources=[],historyView=0,historyPreview=0,historySourcesView=0;
const pageLoads={sms:{id:0,pending:false},calls:{id:0,pending:false},history:{id:0,pending:false}};
function pageLoad(kind,reset){
 const slot=pageLoads[kind];if(slot.pending&&!reset)throw Error('列表正在加载，请稍候');
 const id=++slot.id;slot.pending=true;
 return {current:()=>slot.id===id,finish:()=>{if(slot.id===id)slot.pending=false;}};
}
function invalidatePage(kind){pageLoads[kind].id++;pageLoads[kind].pending=false;}
let wifiTrial=null;
let wifiCatalogueGeneration=0;
let audioReady=false;
let testWorking=false,testGeneration=0,testTask=null,testResult=null;
let testCenterComponent=null,testCenterActive=true,supportPanels=null;
let supportConfigurationToken=null,supportConfigurationReading=false;
let configurationOpen=false;
function configurationVisible(){return Array.from(document.querySelectorAll('details[data-configuration]')).some(panel=>panel.open);}
const configurationIndicator=new ConfigurationIndicator(command=>{
 const authToken=token;
 return async()=>{
  if(!authToken)return;
  const r=await fetch('/api/v2',{method:'POST',headers:{'Content-Type':'application/json','X-RustSimHub-Request':'2'},body:JSON.stringify({protocol:2,id:crypto.randomUUID(),command:{...command,token:authToken}}),credentials:'omit',cache:'no-store',redirect:'error',keepalive:true,signal:AbortSignal.timeout(4000)});
  if(!r.ok)throw Error('indicator unavailable');
 };
});
const audioLink=new AudioLink($('call-audio'),(text,state)=>{$('audio-state').textContent=text;$('audio-stop').disabled=state==='closed';showAudio();});
const callTest=new CallTest({audio:audioLink,login:()=>token?Promise.resolve():login(),request:command=>auth(command),context:lease=>({token,lease}),getPending:()=>pending,setPending:async value=>{pending=value;await save('pending',value);showPending();},archivePending:archivePending,onLease:value=>{lease=value;showAudio();},notify:(text,running)=>{$('test-state').textContent=text;testResult=text;showTestControls();}});
function showAudio(){$('audio-start').disabled=!token||!lease||!audioReady||audioLink.state!=='closed';$('audio-stop').disabled=audioLink.state==='closed';}
let db;
let viewEpoch=0, actionGeneration=0,restoreCachedConsole=false;const requests=new Set();
function current(epoch){if(epoch!==viewEpoch)throw Error('会话已结束');}
const request=idb=>new Promise((resolve,reject)=>{idb.onsuccess=()=>resolve(idb.result);idb.onerror=()=>reject(Error('浏览器存储不可用'));});
async function stored(name){return request(db.transaction('state','readonly').objectStore('state').get(name));}
async function save(name,value){const tx=db.transaction('state','readwrite');tx.objectStore('state').put(value,name);await new Promise((resolve,reject)=>{tx.oncomplete=resolve;tx.onerror=tx.onabort=()=>reject(Error('浏览器存储不可用'));});}
function atomicStored(name,change){
 return new Promise((resolve,reject)=>{
  const tx=db.transaction('state','readwrite'),table=tx.objectStore('state'),reading=table.get(name);let failure;
  reading.onsuccess=()=>{try{table.put(change(reading.result),name);}catch(error){failure=error;tx.abort();}};
  tx.oncomplete=resolve;tx.onerror=tx.onabort=()=>reject(failure||Error('浏览器存储不可用'));
 });
}
async function archivePending(value){
 const receipts=await stored('ended-hangup-receipts')||[];
 if(!Array.isArray(receipts))throw Error('旧操作记录不可用，已停止测试');
 if(receipts.some(receipt=>receipt.id===value.id))return;
 if(receipts.length>=64)throw Error('旧操作记录已满，已停止测试');
 await save('ended-hangup-receipts',[...receipts,value]);
}
const forwardingPanel=new ForwardingPanel({document,request:command=>auth(command),getToken:()=>token,confirm:message=>confirm(message),crypto,
 loadPending:()=>stored('forwarding-pending'),savePending:(value,expected)=>atomicStored('forwarding-pending',saved=>{
  const current=forwardingPendingInput(saved);if((current?.id??null)!==expected)throw Error('转发保存记录已由另一页面更新');return value;
 }),archivePending:async value=>{
  const epoch=viewEpoch,record=forwardingPendingInput({format:value.format,id:value.id,kind:value.kind,expected_generation:value.expected_generation,...(['test','quick_test'].includes(value.kind)?{target_id:value.target_id}:{})});
  if(value.applied_generation!==null&&(!Number.isSafeInteger(value.applied_generation)||(['test','quick_test'].includes(record.kind)?value.applied_generation!==record.expected_generation:value.applied_generation<=record.expected_generation)))throw Error('转发回执无效');
  await atomicStored('forwarding-config-receipts',saved=>{current(epoch);let receipts=saved||[];
  if(!Array.isArray(receipts)||receipts.length>64)throw Error('转发回执不可用');
  const previous=receipts.find(r=>r.id===record.id);if(previous?.applied_generation!==null&&previous?.applied_generation!==undefined&&value.applied_generation===null)return receipts;
  receipts=receipts.filter(r=>r.id!==record.id);
  if(receipts.length>=64){const known=receipts.findIndex(r=>Number.isSafeInteger(r.applied_generation));if(known<0)throw Error('未确认回执已满，请使用维护入口导出处理');receipts.splice(known,1);}
  return [...receipts,{...record,applied_generation:value.applied_generation,uncertain:value.applied_generation===null}];});current(epoch);
 }});
const forwardingQuick=new ForwardingQuickTest({login:()=>token?Promise.resolve():login(),request:command=>auth(command),loadPending:forwardingPanel.loadPending,savePending:forwardingPanel.savePending,archivePending:forwardingPanel.archivePending,notify:testMessage,crypto});
const forwardingHistory=new ForwardingHistory({document,request:command=>auth(command),getToken:()=>token,confirm:message=>confirm(message),crypto,
 loadPending:()=>stored('forwarding-history-pending'),savePending:(value,expected)=>atomicStored('forwarding-history-pending',saved=>{
  const actual=historyPendingInput(saved);if(JSON.stringify(actual)!==JSON.stringify(expected))throw Error('补发记录已由另一页面更新；请重新读取');return historyPendingInput(value);
 }),loadArchives:async()=>await stored('forwarding-history-receipts')||[],archivePending:async entry=>{
  const epoch=viewEpoch,record=historyPendingInput(entry.record);if(!record||!['submitted','cancelled','expired','not_found'].includes(entry.state)||typeof entry.uncertain!=='boolean')throw Error('补发摘要无效');
  await atomicStored('forwarding-history-receipts',saved=>{current(epoch);let rows=saved||[];
   if(!Array.isArray(rows)||rows.length>64||rows.some(r=>!historyPendingInput(r.record)||typeof r.uncertain!=='boolean'||!['submitted','cancelled','expired','not_found'].includes(r.state)))throw Error('补发摘要不可用');
   rows=rows.filter(r=>r.record.id!==record.id||r.record.confirmation_id!==record.confirmation_id);
   if(rows.length>=64){const index=rows.findIndex(r=>r.uncertain===false);if(index<0)throw Error('未决摘要已满，请保留并通过维护入口导出');rows.splice(index,1);}
   return [...rows,{record,state:entry.state,uncertain:entry.uncertain}];});current(epoch);
 }});
async function api(command,epoch=viewEpoch){
 current(epoch);
 const id=crypto.randomUUID();const controller=new AbortController();const timer=setTimeout(()=>controller.abort(),18000);requests.add(controller);
 try{const r=await fetch('/api/v2',{method:'POST',headers:{'Content-Type':'application/json','X-RustSimHub-Request':'2'},body:JSON.stringify({protocol:2,id,command}),signal:controller.signal,credentials:'omit',cache:'no-store',redirect:'error'});
  if(!r.ok)throw Object.assign(Error('请求被拒绝或服务暂不可用'),{httpStatus:r.status});
  const value=await r.json();current(epoch);if(value.protocol!==2||value.id!==id)throw Error('响应不匹配');
  if(value.result?.error)throw Object.assign(Error('核心拒绝操作；请检查登录、权限和设备状态'),{coreCode:value.result.error});
  return value.result;
 }finally{clearTimeout(timer);requests.delete(controller);}
}
function auth(command){if(!token)throw Error('请先登录');return api({...command,token});}
const eventSync=new EventSync({request:command=>auth(command),reload:{sms:()=>inboxPage(true),calls:()=>callsPage(true)}});
const smsManager=new SmsManager({document,request:command=>auth(command),reloadInbox:()=>inboxPage(true),confirm:message=>confirm(message)});
const notice=text=>{
 $('notice').textContent=text;
 if(dashboard?.page==='login')$('owner-login-message').textContent=text;
};
const updatePackage=new UpdatePackage({document,getToken:()=>token,request:command=>auth(command),reconnect:()=>{
 if(!token||busy||lease)throw Error('暂时无法恢复更新会话');
 return login({destination:null,keepUpdate:true});
}});
const sessionKeeper=new SessionKeeper({env:globalThis,token:()=>token,apply:(old,next,remaining)=>{
 if(token!==old)throw Error('登录会话已变化');
 audioLink.updateAuthentication(old,next);token=next;
 saveTabSession({token,pin:authenticatedDevicePin,clientKey:hex(publicKey),remaining});
},renew:async(old,active)=>{
 const epoch=viewEpoch;active();const c=await api({op:'session_challenge',token:old},epoch);active();
 const signature=await proof(c,'session_renew',undefined,epoch,old);active();
 const result=await api({op:'renew_session',token:old,challenge_id:c.id,signature},epoch);current(epoch);active();return result;
}});
dailyPhone=new DailyPhone({document,env:globalThis,ensureSession:()=>sessionKeeper.ensure(),audio:audioLink,audioReady:()=>audioReady,context:value=>({token,lease:value}),request:command=>auth(command),getPending:()=>pending,setPending:async value=>{const epoch=viewEpoch;pending=value;await save('pending',value);current(epoch);showPending();},archivePending,archiveKnown:async value=>{const epoch=viewEpoch,receipts=await stored('phone-operation-receipts')||[];current(epoch);if(!Array.isArray(receipts))throw Error('电话回执不可用');await save('phone-operation-receipts',[...receipts.filter(x=>x.id!==value.id),value].slice(-64));current(epoch);},setLease:value=>{lease=value;showAudio();},blocked:()=>busy||apConfigurator?.working||apConfigurator?.managing||callTest.running||!!lease&&!dailyPhone?.managing});
let refreshUsageCounts,placeUsagePanel,ownerSetup=null;
function showOwnerSetup(setup){
 ownerSetup=setup;
 $('first-setup').hidden=!setup;
 $('owner-login-form').hidden=setup;
 $('owner-login-alt').hidden=setup;
 $('login-title').textContent=setup?'首次设置':'登录管理后台';
 $('login-description').hidden=setup;
 $('password-login').disabled=busy||!!lease;
}
const dashboard=new ConsoleDashboard({document,request:command=>auth(command),detailText:value=>smsDetailText(value),confirm:message=>confirm(message),copy:value=>navigator.clipboard.writeText(value),storage:globalThis.localStorage,matchDark:()=>globalThis.matchMedia?.('(prefers-color-scheme: dark)').matches===true,onEnter:page=>{placeUsagePanel?.();if(page==='login')$('owner-login-message').textContent='';if(page==='ble')void readBluetoothMode();if(page==='sim')void readDataRoaming();if(page==='login')void refreshUsageCounts?.();if(page==='settings'&&dashboard.tab===2&&token)void updatePackage.query();if(page==='settings'&&dashboard.tab===4&&token)void readUsbShare();},onLeave:()=>{for(const panel of document.querySelectorAll('details[data-configuration]'))panel.open=false;}});
const networkPanel=new NetworkPanel({document,request:command=>auth(command),getToken:()=>token,transientReadError,onSample:sample=>dashboard.network(sample),runTest:async command=>{
 const epoch=viewEpoch,authToken=token;if(!authToken)throw Error('请先登录');
 const controller=new AbortController();const timer=setTimeout(()=>controller.abort(),35000);requests.add(controller);
 try{const r=await fetch('/api/network/v1/test',{method:'POST',headers:{'Content-Type':'application/json','X-RustSimHub-Request':'2'},body:JSON.stringify({...command,token:authToken}),signal:controller.signal,credentials:'omit',cache:'no-store',redirect:'error'});current(epoch);if(!r.ok)throw Error(r.status===429?'测试正在运行或需间隔15秒':'请检查网络权限和设备状态');const result=await r.json();current(epoch);return result;}
 finally{clearTimeout(timer);requests.delete(controller);}
}});
function showPending(){
 showTestControls();
 $('pending').textContent=pending?JSON.stringify({type:pending.type,action:pending.action,operation_id:pending.id,state:pending.state,submit_started:pending.submit_started,prior_operation:pending.prior_operation},null,2):'没有待处理操作';
 $('pending-hint').textContent=!pending?'先在上方准备一笔操作，再在这里核对和提交。':pending.state==='submitted'?'这笔操作已提交，因此不能再次确认。要准备下一笔，请先点击“关闭已完成操作”。':pending.state==='cancelled'?'这笔操作已取消；请关闭它后再准备下一笔。':pending.submit_started?'这笔请求可能已经发出，只能查询结果；请勿重新提交。':!token?'请先在页面上方登录，再查询和核对当前操作。':'操作已准备。核对后点击“确认提交一次”；接通后在上方点击“连接声音”。';
 $('submit').disabled=!token||!pending||pending.submit_started||pending.state!=='prepared';$('query').disabled=!token||!pending;$('clear').disabled=!pending||!['submitted','cancelled'].includes(pending.state);
 $('archive-ended-call').disabled=!token||pending?.type!=='call'||!['dial','hangup'].includes(pending?.action)||!pending?.submit_started||!['unknown','submitting'].includes(pending?.state);
 $('send-sms').disabled=!token||busy||!!pending||dailyPhone?.managing||dailyPhone?.working;
 $('sms-query').disabled=!token||busy||pending?.type!=='sms';
 $('sms-close').disabled=busy||pending?.type!=='sms'||!( ['submitted','cancelled'].includes(pending.state)||pending.state==='prepared'&&!pending.submit_started);
 $('sms-close').textContent=pending?.state==='prepared'?'放弃未发送操作':'完成并清空草稿';
 $('daily-login').disabled=busy||!!lease;$('browser-login').disabled=busy||!!lease;$('password-login').disabled=busy||!!lease||ownerSetup===null;
 const names={prepared:'尚未发送。可以放弃此操作；手动确认入口仍在调试区。',submitted:'已提交发送；对端是否收到请另行确认。',cancelled:'本次发送已取消。',submitting:'发送结果待确认，请查询，暂勿再次发送。',unknown:'发送结果未确认，请查询，暂勿再次发送。'};
 $('sms-send-state').textContent=!pending?'填写号码和正文，确认后发送。':pending.type!=='sms'?'有待处理的通话操作，请先在电话或调试区核对。':pending.submit_started&&!['submitted','cancelled'].includes(pending.state)?'发送结果待确认，请查询，暂勿再次发送。':names[pending.state]||'请查询本次发送结果。';
}
async function initialize(){
 const usagePanel=$('side-usage'), sidebar=usagePanel.parentElement;
 const compact=matchMedia('(max-width: 1280px)'), mobile=matchMedia('(max-width: 820px)');
 placeUsagePanel=()=>{
  const destination=dashboard.page==='login'?$('login-usage-slot'):mobile.matches?$('mobile-usage-slot'):compact.matches?$('desktop-usage-slot'):sidebar;
  if(usagePanel.parentElement!==destination)destination.append(usagePanel);
 };
 compact.addEventListener('change',placeUsagePanel);
 mobile.addEventListener('change',placeUsagePanel);
 placeUsagePanel();
 refreshUsageCounts=bindUsageCounts(usagePanel, signal => {
  return fetch('/api/usage-count/v1', {
    method: 'POST',
    headers: {'Content-Type': 'application/json', 'X-RustSimHub-Request': '2'},
    body: '{}',
    credentials: 'omit',
    cache: 'no-store',
    redirect: 'error',
    signal
   });
 });
 db=await new Promise((resolve,reject)=>{const opening=indexedDB.open('rustsimhub-client-v1',1);opening.onupgradeneeded=()=>opening.result.createObjectStore('state');opening.onsuccess=()=>resolve(opening.result);opening.onerror=()=>reject(Error('浏览器存储不可用'));});
 key=await stored('key');if(!key){key=await crypto.subtle.generateKey({name:'Ed25519'},false,['sign','verify']);await save('key',key);}
 publicKey=new Uint8Array(await crypto.subtle.exportKey('raw',key.publicKey));
 $('client-key').textContent='浏览器公钥：'+hex(publicKey);$('pin').value=await stored('pin')||'';pending=await stored('pending')||null;showPending();
 apConfigurator=new ApConfigurator({document,env:globalThis,crypto,request:command=>auth(command),login:()=>login(),getToken:()=>token,
  blocked:()=>busy||testWorking||callTest.running||!!lease||!!pending||dailyPhone?.working||dailyPhone?.managing,
  loadPending:()=>stored('ap-wifi-pending'),savePending:(value,expected)=>atomicStored('ap-wifi-pending',saved=>{
   const old=apPendingInput(saved);if((old?.id??null)!==(expected?.id??null)||(old?.revision??null)!==(expected?.revision??null))throw Error('配网记录已由另一页面更新，请重新查询');return value;
  }),archivePending:value=>atomicStored('ap-wifi-receipts',saved=>{
   const record=apPendingInput(value.record);if(!['saved','closed'].includes(value.state))throw Error('配网结果未确认');const records=saved||[];
   if(!Array.isArray(records)||records.length>32)throw Error('配网回执不可用');const filtered=records.filter(v=>v.record?.id!==record.id);if(filtered.length>=32)filtered.shift();return [...filtered,{record,state:value.state}];
  })});
 await apConfigurator.initialize();
 $('ap-wifi-panel').addEventListener('toggle',()=>{if($('ap-wifi-panel').open)void apConfigurator.open().catch(error=>notice(error.message));else apConfigurator.suspend();});
 if(globalThis.location?.hostname==='192.168.100.1')document.body.classList.add('ap-setup-view');
 if(globalThis.location?.hostname==='192.168.100.1'||globalThis.location?.hash==='#ap-wifi-panel'){$('ap-wifi-panel').open=true;await apConfigurator.open();$('ap-wifi-panel').scrollIntoView({block:'start'});}
 $('test-restore-draft').hidden=!await stored('test-center-saved-draft');
 const identity=await api({op:'identity'});showOwnerSetup(identity.owner_setup_available===true);
 try{const response=await fetch('/api/media/capabilities',{credentials:'omit',cache:'no-store',redirect:'error'});const capability=await response.json();audioReady=response.ok&&capability.protocol===1&&capability.enabled===true;}catch{audioReady=false;}
 $('audio-section').hidden=!audioReady;showAudio();
 showTestControls();$('test-state').textContent=audioReady?'选一个测试即可。来电测试开始后，再用另一部手机拨入。':'可以检查状态和测试短信；此设备暂未开启浏览器音频。';
 await resumeBrowserSession(identity);
 if(!token&&globalThis.location?.hostname!=='192.168.100.1'&&globalThis.location?.hash!=='#ap-wifi-panel')dashboard.go('login');
}
async function proof(challenge,purpose,pairScopes,epoch=viewEpoch,sessionToken=null,devicePin=$('pin').value.trim()){
 let expectedKind=purpose==='bootstrap'?'owner':'client';
 if(['login','session_renew'].includes(purpose)){
  if(!Array.isArray(challenge.transcript)||challenge.transcript.length>4096)throw Error('挑战格式无效');
  // This selects the expected signed shape; prove still verifies device pin,
  // exact transcript, client key and role before producing any signature.
  const claimed=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(new Uint8Array(challenge.transcript))).kind;
  if(!['client','owner'].includes(claimed))throw Error('浏览器登录身份不支持');expectedKind=claimed;
 }
 const pin=unhex(devicePin);const signature=await prove(challenge,pin,publicKey,key.privateKey,purpose,pairScopes,expectedKind,sessionToken);current(epoch);
 if(purpose==='pair')await save('pin',hex(pin));current(epoch);return signature;
}
// Username + password Owner login: the key is derived here (never sent), imported as a
// non-extractable WebCrypto key and kept as this browser's key only after it signs in;
// then a previously paired key is archived. A failed attempt changes nothing.
async function passwordIdentity(epoch){
 const identity=await api({op:'identity'},epoch);
 current(epoch);
 if(!Array.isArray(identity.public_key)||identity.public_key.length!==32||identity.public_key.some(b=>!Number.isInteger(b)||b<0||b>255))throw Error('设备身份无效');
 const devicePin=hex(identity.public_key);
 const previousPin=$('pin').value.trim().toLowerCase();
 const password=$('owner-password').value;
 $('owner-password').value='';
 if(/^[a-f0-9]{64}$/.test(previousPin)&&previousPin!==devicePin){
  if(!confirm('这个地址上的设备身份已变化。确认它是你刚刷机或更换的棒子后，才继续登录。'))throw Error('已取消登录，浏览器保留原设备身份。');
  current(epoch);
 }
 notice('正在核对设备身份…');
 const seed=deriveSeed(unhex(devicePin),$('owner-username').value,password);
 try{
  const pair=await importKeyPair(seed);
  current(epoch);
  return {pair,derived:seedPublicKey(seed),devicePin};
 }finally{seed.fill(0);}
}
async function usePasswordIdentity({pair,derived,devicePin}){
 const authenticate=()=>login({devicePin});
 const previous={key,publicKey},show=()=>{$('client-key').textContent='浏览器公钥：'+hex(publicKey);};
 if(hex(derived)===hex(publicKey)){await authenticate();return;}
 await tryIdentity({login:authenticate,loggedIn:()=>!!token,
  use:()=>{key=pair;publicKey=derived;show();},
  commit:async()=>{if(!await stored('key-before-password'))await save('key-before-password',previous.key);await save('key',pair);},
  rollback:()=>{key=previous.key;publicKey=previous.publicKey;show();}});
}
async function passwordLogin(){
 const identity=await passwordIdentity(viewEpoch);
 try{await usePasswordIdentity(identity);}
 catch(error){
  if(error?.coreCode==='denied'||[401,403].includes(error?.httpStatus))throw Error('登录未通过，请核对这台棒子的用户名和密码，或使用已授权的浏览器钥匙。');
  throw error;
 }
}
async function browserLogin(){
 if(!/^[a-fA-F0-9]{64}$/.test($('pin').value.trim()))throw Error('请使用管理员账号登录，或先由所有者授权这个浏览器。');
 await login();
}
async function pair(){
 const epoch=viewEpoch;const desired=$('write-scope').checked?[...scopes,'sms.send','calls.control','media.use']:scopes;
 const c=await api({op:'pair_challenge',public_key:Array.from(publicKey),kind:'client',scopes:desired},epoch);
 const signature=await proof(c,'pair',desired,epoch);current(epoch);
 const result=await api({op:'pair_proof',challenge_id:c.id,signature},epoch);
 notice('配对申请已提交。请由设备所有者核对浏览器公钥、权限和申请 ID 后批准：'+result.pairing_id);
}
const classicViews = new Map([
 ['comms', ['comms', 0]], ['comms/2', ['comms', 2]], ['network', ['network', 0]],
 ['sim', ['sim', 0]], ['ble', ['ble', 0]], ['security', ['security', 0]],
 ['forwarding', ['forwarding', 0]], ['logs', ['logs', 0]], ['processes', ['processes', 0]],
 ['settings', ['settings', 0]], ['settings/2', ['settings', 2]], ['settings/3', ['settings', 3]], ['settings/4', ['settings', 4]],
]);
const classicView = classicViews.get(new URLSearchParams(location.search).get('view'));
async function resumeBrowserSession(identity,destination=classicView?.[0] || 'dashboard'){
 if(token||busy)return;
 const deviceKey=identity?.public_key;
 if(!Array.isArray(deviceKey)||deviceKey.length!==32||!deviceKey.every(b=>Number.isInteger(b)&&b>=0&&b<=255))return;
 const pin=hex(deviceKey),storedPin=$('pin').value.trim().toLowerCase();
 if(pin!==storedPin){forgetTabSession();return;}
 const entry=readTabSession(pin,hex(publicKey));
 if(!entry)return;
 const epoch=viewEpoch,generation=actionGeneration;
 const currentAttempt=()=>epoch===viewEpoch&&generation===actionGeneration&&!token&&!busy;
 try{
  let health;
  for(const delay of [0,180,500]){
   if(delay)await new Promise(resolve=>setTimeout(resolve,delay));
   if(!currentAttempt())return;
   try{health=await api({op:'health',token:entry.token},epoch);break;}
   catch(error){if(!transientReadError(error)||delay===500)throw error;}
  }
  if(!currentAttempt())return;
  const remaining=entry.expiresAt-Date.now();
  if(health?.ok!==true||remaining<=0||Date.now()<entry.savedAt){forgetTabSession();return;}
  sessionKeeper.resume(entry.token,remaining);
  await enterConsole(entry.token,pin,destination,'已恢复当前标签页的登录会话',health);
 }catch(error){
  if(currentAttempt()&&(error?.coreCode==='denied'||error?.httpStatus===401||error?.httpStatus===403))forgetTabSession();
 }
}
async function enterConsole(sessionToken,pin,destination,message,health,keepUpdate=false){
 const epoch=viewEpoch;
 token=sessionToken;authenticatedDevicePin=pin;
 if(!keepUpdate)updatePackage.reset();
 configurationOpen=configurationVisible();void configurationIndicator.set(configurationOpen&&!document.hidden);
 networkPanel.start();dailyPhone.start();notice(message);
 try{await refresh(health);}finally{
  if(epoch===viewEpoch&&token===sessionToken){
   if(destination!==null)dashboard.go(destination, destination===classicView?.[0] ? classicView[1] : 0);
   void dashboard.signedIn();
   if(dashboard.page==='sim')void readDataRoaming();
   if(destination===null&&dashboard.page==='ble')void readBluetoothMode();
  }
 }
}
async function login({destination=classicView?.[0] || 'dashboard',keepUpdate=false,devicePin=$('pin').value.trim()}={}){
 forgetTabSession();
 if(!keepUpdate){token=null;updatePackage.reset();}
 lease=null;resetBluetoothMode();resetDataRoaming();resetUsbShare();
 nknProductPanel.reset();nasBridgePanel?.reset();authenticatedDevicePin=null;
 forwardingPanel.reset();forwardingHistory.reset();
 clearWifiNetworks();
 sessionKeeper.reset();void audioLink.stop();const epoch=viewEpoch;showAudio();const c=await api({op:'challenge',public_key:Array.from(publicKey)},epoch);const signature=await proof(c,'login',undefined,epoch,null,devicePin);current(epoch);
 const verifiedDevicePin=hex(JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(new Uint8Array(c.transcript))).device_public_key);
 const r=await api({op:'authenticate',challenge_id:c.id,signature},epoch);current(epoch);if(!/^[a-f0-9]{64}$/.test(r.token))throw Error('登录响应无效');
 await save('pin',verifiedDevicePin);current(epoch);$('pin').value=verifiedDevicePin;
 sessionKeeper.start(r.token,r.expires_in_seconds);
 saveTabSession({token:r.token,pin:verifiedDevicePin,clientKey:hex(publicKey),remaining:sessionKeeper.remaining()});
 await enterConsole(r.token,verifiedDevicePin,destination,'已登录，通话期间可自动续期',undefined,keepUpdate);
}
function row(text,parent,onClick){const item=document.createElement('div');item.className='row';const label=document.createElement('span');label.textContent=text;item.append(label);if(onClick){const button=document.createElement('button');button.textContent='查看';button.onclick=()=>act(onClick);item.append(button);}parent.append(item);}
async function inboxPage(reset=false){
 const load=pageLoad('sms',reset);
 if(reset){smsView++;smsPreview++;inboxCursor=null;smsManager.select(null);$('sms-detail').textContent='';$('inbox').replaceChildren();$('more-inbox').disabled=true;}
 const view=smsView;
 try{const page=await auth({op:'inbox',after:inboxCursor,limit:16});if(!load.current()||view!==smsView)throw Error('短信列表已变化，请重新刷新');
  for(const s of page.messages)row(smsListText(s),$('inbox'),async()=>{const preview=++smsPreview;smsManager.select(null);$('sms-detail').textContent='';const detail=await auth({op:'sms_detail',sms_id:s.id});if(view!==smsView||preview!==smsPreview)return;$('sms-detail').textContent=smsDetailText(detail);smsManager.select(s.id,detail);await auth({op:'notification_read',entity:'sms',record_id:s.id});});
  inboxCursor=page.cursor;$('more-inbox').disabled=page.messages.length<16;
 }finally{load.finish();}
}
async function callsPage(reset=false){
 const load=pageLoad('calls',reset);
 if(reset){callsView++;callsPreview++;callsCursor=null;$('call-detail').textContent='';$('calls').replaceChildren();$('call-id').replaceChildren();$('more-calls').disabled=true;}
 const view=callsView;
 try{const page=await auth({op:'calls',after:callsCursor,limit:16});if(!load.current()||view!==callsView)throw Error('通话列表已变化，请重新刷新');
  for(const s of page.calls){row(`${s.id} · ${s.state} · ${s.availability}`,$('calls'),async()=>{
   const preview=++callsPreview;$('call-detail').textContent='';
   const detail=await auth({op:'call_detail',call_id:s.id});if(view!==callsView||preview!==callsPreview)return;
   $('call-detail').textContent=JSON.stringify(detail,null,2);await auth({op:'notification_read',entity:'calls',record_id:s.id});
  });if(s.availability==='observed'&&['outgoing_pending','dialing','ringing_out','ringing_in','active','held','waiting'].includes(s.state)){const option=document.createElement('option');option.value=s.id;option.textContent=`${s.state} · ${s.id}`;$('call-id').append(option);}}
  callsCursor=page.cursor;$('more-calls').disabled=page.calls.length<16;
 }finally{load.finish();}
}
const WIFI_RECEIPT='rsh-station-wifi';
const WIFI_STATUS_WINDOW=65000;
const wifiTerminal=new Set(['saved','rolled_back','unknown']);
let wifiReceipt=null,wifiStatusTimer=null,wifiQuerying=false;
function clearWifiNetworks(){
 wifiCatalogueGeneration++;
 $('wifi-networks').replaceChildren();
 $('wifi-networks-state').textContent='';
 $('wifi-networks-refresh').disabled=false;
}
function showWifiForm(show){
 $('wifi-connect-form').hidden=!show;
 $('wifi-manual').setAttribute('aria-expanded',String(show));
}
function stopWifiPanel(){
 clearWifiNetworks();
 clearTimeout(wifiStatusTimer);
 $('wifi-ssid').value='';
 $('wifi-passphrase').value='';
 showWifiForm(false);
}
function clearWifi(){
 stopWifiPanel();
 $('wifi-section').open=false;
 wifiReceipt=null;
 wifiTrial=null;
 $('wifi-status').hidden=true;
 $('wifi-begin').disabled=false;
 $('wifi-state').textContent='';
 $('wifi-login').hidden=true;
}
function wifiDenied(error){return ['denied','forbidden'].includes(error?.coreCode)||[401,403].includes(error?.httpStatus);}
function checkedWifiCatalogue(result,scanned){
 if(result?.schema!==1||result.source!==(scanned?'station_scan':'networkmanager_cache')||result.scan_requested!==scanned||result.hardware_mutations!==false||typeof result.wifi_enabled!=='boolean'||typeof result.scan_cache_known!=='boolean'||typeof result.truncated!=='boolean'||!Number.isInteger(result.omitted)||result.omitted<0||result.omitted>128||!Array.isArray(result.networks)||result.networks.length>32)throw Error('网络列表格式无效');
 for(const n of result.networks){
  if(typeof n.ssid!=='string'||!n.ssid||new TextEncoder().encode(n.ssid).length>32||/[\u0000-\u001f\u007f-\u009f]/u.test(n.ssid)||!Number.isInteger(n.strength)||n.strength<0||n.strength>100||!Number.isInteger(n.frequency_mhz)||n.frequency_mhz<2000||n.frequency_mhz>8000||!['wpa2_personal','open','unsupported'].includes(n.security)||typeof n.connected!=='boolean'||n.selectable!==(n.security==='wpa2_personal'))throw Error('网络条目格式无效');
 }
 return result;
}
function renderWifiNetwork(n,generation){
 const item=document.createElement('li'),button=document.createElement('button');
 const name=document.createElement('strong'),description=document.createElement('small'),signal=document.createElement('span');
 button.type='button';
 button.className='station-wifi-network';
 name.textContent=n.ssid;
 description.textContent=[n.connected?'当前连接':null,n.frequency_mhz<3000?'2.4 GHz':n.frequency_mhz<5925?'5 GHz':'6 GHz',
  {wpa2_personal:'WPA2',open:'开放网络 · 暂不支持',unsupported:'加密方式暂不支持'}[n.security]].filter(Boolean).join(' · ');
 signal.className='station-wifi-signal';
 signal.textContent=n.strength+'%';
 const meter=document.createElement('progress');
 meter.max=100;
 meter.value=n.strength;
 meter.setAttribute('aria-label','Wi-Fi 信号强度');
 signal.append(meter);
 button.disabled=n.connected||!n.selectable;
 button.append(name,signal,description);
 button.onclick=()=>{
  if(button.disabled||generation!==wifiCatalogueGeneration||!token||wifiConnecting())return;
  $('wifi-ssid').value=n.ssid;
  $('wifi-passphrase').value='';
  showWifiForm(true);
  $('wifi-passphrase').focus();
 };
 item.append(button);
 $('wifi-networks').append(item);
}
async function loadWifiNetworks(){
 if(!token||!$('wifi-section').open||$('wifi-networks-refresh').disabled||wifiConnecting())return;
 const generation=++wifiCatalogueGeneration;
 $('wifi-networks').replaceChildren();
 $('wifi-networks-refresh').disabled=true;
 $('wifi-login').hidden=true;
 $('wifi-networks-state').textContent='正在扫描附近的 Wi-Fi…';
 try{
  let result,scanned=false;
  try{
   const scan=await auth({op:'wifi_scan'});
   scanned=scan?.scan_requested===true;
   result=checkedWifiCatalogue(scan,scanned);
  }catch(error){
   if(generation!==wifiCatalogueGeneration)return;
   scanned=false;
   result=checkedWifiCatalogue(await auth({op:'wifi_networks'}),false);
  }
  if(generation!==wifiCatalogueGeneration)return;
  for(const n of result.networks)renderWifiNetwork(n,generation);
  $('wifi-networks-state').textContent=!result.wifi_enabled?'设备的 Wi-Fi 已关闭。':scanned
   ?(result.networks.length?'':'本次未发现网络，可尝试手动添加。')
   :(result.networks.length?'实时扫描暂未完成，显示上次发现的网络。':'实时扫描暂未完成，可稍后重试或手动添加。');
  if(result.truncated)$('wifi-networks-state').textContent+=' 仅显示前 32 个网络。';
 }catch(error){
  if(generation!==wifiCatalogueGeneration)return;
  $('wifi-networks-state').textContent=wifiDenied(error)?'请重新登录后扫描。':'暂时无法读取附近网络，可稍后重试或手动添加。';
  $('wifi-login').hidden=!wifiDenied(error);
 }finally{if(generation===wifiCatalogueGeneration)$('wifi-networks-refresh').disabled=false;}
}
function rememberWifi(receipt){
 wifiReceipt=receipt;
 try{
  if(receipt)sessionStorage.setItem(WIFI_RECEIPT,JSON.stringify(receipt));
  else sessionStorage.removeItem(WIFI_RECEIPT);
 }catch{}
}
function restoreWifi(){
 if(wifiReceipt?.pin===authenticatedDevicePin)return;
 wifiReceipt=null;
 try{
  const entry=JSON.parse(sessionStorage.getItem(WIFI_RECEIPT));
  if(entry?.pin===authenticatedDevicePin&&typeof entry.key==='string'&&/^[a-f0-9-]{36}$/.test(entry.key)&&
     Number.isSafeInteger(entry.started)&&entry.started<=Date.now()&&Date.now()-entry.started<300000)wifiReceipt=entry;
 }catch{}
}
function wifiConnecting(){return !!wifiReceipt&&!wifiTerminal.has(wifiTrial?.state)&&Date.now()-wifiReceipt.started<WIFI_STATUS_WINDOW;}
function drawWifiStatus(state){
 const messages={starting:'正在开始连接…',connecting:'正在连接…',ready:'连接成功，正在保存…',saving:'正在保存…',saved:'已连接并保存。',rolled_back:'连接失败，已恢复原 Wi-Fi。',unknown:'连接结果未确认，请先检查设备；可查询结果。'};
 $('wifi-state').textContent=messages[state]||'网页暂时未收到确认。可查询进度，设备会继续完成连接或回退。';
 $('wifi-begin').disabled=wifiConnecting();
 $('wifi-status').hidden=!wifiReceipt;
}
function showWifi(result){
 if(!result||!['starting','connecting','ready','saving','saved','rolled_back','unknown'].includes(result.state))throw Error('连接状态无效');
 wifiTrial=result;
 if(['saved','rolled_back'].includes(result.state))rememberWifi(null);
 drawWifiStatus(result.state);
}
function scheduleWifiQuery(){
 clearTimeout(wifiStatusTimer);
 if(token&&$('wifi-section').open&&wifiConnecting())wifiStatusTimer=setTimeout(()=>void checkWifiConnection(),1500);
}
async function checkWifiConnection(){
 if(!wifiReceipt||!token||wifiQuerying)return;
 const receipt=wifiReceipt;
 wifiQuerying=true;
 try{
  const result=await auth({op:'wifi_connect_status',idempotency_key:receipt.key});
  if(wifiReceipt===receipt){
   $('wifi-login').hidden=true;
   showWifi(result);
  }
 }catch(error){
  if(wifiReceipt===receipt){
   $('wifi-login').hidden=!wifiDenied(error);
   drawWifiStatus(wifiConnecting()?null:'unknown');
  }
 }finally{
  wifiQuerying=false;
  scheduleWifiQuery();
 }
}
async function beginWifi(){
 if(!token||wifiConnecting()||$('wifi-networks-refresh').disabled)return;
 const ssid=$('wifi-ssid').value,passphrase=$('wifi-passphrase').value;
 if(!ssid||new TextEncoder().encode(ssid).length>32||/[\u0000-\u001f\u007f-\u009f]/u.test(ssid))throw Error('Wi-Fi 名称须为 1–32 字节。');
 if(!/^[\x20-\x7e]{8,63}$/.test(passphrase)&&!/^[a-fA-F0-9]{64}$/.test(passphrase))throw Error('请输入 8–63 位 WPA2 密码或 64 位十六进制密钥。');
 const receipt={key:crypto.randomUUID(),pin:authenticatedDevicePin,started:Date.now()};
 wifiTrial=null;
 rememberWifi(receipt);
 drawWifiStatus('starting');
 $('wifi-passphrase').value='';
 try{
  const result=await auth({op:'wifi_begin',ssid,passphrase,idempotency_key:receipt.key,save_when_ready:true});
  if(wifiReceipt===receipt)showWifi(result);
 }catch(error){
  if(wifiReceipt!==receipt)return;
  if(error?.coreCode||[401,403].includes(error?.httpStatus)){
   rememberWifi(null);
   $('wifi-begin').disabled=false;
   $('wifi-status').hidden=true;
   $('wifi-login').hidden=!wifiDenied(error);
   $('wifi-state').textContent=wifiDenied(error)?'请重新登录后连接。':'设备暂时无法开始连接，请稍后再试。';
  }else drawWifiStatus(null);
 }finally{scheduleWifiQuery();}
}
function openWifiPanel(){
 restoreWifi();
 if(wifiReceipt){drawWifiStatus(wifiTrial?.state);void checkWifiConnection();}
 void loadWifiNetworks();
}
function clearHistory(){historyView++;historyPreview++;invalidatePage('history');historyCursor=null;$('history-list').replaceChildren();$('history-detail').textContent='';$('more-history').disabled=true;}
function historyTypes(){clearHistory();$('history-entity').replaceChildren();const source=historySources.find(s=>s.source===$('history-source').value);for(const entity of source?.entities||[]){const option=document.createElement('option');option.value=entity;option.textContent={sms:'短信',calls:'通话',contacts:'联系人'}[entity]||'未知类型';$('history-entity').append(option);}}
async function historyPage(reset=false){
 if(reset)clearHistory();const source=$('history-source').value,entity=$('history-entity').value;if(!source||!entity)return;
 const view=historyView,load=pageLoad('history',reset),selected=()=>view===historyView&&source===$('history-source').value&&entity===$('history-entity').value;
 try{const page=await auth({op:'history_page',source,entity,after:historyCursor,limit:16});if(!load.current()||!selected())throw Error('历史记录选择已变化，请重新刷新');
  for(const record of page.records)row(`${record.id} · ${record.deleted?'已删除的历史':'归档记录'}${record.user_state?.favorite?' · 收藏':''}${record.user_state?.marked_unread?' · 标记未读':''}`,$('history-list'),async()=>{
   const preview=++historyPreview;$('history-detail').textContent='';
   try{const detail=await auth({op:'history_detail',source,entity,record_id:record.id});if(selected()&&preview===historyPreview)$('history-detail').textContent=JSON.stringify(detail,null,2);}
   catch(error){if(selected()&&preview===historyPreview)clearHistory();throw error;}
  });historyCursor=page.cursor;$('more-history').disabled=page.records.length<16;
 }catch(error){if(load.current()&&selected())clearHistory();throw error;}finally{load.finish();}
}
async function loadHistory(){
 const generation=++historySourcesView;clearHistory();historySources=[];$('history-source').replaceChildren();$('history-entity').replaceChildren();
 const result=await auth({op:'history_sources'});if(generation!==historySourcesView)throw Error('历史来源已变化，请重新刷新');
 historySources=result.sources;for(const [index,source] of historySources.entries()){const option=document.createElement('option');option.value=source.source;option.textContent=`历史库 ${index+1} · ${source.source.slice(0,8)}`;$('history-source').append(option);}historyTypes();await historyPage(true);
}
async function refresh(currentHealth){
 smsManager.reset();await smsManager.permissions();
 eventSync.reset();$('events').textContent='已重置补同步位置；可点击“补同步事件”追赶历史变化';
 const epoch=viewEpoch;const health=currentHealth??await auth({op:'health'});current(epoch);
 $('wifi-section').hidden=health.wifi_provisioning_api!==true;
 if(health.wifi_provisioning_api!==true)clearWifi();
 const line=await auth({op:'line_status'});current(epoch);
 async function optional(op){try{return await auth({op});}catch(error){current(epoch);return {available:false,reason:'暂不可用或未授予此项权限'};}}
 const call=await optional('call_status');const network=await optional('network_status');current(epoch);
 $('status').textContent=JSON.stringify({line,call,network},null,2);await inboxPage(true);await callsPage(true);
 $('history-section').hidden=health.history_read_api!==true;if(health.history_read_api===true)await loadHistory();else clearHistory();
 showAudio();
}
async function sync(){
 const epoch=viewEpoch;
 try{const result=await eventSync.run();current(epoch);$('events').textContent=`本次补同步 ${result.sms.count} 条短信事件、${result.calls.count} 条通话事件。${result.sms.more||result.calls.more?'可能仍有更多，请再次点击继续补同步。':'已追赶到本次查询末尾。'}`;}
 catch(error){if(epoch===viewEpoch)$('events').textContent='补同步未完成；失败部分保留原位置，可再次点击重试。若提示游标或事件库变化，请先刷新状态。';throw error;}
}
async function prepare(type,action){
 const epoch=viewEpoch;if(pending)throw Error('请先查询并关闭当前操作；不自动覆盖结果不明的提交');
 const line=await auth({op:'line_status'});if(line.status!=='ready')throw Error('SIM 尚未就绪');
 const idempotency_key=crypto.randomUUID();let operation;
 if(type==='sms'){
  const recipient=$('recipient').value.trim(),text=$('text').value;if(!recipient||!text)throw Error('请输入号码和内容');
  operation=await auth({op:'prepare_sms',line_epoch:line.line,idempotency_key,recipient,text});
 }else{
  const call_id=action==='dial'?null:$('call-id').value;const payload=action==='dial'?$('number').value.trim():action==='dtmf'?$('dtmf').value:'';
  if(action!=='dial'&&!call_id)throw Error('请选择呼叫');
  const result=await auth({op:'prepare_call',line_epoch:line.line,idempotency_key,action,call_id,payload});operation=result.operation;
 }
 pending={type,action,id:operation.id,state:operation.state,submit_started:false};await save('pending',pending);current(epoch);showPending();notice('操作已准备；核对后确认提交一次');
}
async function submit(check=()=>{}){
 check();
 if(!pending||pending.state!=='prepared'||pending.submit_started)throw Error('当前操作只能查询');
 const epoch=viewEpoch,old=pending,authToken=token;
 // Commit the client marker BEFORE the request. EOF, reload or timeout never auto-resubmits.
 pending.submit_started=true;await save('pending',pending);current(epoch);if(pending!==old||token!==authToken)throw Error('操作已变化，未继续提交');showPending();check();
 if(pending.type==='call'&&pending.action==='hangup')void audioLink.stop();
 let r;if(pending.type==='sms')r=await auth({op:'submit_sms',operation_id:pending.id});
 else r=await auth({op:'submit_call',operation_id:pending.id,lease,urgent:pending.action==='hangup'});
 current(epoch);if(pending!==old||token!==authToken)throw Error('操作已变化，请重新查询');if(r.lease)lease=r.lease;showAudio();await query();
}
async function query(){const epoch=viewEpoch,old=pending;if(!old)return;const r=await auth({op:old.type==='sms'?'sms_operation':'call_operation',operation_id:old.id});current(epoch);if(pending!==old)throw Error('当前操作已变化');const operation=old.type==='call'?r.operation:r;if(operation?.id!==old.id||!['prepared','submitting','submitted','cancelled','unknown'].includes(operation.state))throw Error('操作响应不匹配，请稍后查询');if(r.lease)lease=r.lease;old.state=operation.state;await save('pending',old);current(epoch);showPending();showAudio();notice('操作状态：'+operation.state+'；没有重复提交');}
async function dailySendSms(check=()=>{}){
 check();
 const epoch=viewEpoch;if(!token)throw Error('请先登录');if(pending)throw Error('请先查询并完成当前操作');
 const recipient=$('recipient').value.trim(),text=$('text').value;
 if(recipient.length<3||recipient.length>32||!/^\+?[0-9]+$/.test(recipient))throw Error('请输入有效的接收号码');
 if(!text||new TextEncoder().encode(text).length>4096||text.includes('\0'))throw Error('短信内容须为1至4096字节且不含空字符');
 if(!confirm(`确认发送给 ${recipient}？\n\n${text}`))return false;
 check();
 const line=await auth({op:'line_status'});current(epoch);check();if(line.status!=='ready')throw Error('SIM 尚未就绪');
 if(pending||$('recipient').value.trim()!==recipient||$('text').value!==text)throw Error('草稿或当前操作已变化，未发送');
 const operation=await auth({op:'prepare_sms',line_epoch:line.line,idempotency_key:crypto.randomUUID(),recipient,text});current(epoch);
 if(!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(operation?.id||'')||operation.state!=='prepared')throw Error('准备结果未确认，未提交发送');
 if(pending)throw Error('已有其他操作，本次未提交');
 const old={type:'sms',action:'send',id:operation.id,state:operation.state,submit_started:false};pending=old;await save('pending',old);current(epoch);check();
 if(pending!==old||$('recipient').value.trim()!==recipient||$('text').value!==text)throw Error('草稿已变化，尚未发送；可放弃未发送操作');
 await submit(check);return true;
}
async function closeSms(){
 const epoch=viewEpoch,old=pending;if(old?.type!=='sms'||!(['submitted','cancelled'].includes(old.state)||old.state==='prepared'&&!old.submit_started))throw Error('发送结果尚未确认，请保留并查询');
 if(old.state==='prepared'&&!confirm('放弃这笔尚未提交的短信操作？正文会保留，设备不会自动发送它。'))return;
 const receipts=await stored('sms-operation-receipts')||[];current(epoch);if(pending!==old||!Array.isArray(receipts))throw Error('操作记录已变化');
 await save('sms-operation-receipts',[...receipts.filter(x=>x.id!==old.id),{...old,local_discarded:old.state==='prepared'}].slice(-64));current(epoch);if(pending!==old)throw Error('当前操作已变化');
 await save('pending',null);current(epoch);if(pending!==old)throw Error('当前操作已变化');pending=null;
 if(old.state!=='prepared'){$('recipient').value='';$('text').value='';}smsLength();showPending();notice(old.state==='prepared'?'未发送操作已关闭，正文保留。':'本次操作已完成，记录已保存。');
}
// One visible task owns the same durable operation slot as daily/manual controls.
// Recovery only queries/archives exact receipts. It never retries an old action.
function showTestControls(){
 const running=testWorking||callTest.running,locked=busy||running;
 $('test-check').disabled=locked;$('test-sms').disabled=locked;
 $('test-forwarding').disabled=locked;
 $('test-start').disabled=locked||!audioReady;$('test-incoming-start').disabled=locked||!audioReady;
 $('test-stop').disabled=!running||testTask==='forwarding';$('test-recover').disabled=locked||!pending;
 $('test-recovery').hidden=!pending;
 $('test-pending-state').textContent=pending?'有一笔上次的操作需要核对。测试会先核对它；结果不明时会保留，不会重拨或重发。':'';
 $('test-copy').disabled=!testResult&&!pending;
 if(testCenterComponent&&testCenterActive){
  const apBlocked=apConfigurator?.working||apConfigurator?.managing,phoneBlocked=dailyPhone?.working||dailyPhone?.managing;
  const actions=Object.fromEntries(testCenterBindings.map(([task,id])=>{
   const reason=task!=='stop'&&apBlocked?'请先在 Wi-Fi 配置区查询或结束当前配置':task!=='stop'&&phoneBlocked?'请先在电话区结束当前操作或通话':task==='forwarding'&&lease?'请先结束当前通话或释放控制租约':$(id).disabled?(task==='outgoing'||task==='incoming')&&!audioReady?'此设备暂未开启浏览器音频':task==='recover'?'没有可核对的原操作':task==='stop'?'当前没有可停止的测试':'当前操作处理中':'';
   return [task,{enabled:!reason,reason}];
  }));
  testCenterComponent.update({message:$('test-state').textContent,busy:locked,unresolved:!!pending?.submit_started&&!['submitted','cancelled'].includes(pending.state),actions});
 }
 publishSupportState();
}
function testMessage(text){testResult=text;$('test-state').textContent=text;showTestControls();}
async function testLogin(check){
 testMessage('正在登录此浏览器…');
 if(token)await sessionKeeper.ensure();else await login();check();
}
async function archiveTestCall(check=()=>{}){
 const epoch=viewEpoch,old=pending;
 await archiveEndedOperation({pending:old,request:command=>auth(command),archivePending,
  setPending:async value=>{current(epoch);check();if(pending!==old)throw Error('当前操作已变化');await save('pending',value);current(epoch);check();if(pending!==old)throw Error('当前操作已变化');pending=value;},
  current:()=>{current(epoch);check();if(pending!==old&&pending!==null)throw Error('当前操作已变化');}});
 showPending();
}
async function reconcileTestPending(check){
 const old=pending;if(!old)return;
 testMessage('正在核对上次操作，不会重新提交…');await query();check();
 if(pending!==old)throw Error('当前操作已变化');
 if(old.type==='call'&&['unknown','submitting'].includes(old.state)){
  await archiveTestCall(check);check();return;
 }
 const known=['submitted','cancelled'].includes(old.state);
 const unsent=old.state==='prepared'&&old.submit_started===false;
 if(!known&&!unsent)throw Error('上次操作结果尚未确认。请点击“复制测试结果”发给开发者；不会重拨或重发');
 if(unsent&&!confirm('上次有尚未提交的操作。保存回执并关闭它，再继续本次测试？旧操作不会被发送。'))throw Error('已保留上次尚未提交的操作');
 check();
 if(old.type==='call'){
  const status=await auth({op:'call_status'});check();
  if(status.available!==true||status.active_calls!==0)throw Error('仍有未结束或未确认的电话，请先结束通话');
  if(old.state==='submitted'){
   const response=await auth({op:'call_operation',operation_id:old.id});check();
   if(response.operation?.id!==old.id||response.operation.state!=='submitted'||!response.operation.call_id)throw Error('上次电话结果尚未确认');
   const call=await auth({op:'call_detail',call_id:response.operation.call_id});check();
   if(call.id!==response.operation.call_id||!(call.state==='ended'&&call.availability==='observed'||call.state==='reconciling'&&call.availability==='reconciling'&&call.modem_state===7))throw Error('尚未核实上次电话已结束');
  }
 }
 const receipt={...old,test_center_archive:true,local_discarded:unsent};
 await archivePending(receipt);check();if(pending!==old)throw Error('当前操作已变化');
 await save('pending',null);check();if(pending!==old)throw Error('当前操作已变化');pending=null;showPending();
}
async function runTestCenter(task){
 if(testWorking||callTest.running)return;
 if(apConfigurator?.working||apConfigurator?.managing){testMessage('请先在 Wi-Fi 配置区查询或结束当前配置，再开始其他测试。');return;}
 const generation=++testGeneration,epoch=viewEpoch;testWorking=true;testTask=task;
 const check=()=>{current(epoch);if(generation!==testGeneration)throw Error('测试已停止；不会继续提交，已有操作保留核对');};
 showTestControls();
 try{
  await testLogin(check);
  if(task==='check'){
   testMessage('正在检查设备与电话状态…');
   const line=await auth({op:'line_status'});check();const call=await auth({op:'call_status'});check();
   let network=null;try{network=await auth({op:'network_status'});}catch{check();}check();
   const connected=kind=>network?.devices?.some(device=>device.kind===kind&&device.state===100);
   testMessage(`检查完成：SIM ${line.status==='ready'?'已就绪':'尚未就绪'}；电话${call.available===true?'服务可用':'服务暂不可用'}；${Number.isSafeInteger(call.active_calls)?call.active_calls:'未知'}个活动呼叫。`+(network?`\nWi-Fi ${connected('wifi')?'已连接':'未连接'}；USB ${connected('ethernet')?'已连接':'未连接'}；蜂窝数据${connected('cellular')?'已连接':'未连接'}。`:'\n网络状态暂不可读取。')+(pending?'\n有上次操作，请点击下方“核对上次操作”。':'\n没有待处理操作。'));return;
  }
  await reconcileTestPending(check);check();
  if(task==='recover'){testMessage('上次操作已核对，回执已保存。现在可以选择一项测试。');return;}
  if(task==='sms'){
   const draft=$('text').value,recipient=$('recipient').value;
   if((draft&&draft!=='CXYE')||(recipient&&recipient!=='10010')){
    if(!confirm('当前有其他短信草稿。将它保存在本机，再准备 10010 / CXYE 测试？')){testMessage('已保留草稿，未发送测试短信。');return;}
    const savedDraft=await stored('test-center-saved-draft');check();
    if(savedDraft&&(savedDraft.recipient!==recipient||savedDraft.text!==draft)&&!confirm('本机已有另一份测试前草稿备份。用当前草稿替换该备份？取消可保留两者并停止测试。'))throw Error('原备份与当前草稿均已保留，未发送');
    check();
    await save('test-center-saved-draft',{recipient,text:draft});check();$('test-restore-draft').hidden=false;
   }
   $('recipient').value='10010';$('text').value='CXYE';smsLength();
   testMessage('即将查询余额；请确认弹窗中的 10010 / CXYE。只发送一次。');
   const sent=await dailySendSms(check);check();
   testMessage(!sent?'已取消，未发送测试短信。':pending?.state==='submitted'?'测试短信已提交一次。正在读取收件箱；运营商回复可能稍后到达。':'发送结果未确认，记录已保留；不会再次发送。');
   if(sent&&pending?.state==='submitted'){await inboxPage(true);check();$('sms-panel').open=true;testMessage('测试短信已提交一次，收件箱已展开。请查看最新运营商回复；需要时点击“刷新收件箱”，不要重复发送。');}return;
  }
  if(!['outgoing','incoming'].includes(task))throw Error('测试类型无效');
  await callTest.start(task);check();
 }catch(error){if(generation===testGeneration&&epoch===viewEpoch)testMessage('测试停止：'+(error.message||'请稍后核对')+'；已有记录保留，不会自动重试');}
 finally{testWorking=false;showTestControls();}
}
async function copyTestResult(){
 const states=['prepared','submitting','submitted','cancelled','unknown'];
 const report={format:1,test:['check','recover','sms','outgoing','incoming','forwarding'].includes(testTask)?testTask:null,result:testResult||'尚未测试',operation:pending?{type:['call','sms'].includes(pending.type)?pending.type:'other',action:['dial','accept','hangup','dtmf','send'].includes(pending.action)?pending.action:'other',operation_id:/^[0-9a-f-]{36}$/i.test(pending.id||'')?pending.id:null,state:states.includes(pending.state)?pending.state:'other',submit_started:pending.submit_started===true}:null};
 const text=JSON.stringify(report,null,2);
 try{await navigator.clipboard.writeText(text);notice('测试结果已复制，直接粘贴发来即可。');}
 catch{$('test-report').value=text;$('test-report').hidden=false;notice('请选取首页结果框中的文字，复制发来即可。');}
}
async function restoreTestDraft(){
 const epoch=viewEpoch;if(pending)throw Error('请先核对上次操作，再恢复草稿');
 const draft=await stored('test-center-saved-draft');current(epoch);
 if(!draft||typeof draft.recipient!=='string'||typeof draft.text!=='string'||draft.recipient.length>32||new TextEncoder().encode(draft.text).length>4096)throw Error('没有可恢复的草稿');
 if(!confirm('恢复测试前的草稿并替换当前输入？只恢复文字，不发送。'))return;
 if(pending)throw Error('当前操作已变化');
 // Retain the backup: logout can clear the visible fields at any time.
 $('recipient').value=draft.recipient;$('text').value=draft.text;smsLength();
 notice('已恢复原草稿，尚未发送；本机备份仍保留。');
}
function smsLength(){$('sms-length').textContent=`正文 ${new TextEncoder().encode($('text').value).length} / 4096 字节`;} $('text').oninput=smsLength;
async function act(fn){if(busy)return;if(apConfigurator?.working||apConfigurator?.managing){notice('请先在 Wi-Fi 配置区查询或结束当前配置');return;}if(dailyPhone?.working||dailyPhone?.managing){notice('请先在电话区结束当前操作或通话');return;}const generation=++actionGeneration,epoch=viewEpoch;busy=true;showPending();try{await fn();}catch(error){if(epoch===viewEpoch&&generation===actionGeneration)notice(error.message||'操作失败');}finally{if(generation===actionGeneration){busy=false;showPending();}}}
function bind(id,fn){$(id).onclick=()=>act(fn);}
const bluetoothLabels={airsim:'AirSIM 手机蓝牙',nassimhub:'NasSimHub 蓝牙'};
const bluetoothErrors={
 bluetooth_call_busy:'有通话进行中，挂断后再切换。',
 bluetooth_switch_failed:'切换失败，请刷新状态核对。',
 bluetooth_recovery_required:'蓝牙服务需要维护恢复。',
 bluetooth_nas_not_ready:'请先在维护端配置 N1 蓝牙配对。',
 bluetooth_mode_stale:'设备模式已变化，请刷新状态。',
 bluetooth_mode_unavailable:'蓝牙模式服务暂不可用，请稍后刷新。'
};
let bluetoothState=null,bluetoothTarget=null,bluetoothMessage='';
let bluetoothRead=null,bluetoothChange=null,bluetoothNeedsLogin=false,bluetoothVerified=false;
let nasBinding=null,nasCodeTimer=null;
function nasModeReady(){return !!token&&bluetoothState?.effective==='nassimhub'&&!bluetoothState.pending;}
function clearNasCode(){
 clearTimeout(nasCodeTimer);nasCodeTimer=null;
 $('bt-nas-binding-status').textContent=nasBinding?.pairings?.length?'已绑定一台 NasSimHub。':nasBinding?'尚未绑定。':'请读取绑定状态。';
}
function drawNasBinding(){
 const ready=nasModeReady();
 $('bt-nas-binding').hidden=!ready;
 if(!ready&&nasCodeTimer)clearNasCode();
 $('bt-nas-binding-read').disabled=!ready;
 $('bt-nas-binding-code').disabled=!ready||!nasBinding||nasBinding.pairings.length!==0;
 $('bt-nas-binding-revoke').hidden=!ready||nasBinding?.pairings?.length!==1;
}
function nasBindingCommand(op,fields={}){
 if(!nasModeReady())throw Error('请先登录并启用 NasSimHub 蓝牙模式。');
 return api({op:'nas_bluetooth',request:{...fields,token,op}});
}
async function readNasBinding(){
 const status=await nasBindingCommand('airsim_status');
 if(!status||typeof status.enabled!=='boolean'||!Array.isArray(status.pairings)||
  status.pairings.length>1||status.pairings.some(item=>!/^[a-f0-9]{24}$/.test(item?.id)))throw Error('绑定状态无效。');
 nasBinding=status;clearNasCode();drawNasBinding();
}
async function showNasCode(){
 await readNasBinding();
 if(nasBinding.pairings.length)throw Error('已绑定。更换 NasSimHub 前需先解除绑定。');
 if(!nasBinding.enabled)await nasBindingCommand('airsim_configure',{enabled:true,pcm_rate:8000});
 const result=await nasBindingCommand('airsim_open_pairing');
 if(!nasModeReady())return;
 if(!/^[0-9]{6}$/.test(result?.code)||!Number.isSafeInteger(result?.expires_at))throw Error('配对码结果无效。');
 $('bt-nas-binding-status').textContent='一次性配对码 '+result.code+'。在 N1 输入，2 分钟内有效。';
 nasCodeTimer=setTimeout(clearNasCode,120000);
}
async function revokeNasBinding(){
 await readNasBinding();
 const pairing=nasBinding.pairings[0];
 if(!pairing||!confirm('解除当前 NasSimHub 绑定？原连接将失效。'))return;
 const result=await nasBindingCommand('airsim_revoke',{pairing_id:pairing.id});
 if(result?.revoked!==true)throw Error('未确认解除绑定，请刷新核对。');
 await readNasBinding();
}
function resetBluetoothMode(){
 bluetoothState=null;bluetoothTarget=null;bluetoothMessage='';
 bluetoothRead=null;bluetoothChange=null;bluetoothNeedsLogin=false;bluetoothVerified=false;
 nasBinding=null;clearNasCode();
 drawBluetoothMode();
}
function drawBluetoothMode(){
 const state=bluetoothState;
 const waiting=!!(bluetoothRead||bluetoothChange||state?.pending);
 drawNasBinding();
 const locked=!token||!bluetoothVerified||waiting||bluetoothNeedsLogin||state?.can_switch!==true;
 for(const name of Object.keys(bluetoothLabels)){
  const button=$('bt-mode-'+name);
  button.disabled=locked||(name==='nassimhub'&&!state.nas_configured);
  button.setAttribute('aria-pressed',String(!!state&&bluetoothTarget===name));
 }
 $('bt-airsim-state').textContent=!state?'待查询':state.effective==='airsim'?'使用中':'未启用';
 $('bt-nas-state').textContent=!state?'待查询':state.effective==='nassimhub'?'使用中':state.nas_configured?'已配置':'未配置 N1';
 $('bt-mode-read').disabled=!token||!!(bluetoothRead||bluetoothChange);
 const loginButton=$('bt-mode-login');
 loginButton.hidden=!!token&&!bluetoothNeedsLogin;
 loginButton.disabled=!!(bluetoothRead||bluetoothChange);
 loginButton.textContent=token?'重新验证所有者':'所有者登录';
 const apply=$('bt-mode-apply');
 apply.disabled=locked||!bluetoothTarget||(bluetoothTarget==='nassimhub'&&!state.nas_configured)||
  (state.healthy&&bluetoothTarget===state.mode);
 const toggle=$('bt-nas-toggle'),nasSelected=state?.mode==='nassimhub';
 toggle.disabled=locked||(!nasSelected&&!state.nas_configured);
 toggle.textContent=nasSelected?'关闭 NasSimHub 蓝牙':'开启 NasSimHub 蓝牙';
 toggle.setAttribute('aria-pressed',String(nasSelected));
 apply.textContent=apply.disabled?'切换模式':'切换到 '+bluetoothLabels[bluetoothTarget];
 $('bt-mode-status').textContent=bluetoothMessage||
  (!token?'请先用所有者身份登录。':!state?'正在读取设备状态…':
   state.pending?'正在切换到 '+bluetoothLabels[state.pending]+'…':
   (state.effective?'当前使用 '+bluetoothLabels[state.effective]:'蓝牙服务未运行')+
   (state.last_error?'。'+(bluetoothErrors[state.last_error]||'切换未确认，请刷新状态。'):
    state.nas_configured?'。':'。NasSimHub 需要先配置 N1 配对。'));
}
function showBluetoothMode(info,keepSelection=false){
 if(!info||!Object.hasOwn(bluetoothLabels,info.mode)||typeof info.nas_configured!=='boolean'||
  (info.pending!=null&&!Object.hasOwn(bluetoothLabels,info.pending)))throw Error('蓝牙模式响应无效');
 const kept=keepSelection&&bluetoothState?.mode===info.mode&&bluetoothTarget;
 bluetoothState=info;bluetoothVerified=true;
 bluetoothTarget=info.pending||(kept&&(kept!=='nassimhub'||info.nas_configured)?kept:info.mode);
}
async function readOwnerStatus(op,valid){
 for(const delay of [0,180,550,1100]){
  if(delay)await new Promise(resolve=>setTimeout(resolve,delay));
  if(!valid())return null;
  try{return await auth({op});}
  catch(error){if(!transientReadError(error)||delay===1100)throw error;}
 }
}
function explainBluetoothError(error,fallback){
 const code=error?.coreCode;
 if(code==='denied'||code==='owner_reauthentication_required'){
  bluetoothNeedsLogin=true;
  return code==='denied'?'当前会话无法管理蓝牙，请用所有者身份登录。':'请重新验证所有者身份。';
 }
 return bluetoothErrors[code]||fallback;
}
async function readBluetoothMode(){
 if(!token){drawBluetoothMode();return;}
 if(bluetoothRead||bluetoothChange)return;
 const epoch=viewEpoch,job={};
 const valid=()=>bluetoothRead===job&&epoch===viewEpoch&&!!token;
 bluetoothRead=job;bluetoothMessage='正在读取设备状态…';drawBluetoothMode();
 try{
  const state=await readOwnerStatus('bluetooth_mode_status',valid);
  if(!valid())return;
  showBluetoothMode(state,true);bluetoothNeedsLogin=false;bluetoothMessage='';
 }catch(error){
  if(!valid())return;
  bluetoothVerified=false;
  bluetoothMessage=explainBluetoothError(error,'暂时读不到蓝牙状态，请稍后刷新。');
  if(bluetoothNeedsLogin){bluetoothState=null;bluetoothTarget=null;}
 }finally{
  if(bluetoothRead===job){bluetoothRead=null;drawBluetoothMode();}
 }
}
async function applyBluetoothMode(mode=bluetoothTarget){
 const state=bluetoothState,expected=state?.mode,epoch=viewEpoch;
 if(!token||!bluetoothVerified||bluetoothRead||bluetoothChange||bluetoothNeedsLogin||
  state?.pending||state?.can_switch!==true||!Object.hasOwn(bluetoothLabels,mode)||
  (mode==='nassimhub'&&!state.nas_configured)||(state.healthy&&expected===mode))return;
 if(!confirm('切换到 '+bluetoothLabels[mode]+'？当前蓝牙连接将断开。'))return;
 const job={},valid=()=>bluetoothChange===job&&epoch===viewEpoch&&!!token;
 bluetoothChange=job;bluetoothMessage='正在提交切换…';drawBluetoothMode();
 try{
  const initial=await auth({op:'bluetooth_mode_set',expected,mode});
  if(!valid())return;
  showBluetoothMode(initial);bluetoothMessage='';drawBluetoothMode();
  if(!initial.pending)return;
  for(let i=0;i<50;i++){
   await new Promise(resolve=>setTimeout(resolve,800));
   if(!valid())return;
   const state=await readOwnerStatus('bluetooth_mode_status',valid);
   if(!valid())return;
   showBluetoothMode(state);drawBluetoothMode();
   if(!state.pending)return;
  }
  bluetoothMessage='切换仍在进行，请刷新状态确认。';
 }catch(error){
  if(!valid())return;
  bluetoothVerified=false;
  bluetoothMessage=explainBluetoothError(error,'切换结果未确认，请刷新状态。');
 }finally{
  if(bluetoothChange===job){bluetoothChange=null;drawBluetoothMode();}
 }
}
for(const name of Object.keys(bluetoothLabels)){
 const button=$('bt-mode-'+name);
 button.onclick=()=>{if(!button.disabled){bluetoothTarget=name;drawBluetoothMode();}};
}
let usbShare=null,usbShareJob=null;
function drawUsbShare(message=''){
 const enabled=usbShare?.enabled===true;
 const toggle=$('usb-share-toggle');
 toggle.setAttribute('aria-checked',String(enabled));
 toggle.textContent=enabled?'关闭 USB 供网':'开启 USB 供网';
 toggle.disabled=!token||!usbShare||!!usbShareJob;
 $('usb-share-read').disabled=!token||!!usbShareJob;
 $('usb-share-dns').disabled=!token||!usbShare||!!usbShareJob;
 if(usbShare)$('usb-share-dns').value=usbShare.dns;
 $('usb-share-ipv6').textContent=!usbShare?'—':!enabled?'已关闭':
  usbShare.ipv6_ready===true?'可自动获取地址和路由':
  usbShare.ipv6_ready===false?'等待 USB 或 Wi-Fi IPv6':'系统组件待更新';
 $('usb-share-state').textContent=message||(!usbShare?'等待设备状态。':
  !enabled?'供网已关闭，USB 管理连接仍可用。':
  !usbShare.usb_connected?'供网已开启，等待 USB 连接。':
  !usbShare.wifi_ready?'供网已开启，等待 Wi-Fi 联网。':'供网已开启，USB 和 Wi-Fi 均已就绪。');
}
function resetUsbShare(){
 usbShare=null;usbShareJob=null;drawUsbShare('登录后读取状态。');
}
async function usbShareRequest(change){
 if(!token||usbShareJob)return;
 const job={},epoch=viewEpoch,valid=()=>job===usbShareJob&&epoch===viewEpoch&&!!token;
 usbShareJob=job;drawUsbShare(change?'正在应用 USB 供网设置…':'正在读取 USB 供网状态…');
 let message='';
 try{
  const reply=await auth(change?{op:'usb_share_set',...change}:{op:'usb_share_status'});
  if(!valid())return;
  if(typeof reply?.enabled!=='boolean'||!['cloudflare','quad9'].includes(reply.dns))throw Error('USB share receipt');
  usbShare=reply;
 }catch(error){
  if(!valid())return;
  usbShare=null;
  message=error?.coreCode==='owner_reauthentication_required'?'请重新登录管理员账号，再刷新状态。':
   change?'未确认设置结果。请先刷新核对。':'暂时读取不到 USB 供网。请确认系统组件已安装。';
 }finally{
  if(valid()){usbShareJob=null;drawUsbShare(message);}
 }
}
function readUsbShare(){return usbShareRequest();}
$('usb-share-read').onclick=()=>void readUsbShare();
$('usb-share-toggle').onclick=()=>{if(usbShare)void usbShareRequest({enabled:!usbShare.enabled,dns:$('usb-share-dns').value});};
$('usb-share-dns').onchange=()=>{if(usbShare)void usbShareRequest({enabled:usbShare.enabled,dns:$('usb-share-dns').value});};

let dataRoaming=null,roamingRead=null,roamingWrite=null,roamingIntent=null,roamingNeedsLogin=false,roamingMessage='';
const roamingDialog=$('data-roaming-dialog'),roamingAck=$('data-roaming-ack');
const roamingSubmit=$('data-roaming-submit'),roamingToggle=$('data-roaming-toggle'),roamingStatus=$('data-roaming-state');
function drawDataRoaming(){
 const enabled=dataRoaming?.enabled===true;
 roamingToggle.setAttribute('aria-checked',String(enabled));
 $('data-roaming-label').textContent=enabled?'开启':'关闭';
 roamingToggle.disabled=!token||dataRoaming?.available!==true||!!roamingWrite||roamingNeedsLogin;
 $('data-roaming-login').hidden=!roamingNeedsLogin;
 roamingStatus.textContent=roamingMessage||(!token?'请用所有者身份登录。':
  dataRoaming?.available===true?(enabled?'国际数据漫游已开启。':'国际数据漫游已关闭。'):
  (dataRoaming?.reason||'正在同步设备状态…'));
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
 if(!token||roamingWrite||roamingRead)return;
 const epoch=viewEpoch,job={};
 const valid=()=>roamingRead===job&&epoch===viewEpoch&&!!token;
 roamingRead=job;roamingMessage='';drawDataRoaming();
 try{
  const info=await readOwnerStatus('data_roaming_status',valid);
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
 const epoch=viewEpoch,job={};
 const valid=()=>roamingWrite===job&&epoch===viewEpoch&&!!token;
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
 roamingIntent={epoch:viewEpoch,version:dataRoaming.version};
 roamingAck.checked=false;roamingSubmit.disabled=true;roamingDialog.returnValue='';roamingDialog.showModal();
}
roamingAck.onchange=()=>{roamingSubmit.disabled=!roamingAck.checked;};
roamingDialog.addEventListener('close',()=>{
 const intent=roamingIntent,allowed=roamingDialog.returnValue==='enable'&&roamingAck.checked;
 roamingIntent=null;roamingAck.checked=false;roamingSubmit.disabled=true;
 if(allowed&&intent?.epoch===viewEpoch)void act(()=>setDataRoaming(true,intent.version));
});
bind('data-roaming-toggle',toggleDataRoaming);
bind('data-roaming-login',async()=>{
 if(!token){dashboard.go('login');return;}
 if(lease)throw Error('请结束当前通话后再验证身份');
 await login({destination:'sim'});
});
setInterval(()=>{
 if(dashboard.page==='sim'&&token&&!document.hidden&&!roamingNeedsLogin&&!roamingDialog.open)void readDataRoaming();
},10000);
$('bt-mode-read').onclick=()=>void readBluetoothMode();
bind('bt-mode-login',async()=>{
 if(!token){dashboard.go('login');return;}
 try{await login({destination:'ble'});await readBluetoothMode();}
 catch(error){drawBluetoothMode();throw error;}
});
bind('bt-mode-apply',()=>applyBluetoothMode());
bind('bt-nas-toggle',()=>applyBluetoothMode(bluetoothState?.mode==='nassimhub'?'airsim':'nassimhub'));
bind('bt-nas-binding-read',readNasBinding);
bind('bt-nas-binding-code',showNasCode);
bind('bt-nas-binding-revoke',revokeNasBinding);
drawBluetoothMode();
function clearConsoleSession(message){
 viewEpoch++;actionGeneration++;busy=false;
 for(const controller of requests)controller.abort();
 requests.clear();token=null;authenticatedDevicePin=null;lease=null;updatePackage.reset();
 dashboard.reset();resetBluetoothMode();resetDataRoaming();clearHistory();
 historySources=[];$('history-source').replaceChildren();$('history-entity').replaceChildren();$('history-section').hidden=true;
 for(const id of ['sms-detail','call-detail','recipient','text','number','dtmf','events']){
  const element=$(id);if('value' in element)element.value='';else element.textContent='';
 }
 for(const id of ['inbox','calls','call-id'])$(id).replaceChildren();
 $('status').textContent='未登录';$('lease').textContent='没有控制租约';notice(message);showPending();showAudio();
}
$('owner-login-form').onsubmit=event=>{
 event.preventDefault();
 if(ownerSetup===false)void act(passwordLogin);
};
$('show-owner-password').onclick=()=>{
 const input=$('owner-password'),show=input.type==='password',button=$('show-owner-password');
 input.type=show?'text':'password';
 button.textContent=show?'隐藏':'显示';
 button.setAttribute('aria-pressed',String(show));
};
bind('browser-login',browserLogin);bind('pair',pair);bind('login',login);
$('logout').onclick=()=>{restoreCachedConsole=false;forgetTabSession();clearConsoleSession('已退出；设备租约到期后清理呼叫');};
bind('refresh',refresh);bind('sync',sync);
bind('sms-login',async()=>{await login();$('sms-management-state').textContent=smsManager.available?'已重新登录，请重新选择短信后管理。':'当前浏览器没有所有者管理权限，请使用已认领的所有者浏览器。';});
bind('daily-login',login);$('daily-logout').onclick=()=>$('logout').onclick();bind('sms-refresh',()=>inboxPage(true));bind('send-sms',dailySendSms);bind('sms-query',query);bind('sms-close',closeSms);
$('forwarding-history-refresh').onclick=()=>forwardingHistory.action(g=>forwardingHistory.read(g));
const forwardingPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{forwardingPanel.reset();forwardingHistory.reset();forwardingPreviousLogout();};
$('forwarding-panel').ontoggle=()=>{if(!$('forwarding-panel').open){forwardingPanel.suspend();forwardingHistory.reset();}else if(dashboard.page==='forwarding'){void forwardingPanel.enter();}};
bind('test-restore-draft',restoreTestDraft);
bind('network-login',login);const networkPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{networkPanel.stop();networkPreviousLogout();};
const syncPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{eventSync.reset();smsView++;smsPreview++;callsView++;callsPreview++;historySourcesView++;invalidatePage('sms');invalidatePage('calls');inboxCursor=null;callsCursor=null;$('call-detail').textContent='';$('more-inbox').disabled=true;$('more-calls').disabled=true;syncPreviousLogout();};
const smsPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{smsManager.reset();smsPreviousLogout();};
const phonePreviousLogout=$('logout').onclick;$('logout').onclick=()=>{dailyPhone.reset();phonePreviousLogout();};
const sessionPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{sessionKeeper.reset();sessionPreviousLogout();};
bind('refresh-history',loadHistory);bind('more-history',()=>historyPage());$('history-source').onchange=()=>{historyTypes();return act(()=>historyPage(true));};$('history-entity').onchange=()=>{clearHistory();return act(()=>historyPage(true));};
bind('wifi-login',async()=>{await login({destination:'network'});if($('wifi-section').open)openWifiPanel();});
$('wifi-section').addEventListener('toggle',()=>{if($('wifi-section').open)openWifiPanel();else stopWifiPanel();});
$('wifi-networks-refresh').onclick=()=>void loadWifiNetworks();
$('wifi-manual').onclick=()=>{
 if(wifiConnecting())return;
 $('wifi-ssid').value='';$('wifi-passphrase').value='';showWifiForm(true);$('wifi-ssid').focus();
};
$('wifi-connect-form').onsubmit=event=>{event.preventDefault();void act(beginWifi);};
$('wifi-status').onclick=()=>void checkWifiConnection();
const previousLogout=$('logout').onclick;$('logout').onclick=()=>{clearWifi();$('wifi-section').hidden=true;previousLogout();};
bind('more-inbox',()=>inboxPage());bind('more-calls',()=>callsPage());bind('prepare-sms',()=>prepare('sms','send'));for(const action of ['dial','accept','hangup','dtmf'])bind('prepare-'+action,()=>prepare('call',action));bind('submit',submit);bind('query',query);bind('clear',async()=>{if(!pending||!['submitted','cancelled'].includes(pending.state))throw Error('当前结果必须保留查询');pending=null;await save('pending',null);showPending();});
bind('archive-ended-call',async()=>{const epoch=viewEpoch,old=pending;await archiveEndedOperation({pending:old,request:command=>auth(command),archivePending,setPending:async value=>{current(epoch);await save('pending',value);current(epoch);pending=value;},current:()=>{current(epoch);if(pending?.id!==old?.id&&pending!==null)throw Error('当前操作已变化');}});showPending();notice('已核对呼叫结束并保存不确定操作记录；未重拨，设备原记录保持');});
setInterval(()=>{if(token&&lease&&!busy&&!callTest.running&&!dailyPhone.managing)act(async()=>{try{const r=await auth({op:'renew_call',lease});lease=r.lease;$('lease').textContent='控制租约已续期';showAudio();}catch(e){lease=null;void audioLink.stop();showAudio();$('lease').textContent='控制租约已失效；核心清理正在处理';throw e;}});},10000);
initialize().catch(error=>{notice('初始化失败：'+error.message);testMessage('初始化未确认，请核对连接和浏览器存储后重新登录；未自动开始测试。');});

// Microphone permission may stay pending. It must not block hangup/logout.
$('audio-start').onclick=()=>{if(!token||!lease){notice('请先取得当前通话的控制租约');return;}const epoch=viewEpoch,authToken=token;void audioLink.start({token,lease}).catch(error=>{if(epoch===viewEpoch&&token===authToken)notice(error.message||'声音连接失败');}).finally(showAudio);};
$('audio-stop').onclick=()=>{void audioLink.stop();$('audio-state').textContent='声音已关闭；电话可在上方挂断';showAudio();};
$('audio-muted').onchange=()=>audioLink.mute($('audio-muted').checked);
bind('audio-play',()=>audioLink.play());
for(const [id,task] of [['test-check','check'],['test-start','outgoing'],['test-incoming-start','incoming'],['test-sms','sms'],['test-recover','recover']])bind(id,()=>runTestCenter(task));
bind('test-forwarding',async()=>{
 if(testWorking||callTest.running)return;if(apConfigurator?.working||apConfigurator?.managing){testMessage('请先在 Wi-Fi 配置区查询或结束当前配置，再测试 Bark。');return;}if(lease){testMessage('请先结束当前通话或释放控制租约，再测试 Bark。');return;}testWorking=true;testTask='forwarding';showTestControls();
 try{await forwardingQuick.run();}finally{testWorking=false;showTestControls();}
});
$('test-copy').onclick=()=>{void copyTestResult();};
$('test-stop').onclick=()=>{testGeneration++;void callTest.stop();testMessage('已请求停止；尚未提交的动作不会继续。已提交的短信不能撤回，结果不明记录会保留。');};
const audioPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{void callTest.stop(false);void audioLink.stop();$('audio-state').textContent='未连接声音';audioPreviousLogout();showAudio();};
addEventListener('pagehide',()=>{void callTest.stop(false);void audioLink.stop();});
const indicatorPreviousLogout=$('logout').onclick;
$('logout').onclick=()=>{configurationOpen=false;void configurationIndicator.set(false);indicatorPreviousLogout();};
bind('configuration-done',async()=>{configurationOpen=false;await configurationIndicator.set(false);notice('已结束本页配置');});
for(const panel of document.querySelectorAll('details[data-configuration]'))panel.addEventListener('toggle',()=>{if(token){configurationOpen=configurationVisible();void configurationIndicator.set(configurationOpen&&!document.hidden);}});
setInterval(()=>{if(token&&configurationOpen&&!document.hidden)void configurationIndicator.set(true);},10000);
document.addEventListener('visibilitychange',()=>{if(token)void configurationIndicator.set(configurationOpen&&!document.hidden);});
addEventListener('pagehide',()=>{configurationOpen=false;void configurationIndicator.set(false);});
addEventListener('pagehide',()=>networkPanel.stop());
addEventListener('pagehide',()=>eventSync.reset());
addEventListener('pagehide',()=>smsManager.reset());
addEventListener('pagehide',()=>dailyPhone.reset());
addEventListener('pagehide',()=>sessionKeeper.reset());
addEventListener('pagehide',()=>{forwardingPanel.reset();forwardingHistory.reset();});
const clientsPanel=new ClientsPanel({document,request:command=>auth(command),confirm:message=>confirm(message)});
addEventListener('pagehide',event=>{
 if(!event.persisted||!token&&!restoreCachedConsole)return;
 restoreCachedConsole=true;
 clientsPanel.reset();
 clearConsoleSession('返回页面后将核对原登录会话');
});
addEventListener('pageshow',event=>{
 if(!event.persisted||!restoreCachedConsole)return;
 const epoch=viewEpoch,generation=actionGeneration;
 void (async()=>{
  const identity=await api({op:'identity'},epoch);
  if(epoch===viewEpoch&&generation===actionGeneration)await resumeBrowserSession(identity,null);
  if(epoch===viewEpoch&&generation===actionGeneration&&!token)notice('原登录会话暂不可用，请重新登录');
 })().catch(()=>{
  if(epoch===viewEpoch&&generation===actionGeneration&&!token)notice('暂时读不到设备，可重新登录');
 }).finally(()=>{if(epoch===viewEpoch)restoreCachedConsole=false;});
});
const clientsPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{clientsPanel.reset();clientsPreviousLogout();};
nasBridgePanel=new NasBridgePanel({document,request:command=>auth(command),confirm:message=>confirm(message),crypto,getDevicePin:()=>authenticatedDevicePin,
 loadPending:()=>stored('nas-binding-pending'),savePending:(value,expected)=>atomicStored('nas-binding-pending',saved=>{
  if(JSON.stringify(nasPendingInput(saved))!==JSON.stringify(nasPendingInput(expected)))throw Error('NAS记录已由另一页面更新');return nasPendingInput(value);
 }),archivePending:async entry=>{
  const epoch=viewEpoch,record=nasReceiptInput(entry);await atomicStored('nas-binding-receipts',saved=>{current(epoch);const rows=saved??[];
   if(!Array.isArray(rows)||rows.length>64)throw Error('NAS核对回执不可用');const receipts=rows.map(nasReceiptInput);
   const previous=receipts.find(r=>r.intent.id===record.intent.id);if(previous){if(JSON.stringify(previous)!==JSON.stringify(record))throw Error('NAS回执与原记录冲突');return receipts;}
    if(receipts.length>=64)throw Error('NAS核对回执已满，请先导出并清理已留存回执');return [...receipts,record];});current(epoch);
  },loadJournal:guard=>{const epoch=viewEpoch;return readNasJournal(db,()=>{current(epoch);guard();});},
  clearJournal:(exported,guard)=>{const epoch=viewEpoch;return clearNasJournal(db,exported,authenticatedDevicePin,()=>{current(epoch);guard();});}});
const nasPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{authenticatedDevicePin=null;nasBridgePanel.reset();nasPreviousLogout();};
addEventListener('pagehide',()=>nasBridgePanel.reset());
document.addEventListener('visibilitychange',()=>{if(document.hidden)nasBridgePanel.reset();});
const apPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{apConfigurator?.suspend();apPreviousLogout();};
addEventListener('pagehide',()=>apConfigurator?.suspend());

// Presentation delegates to the already-bound handlers, including their act/generation fences.
const testCenterBindings=[['check','test-check'],['outgoing','test-start'],['incoming','test-incoming-start'],['sms','test-sms'],['forwarding','test-forwarding'],['stop','test-stop'],['recover','test-recover']];
const testCenterHelp=document.createElement('p');testCenterHelp.textContent='手动电话、短信和设备管理仍保留在下方各区。';
testCenterComponent=new TestCenter({document,root:$('test-component-host'),actions:Object.fromEntries(testCenterBindings.map(([task,id])=>[task,()=>$(id).onclick()])),debugElement:testCenterHelp});
const testCenterObserver=globalThis.MutationObserver?new MutationObserver(()=>showTestControls()):null;
const observeTestCenterSources=()=>{for(const id of ['ap-wifi-panel','phone-panel'])testCenterObserver?.observe($(id),{subtree:true,childList:true,attributes:true,characterData:true});};
observeTestCenterSources();showTestControls();
const testCenterPreviousLogout=$('logout').onclick;
$('logout').onclick=()=>{testCenterComponent.reset();testCenterPreviousLogout();testMessage('已退出；可点击检查状态重新登录，原操作仍需核对。');};
addEventListener('pagehide',()=>{testCenterActive=false;testCenterObserver?.disconnect();testCenterComponent.reset();});
addEventListener('pageshow',()=>{testCenterActive=true;observeTestCenterSources();showTestControls();});

function supportOperation(){
 const value=pending;
 if(!value||!['sms','call'].includes(value.type)||typeof value.id!=='string'||!/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(value.id))return null;
 return {id:value.id,type:value.type,state:['prepared','submitting','submitted','cancelled','unknown'].includes(value.state)?value.state:'unknown',submit_started:value.submit_started===true};
}
function publishSupportState(){
 if(!supportPanels||!testCenterActive)return;const row=supportOperation();
 const canQuery=!!row&&!!token&&!busy&&!testWorking&&!callTest.running&&!apConfigurator?.working&&!apConfigurator?.managing&&!dailyPhone?.working&&!dailyPhone?.managing;
 supportPanels.receipt.update(row?{...row,canQuery,canArchive:false}:null);
 supportPanels.diagnostics.update({origin:globalThis.location?.origin,device_pin:$('pin').value,operation:row});
 const read=supportConfigurationAllowed()?readSupportConfiguration:null;
 if(supportPanels.configuration.read!==read||supportConfigurationToken!==token){supportPanels.configuration.read=read;supportConfigurationToken=token;supportPanels.configuration.reset();}
}
function supportConfigurationAllowed(){return !!token&&testCenterActive&&!document.hidden&&!busy&&!testWorking&&!callTest.running&&!apConfigurator?.working&&!apConfigurator?.managing&&!dailyPhone?.working&&!dailyPhone?.managing;}
async function readSupportConfiguration({signal}){
 if(!supportConfigurationAllowed()||signal.aborted||supportConfigurationReading)throw Error('状态读取当前不可用');
 const authToken=token,epoch=viewEpoch,started=performance.now(),wallStarted=Date.now();
 if(!Number.isFinite(started)||!Number.isFinite(wallStarted))throw Error('无法核对证据年龄');
 supportConfigurationReading=true;
 try{
  const value=await auth({op:'forwarding_status'}),elapsed=performance.now()-started,wallElapsed=Date.now()-wallStarted;
  if(signal.aborted||!supportConfigurationAllowed()||authToken!==token||epoch!==viewEpoch||![elapsed,wallElapsed].every(v=>Number.isFinite(v)&&v>=0&&v<3000))throw Error('状态读取已过期');
  // Core service::verified accepts only a matching report sampled AFTER this
  // request began (within the Core clock's 1ms floor). Full round-trip time
  // plus 1ms conservatively bounds its age; HTTP
  // arrival alone is not evidence, and a status query cannot confirm a save.
  if(value?.available!==true||value.configuration_api!==true||value.service_management_api!==true||value.service_action!=='completed'||value.process_state_verified!==true||!Number.isSafeInteger(value.generation)||value.generation<0||!(value.enabled===true&&value.state==='running'||value.enabled===false&&value.state==='disabled'))throw Error('没有可核验的新鲜进程证据');
  return {source:'forwarding',age_ms:1+Math.ceil(Math.max(elapsed,wallElapsed)),data:{configuration_applied:false,process_state_verified:true,enabled:value.enabled,state:value.state}};
 }finally{supportConfigurationReading=false;}
}
async function querySupportOperation(id){
 const old=pending,epoch=viewEpoch;let completed=false;
 if(!old||old.id!==id||!['sms','call'].includes(old.type))throw Error('原操作已变化，请重新核对');
 await act(async()=>{if(pending!==old||viewEpoch!==epoch)throw Error('原操作已变化');await query();completed=true;});
 if(!completed||pending!==old||viewEpoch!==epoch)throw Error('查询未确认，原记录保留');
}
supportPanels={
 receipt:new OperationReceipt({document,root:$('support-receipt'),query:querySupportOperation}),
 diagnostics:new DiagnosticPanel({document,root:$('support-diagnostics'),copy:text=>navigator.clipboard.writeText(text)}),
 configuration:new ConfigurationState({document,root:$('support-configuration'),read:null,clock:()=>Date.now()}),
 usage:new UsageStatsPanel({document,root:$('support-usage'),read:null})
};
publishSupportState();
const supportPreviousLogout=$('logout').onclick;
$('logout').onclick=()=>{for(const panel of Object.values(supportPanels))panel.reset();supportPreviousLogout();publishSupportState();};
addEventListener('pagehide',()=>{supportPanels.configuration.read=null;supportConfigurationToken=null;for(const panel of Object.values(supportPanels))panel.reset();});
addEventListener('pageshow',()=>publishSupportState());
document.addEventListener('visibilitychange',()=>{if(document.hidden){supportPanels.configuration.read=null;supportPanels.configuration.reset();}else publishSupportState();});

const nknProductPanel=new NknProductPanel({document,root:$('support-nkn'),request:command=>auth(command),getToken:()=>token,login:()=>login(),confirm:message=>confirm(message),crypto,
 loadPending:()=>stored('nkn-control-pending'),
 savePending:async(value,expected)=>{
  const record=nknPendingInput(value);await atomicStored('nkn-control-pending',saved=>{const old=nknPendingInput(saved);if((old?.id??null)!==expected)throw Error('引擎操作记录已由另一页面更新，请先核对');return record;});
  if(JSON.stringify(nknPendingInput(await stored('nkn-control-pending')))!==JSON.stringify(record))throw Error('引擎记录未能读回，本次不提交');
 },
 archivePending:async value=>{
  const entry=nknArchiveInput(value),record=entry.record;
  await atomicStored('nkn-control-receipts',saved=>{const raw=saved??[];if(!Array.isArray(raw)||raw.length>64)throw Error('引擎回执不可用');const rows=raw.map(nknArchiveInput);const old=rows.find(r=>r.record?.id===record.id);if(old?.state==='accepted'&&entry.state==='unknown')throw Error('已确认回执不能覆盖为不确定');const next=rows.filter(r=>r.record?.id!==record.id);if(next.length>=64){const index=next.findIndex(r=>r.state==='accepted');if(index<0)throw Error('不确定回执已满，请保留并通过维护入口导出');next.splice(index,1);}return [...next,entry];});
  const rows=await stored('nkn-control-receipts');if(!Array.isArray(rows)||!rows.some(r=>JSON.stringify(r)===JSON.stringify(entry)))throw Error('引擎归档未能读回；原待核对记录保留');
 }
});
const nknPreviousLogout=$('logout').onclick;$('logout').onclick=()=>{nknPreviousLogout();nknProductPanel.reset();};
addEventListener('pagehide',()=>nknProductPanel.reset());
document.addEventListener('visibilitychange',()=>{if(document.hidden)nknProductPanel.reset();});
