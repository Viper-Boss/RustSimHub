// SPDX-License-Identifier: AGPL-3.0-only
import {parseNknStatus,nknStatusText,nknFieldLabel} from './nkn-status.js';
const uuid=s=>typeof s==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(s);
const context=s=>typeof s==='string'&&/^[0-9a-f]{64}$/.test(s);
const revision=s=>typeof s==='string'&&/^(0|[1-9][0-9]{0,18})$/.test(s)&&BigInt(s)<9223372036854775807n;
const owners=['manual_engine','remote','statistics'];
const requireValue=(v,message='状态或回执未确认，请保留记录并重新核对')=>{if(!v)throw Error(message);};
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&Object.keys(v).every(k=>keys.includes(k));
export function pendingInput(v){
 if(v===null||v===undefined)return null;
 requireValue(exact(v,['format','id','owner','enabled','expected_revision','core_instance'])&&v.format===1&&uuid(v.id)&&owners.includes(v.owner)&&typeof v.enabled==='boolean'&&revision(v.expected_revision)&&context(v.core_instance),'本机引擎回执损坏，请保留记录并通过维护入口核对');
 return {format:1,id:v.id,owner:v.owner,enabled:v.enabled,expected_revision:v.expected_revision,core_instance:v.core_instance};
}
export function reportInput(v){
 requireValue(exact(v,['available','configuration_api','revision','provider','remote_control_supported'])&&v.available===true&&v.configuration_api===true&&revision(v.revision)&&typeof v.remote_control_supported==='boolean');
 const p=v.provider;
 requireValue(exact(p,['contract','core_instance','owners','supervisor_state','root_generation','original_process_exit_verified','status'])&&p.contract===1&&context(p.core_instance)&&exact(p.owners,['manual','remote','statistics'])&&Object.values(p.owners).every(x=>typeof x==='boolean')&&['off','starting','ready','waiting_retry','stopping','unknown'].includes(p.supervisor_state)&&(p.root_generation===null||Number.isInteger(p.root_generation)&&p.root_generation>0&&p.root_generation<=0xffffffff)&&typeof p.original_process_exit_verified==='boolean');
 const status=parseNknStatus(p.status);requireValue(status.source!=='mock');
 if(status.source==='unavailable')requireValue(status.age_ms===null&&['enabled','service','path','dht'].every(k=>status[k]==='unknown')&&['rx_bytes','tx_bytes','rtt_ms','peer_count'].every(k=>status[k]===null));
 else requireValue(status.generation>0&&status.sequence>0&&status.age_ms!==null&&status.age_ms<=5000);
 requireValue(!p.original_process_exit_verified||p.supervisor_state==='off'&&!Object.values(p.owners).some(Boolean));
 return {...v,provider:{...p,owners:{...p.owners},status}};
}
export function receiptInput(v,record){
 requireValue(v&&v.request_id===record.id&&v.known===true&&['accepted','unknown'].includes(v.state)&&v.core_instance===record.core_instance&&v.owner===record.owner&&v.enabled===record.enabled&&v.expected_revision===record.expected_revision&&revision(v.admitted_revision)&&BigInt(v.admitted_revision)===BigInt(record.expected_revision)+1n&&v.not_found_is_not_proof===true);
 return {state:v.state,admitted_revision:v.admitted_revision};
}
export function archiveInput(v){
 requireValue(exact(v,['record','state','admitted_revision']));const record=pendingInput(v.record);requireValue(record);
 requireValue(v.state==='unknown'&&v.admitted_revision===null||v.state==='accepted'&&revision(v.admitted_revision)&&BigInt(v.admitted_revision)===BigInt(record.expected_revision)+1n);
 return {record,state:v.state,admitted_revision:v.admitted_revision};
}
const phase={off:'没有本轮运行请求',starting:'正在启动',ready:'已收到就绪快照',waiting_retry:'等待有限重连',stopping:'正在关闭',unknown:'运行结果未确认'};

// Keep the exact byte total in the details and in diagnostics. Do not round
// a 64-bit counter through Number even for the compact display.
export function nknTraffic(bytes){
 if(bytes==null)return '未知';
 const n=BigInt(bytes), units=['B','KiB','MiB','GiB','TiB','PiB','EiB'];
 let scale=1n,index=0;
 while(index<units.length-1&&n>=scale*1024n){scale*=1024n;index++;}
 const tenths=(n*10n+scale/2n)/scale;
 return String(tenths/10n)+(tenths%10n?'.'+(tenths%10n):'')+' '+units[index];
}

function engineDashboard(doc,root,buttons,state){
 const node=(name,cls,text)=>{
  const el=doc.createElement(name);
  if(cls)el.className=cls;
  if(text)el.textContent=text;
  return el;
 };
 const heading=node('div','nkn-snapshot'),path=node('strong','nkn-link'),phaseText=node('span');
 heading.append(path,phaseText);
 const values={},metrics=node('dl','nkn-metrics');
 for(const [key,title] of [['rx_bytes','接收'],['tx_bytes','发送'],['rtt_ms','节点往返延迟'],['peer_count','连接节点数']]){
  const item=node('div'),value=node('dd');
  value.dataset.nknMetric=key;
  values[key]=value;
  item.append(node('dt',null,title),value);
  metrics.append(item);
 }
 const service=node('p','nkn-service'),note=node('p','nkn-guidance');
 const facts=node('details','nkn-facts'),exactBytes=node('p'),evidence=node('p');
 facts.append(node('summary',null,'流量口径与运行依据'),exactBytes,evidence,
  node('p',null,'收发量累计本次引擎连接的 WebSocket 字节，含握手。延迟取自到节点的 TCP 连接，近期无有效样本时显示未知。连接节点数不代表用户数或安装量。'));
 const actions=node('div','nkn-actions');
 actions.append(buttons.read);
 if(buttons.diagnose){
  buttons.diagnose.textContent='一键诊断并复制';
  actions.append(buttons.diagnose);
 }
 const fallback=node('textarea','nkn-copy');
 fallback.readOnly=true;
 fallback.setAttribute('aria-label','可手动复制的脱敏诊断');
 fallback.hidden=true;
 const controls=node('div','nkn-owners'),ownership={};
 for(const [owner,title,on,off] of [['manual','手动运行','运行','释放'],['remote','远程接入','开启','关闭'],['statistics','统计查询','启用','关闭']]){
  const row=node('div'),description=node('div');
  ownership[owner]=node('small');
  description.append(node('strong',null,title),ownership[owner]);
  row.append(description);
  for(const [suffix,label] of [['_on',on],['_off',off]]){
   const button=buttons[owner+suffix];
   button.setAttribute('aria-label',button.textContent);
   button.textContent=label;
   row.append(button);
  }
  controls.append(row);
 }
 const pending=node('div','nkn-pending');
 pending.append(buttons.query,buttons.archive);
 state.className='nkn-feedback';
 root.replaceChildren(heading,metrics,service,note,actions,state,fallback,facts,controls,pending);
 return {
  pending(visible){pending.hidden=!visible;},
  offer(text){fallback.hidden=false;fallback.value=text;fallback.focus();fallback.select();},
  draw(data,fresh){
   const p=fresh?data.provider:null,s=p?.status,live=s?.source==='engine';
   const stale=!!data&&!fresh;
   if(stale&&!fallback.hidden)state.textContent='诊断已过期，请重新核对。';
   if(!fresh){fallback.hidden=true;fallback.value='';}
   path.dataset.link=live?s.path:'unknown';
   path.textContent=live?(s.path==='offline'?'不可达':nknFieldLabel('path',s.path)):stale?'已过期':p?'链路未知':'待核对';
   phaseText.textContent=p?phase[p.supervisor_state]:stale?'请重新读取':'尚无引擎快照';
   for(const key of ['rx_bytes','tx_bytes'])values[key].textContent=nknTraffic(s?.[key]);
   values.rtt_ms.textContent=s?.rtt_ms==null?'未知':s.rtt_ms+' ms';
   values.peer_count.textContent=s?.peer_count==null?'未知':String(s.peer_count);
   service.textContent='引擎 '+nknFieldLabel('enabled',s?.enabled)+' · 服务 '+nknFieldLabel('service',s?.service)+' · DHT '+nknFieldLabel('dht',s?.dht);
   note.textContent=stale?'超过有效期，已清除上次读数。':!p?'仅查看现有连接，不会为了诊断启动引擎。':
    s.last_error?nknFieldLabel('last_error',s.last_error):!live?'暂时没有引擎数据。':
    s.path==='offline'?'节点连接已断开。':s.path==='unknown'?'尚无路径证据。':'当前为节点链路，远端设备可达性尚未核实。';
   const bytes=value=>value==null?'未知':value+' B';
   exactBytes.textContent='接收 '+bytes(s?.rx_bytes)+' · 发送 '+bytes(s?.tx_bytes);
   evidence.textContent=(p?.original_process_exit_verified?'原受管实例退出已确认。':'原受管实例退出尚未确认。')+'手动、远程和统计共享引擎，释放一项不会停止其他请求。';
   for(const key of Object.keys(ownership)){
    ownership[key].textContent=!p?'待核对':p.owners[key]?'持有运行请求':
     key==='remote'&&!data.remote_control_supported?'固件未开放':'未持有';
   }
  }
 };
}
export class NknProductPanel {
 constructor({document,root,request,getToken,login=null,confirm,loadPending,savePending,archivePending,copy=null,workspace=false,crypto=globalThis.crypto,clock=()=>performance.now(),wallClock=()=>Date.now()}){
  Object.assign(this,{doc:document,request,getToken,login,confirm,loadPending,savePending,archivePending,copy,crypto,clock,wallClock});this.epoch=0;
  this.state=document.createElement('p');this.state.setAttribute('role','status');this.state.style.whiteSpace='pre-wrap';this.output=document.createElement('p');this.output.style.whiteSpace='pre-wrap';
  this.buttons={};const action=(key,text,fn)=>{const b=document.createElement('button');b.type='button';b.textContent=text;b.onclick=()=>this.action(fn);this.buttons[key]=b;return b;};
  root.replaceChildren(this.state,action('read','只读核对引擎状态',g=>this.read(g)),action('manual_on','请求运行引擎',g=>this.set(g,'manual_engine',true)),action('manual_off','释放手动运行请求',g=>this.set(g,'manual_engine',false)),action('remote_on','请求开启远程功能',g=>this.set(g,'remote',true)),action('remote_off','关闭远程功能请求',g=>this.set(g,'remote',false)),action('statistics_on','启用统计只读查询',g=>this.set(g,'statistics',true)),action('statistics_off','关闭统计查询请求',g=>this.set(g,'statistics',false)),action('query','核对上次回执',g=>this.query(g)),action('archive','保留不确定记录并解除本页阻止',g=>this.archive(g)),this.output);
  if(copy)root.append(action('diagnose','只读核对并复制远程诊断',g=>this.diagnose(g)));
  if(login){this.loginButton=document.createElement('button');this.loginButton.type='button';this.loginButton.textContent='管理登录后读取';this.loginButton.onclick=async()=>{if(this.busy)return;try{await login();await this.action(g=>this.read(g));}catch{this.state.textContent='登录或读取未确认；原回执保留。';}};root.append(this.loginButton);}
  if(workspace)this.dashboard=engineDashboard(document,root,this.buttons,this.state);
  this.reset();
 }
 reset(){this.epoch++;clearTimeout(this.timer);this.busy=false;this.sample=null;this.order=null;this.pending=null;this.state.textContent='默认不自动启停。请先使用所有者登录，再手动读取状态。';this.output.textContent='引擎状态未知；关闭运行请求不表示进程已经退出。';this.update();}
 current(g){requireValue(g===this.epoch&&!!this.getToken(),'会话已变化，请重新读取；原操作回执保留');}
 age(){if(!this.sample)return NaN;const a=this.clock()-this.sample.received,b=this.wallClock()-this.sample.wallReceived;return [a,b].every(n=>Number.isFinite(n)&&n>=0)?this.sample.elapsed+Math.max(a,b):NaN;}
 fresh(){const age=this.age(),observed=this.sample?.data.provider.status.age_ms??0;return Number.isFinite(age)&&age+observed<=5000;}
 update(){
  const blocked=this.busy||!this.getToken(),ready=!blocked&&!this.pending&&this.fresh(),p=this.sample?.data.provider;
  this.buttons.read.disabled=blocked;this.buttons.query.disabled=blocked||!this.pending;this.buttons.archive.disabled=blocked||!this.pending;
  if(this.buttons.diagnose)this.buttons.diagnose.disabled=blocked;
  this.buttons.manual_on.disabled=!ready||p.owners.manual||p.supervisor_state==='unknown';this.buttons.manual_off.disabled=!ready||!p.owners.manual;
  this.buttons.remote_on.disabled=!ready||!this.sample.data.remote_control_supported||p.owners.remote||p.supervisor_state==='unknown';this.buttons.remote_off.disabled=!ready||!p.owners.remote;
  this.buttons.statistics_on.disabled=!ready||p.owners.statistics||p.supervisor_state==='unknown';this.buttons.statistics_off.disabled=!ready||!p.owners.statistics;
  if(this.loginButton)this.loginButton.disabled=this.busy;
  this.dashboard?.pending(!!this.pending);
  if(!this.sample)this.dashboard?.draw(null,false);
 }
 render(){
  const p=this.sample?.data.provider;if(!p){this.update();return;}
  const fresh=this.fresh(),age=this.age();
  this.dashboard?.draw(this.sample.data,fresh);
  const ownership=fresh?`手动运行：${p.owners.manual?'持有':'未持有'}；远程功能：${p.owners.remote?'持有':'未持有'}；统计使用：${p.owners.statistics?'持有':'未持有'}`:'快照已陈旧，请手动重新读取。';
  this.output.textContent=[fresh?phase[p.supervisor_state]:'引擎管理状态未知',ownership,fresh&&p.original_process_exit_verified?'原受管实例退出已确认':'原受管实例退出尚未确认',this.sample.data.remote_control_supported?'远程入口可请求启用':'此候选入口尚未提供完整远程连接装配',nknStatusText(p.status,p.status.age_ms===null?NaN:p.status.age_ms+age),'手动、远程和统计共享引擎；释放一项不会停止另外两项的运行请求。读取不会续期授权。'].join('\n');this.update();
 }
 async action(fn){if(this.busy)return;const g=this.epoch;this.busy=true;this.update();try{await fn(g);}catch{if(g===this.epoch)this.state.textContent='操作或读取未获确认，原回执保留；不会自动再次提交。';}finally{if(g===this.epoch){this.busy=false;this.render();this.update();}}}
 async explainStatusFailure(g,error) {
  const {coreCode,httpStatus}=error ?? {};
  let message='设备未返回可核验的引擎状态，请稍后重新读取。';
  let unsupported=coreCode==='unsupported' || [404,501].includes(httpStatus);
  if(coreCode==='denied'){
   // Older releases use the same denial for a missing provider and for permission.
   const health=await this.request({op:'health'}).catch(()=>null);
   this.current(g);
   let available=health?.ok===true ? health.nkn_status_api : undefined;
   if(typeof available!=='boolean'){
    const capabilities=await this.request({op:'capabilities'}).catch(()=>null);
    this.current(g);
    available=capabilities?.schema===1 ? capabilities.nkn_status_api : undefined;
   }
   unsupported=available===false;
   message=available===true ? '引擎状态读取被拒绝，请在账户页重新验证所有者身份。' :
    '设备拒绝了引擎状态读取。请核对所有者身份及固件是否提供引擎管理。';
  } else if([401,403].includes(httpStatus) || coreCode==='owner_reauthentication_required') {
   message='引擎状态读取被拒绝，请在账户页重新验证所有者身份。';
  } else if(coreCode==='busy' || httpStatus===429) {
   message='设备暂忙，请稍后重新读取引擎状态。';
  }
  if(unsupported) message='当前固件未启用 NKN 引擎管理。公开使用统计仍可单独查询。';
  this.state.textContent=message+(this.pending?' 原操作回执已保留。':'');
  this.output.textContent='引擎状态未知。';
 }
 async read(g){
  this.current(g);clearTimeout(this.timer);this.sample=null;this.output.textContent='引擎状态未知；正在只读核对。';this.update();
  const pending=pendingInput(await this.loadPending());this.current(g);this.pending=pending;
  const start=this.clock(),wallStart=this.wallClock();let data;
  try{data=reportInput(await this.request({op:'nkn_status'}));}
  catch(error){
   this.current(g);
   await this.explainStatusFailure(g,error);
   return false;
  }
  this.current(g);
  const received=this.clock(),wallReceived=this.wallClock(),a=received-start,b=wallReceived-wallStart;
  requireValue([a,b].every(n=>Number.isFinite(n)&&n>=0&&n<3000),'读取超时或时钟变化，状态保持未知');
  const s=data.provider.status,old=this.order;
  if(old){requireValue(old.instance===data.provider.core_instance,'运行上下文已变化，请重新登录核对');if(s.source==='engine')requireValue(s.generation>old.generation||s.generation===old.generation&&s.sequence>old.sequence);}
  if(s.source==='engine')this.order={instance:data.provider.core_instance,generation:s.generation,sequence:s.sequence};
  this.sample={data,received,wallReceived,elapsed:Math.max(a,b)};clearTimeout(this.timer);this.timer=setTimeout(()=>this.render(),Math.max(0,5001-this.sample.elapsed-(s.age_ms??0)));
  this.state.textContent=this.pending?'上次请求待核对：'+this.pending.id+'。不会自动重做。':'已只读核对；运行请求和实际进程状态分别显示。';this.render();return true;
 }
 async diagnose(g){
  if(!await this.read(g))return;
  this.current(g);requireValue(this.fresh(),'诊断证据已过期，请重新核对');
  const p=this.sample.data.provider,s=p.status,age=s.age_ms===null?null:Math.ceil(s.age_ms+this.age());
  // Explicit allowlist: no token, host, device pin, membership or context ID.
  const status=Object.fromEntries(['source','enabled','service','path','dht','rx_bytes','tx_bytes','rtt_ms','peer_count','last_error'].map(k=>[k,s[k]]));
  const text=JSON.stringify({format:1,kind:'nkn_remote',supervisor_state:p.supervisor_state,owners:p.owners,status:{...status,age_ms:age},peer_count_meaning:'connected_nodes_not_users_or_installations',public_connectivity_verified:false},null,2);
  try{await this.copy(text);}catch{
   this.current(g);
   if(this.dashboard&&this.fresh()){
    this.dashboard.offer(text);
    this.state.textContent='浏览器未允许自动复制，可手动复制下方脱敏诊断。';
   }else this.state.textContent='未能复制诊断，请重新读取。';
   return;
  }
  this.current(g);this.state.textContent='已复制脱敏远程诊断；仅查询状态，没有启停引擎或探测公网。';
 }
 async set(g,owner,enabled){
  this.current(g);requireValue(this.fresh()&&!this.pending,'请先读取状态并核对上次回执');
  requireValue(owner==='statistics'||owner==='manual_engine'||owner==='remote'&&this.sample.data.remote_control_supported||owner==='remote'&&!enabled,'此功能入口尚不可用');
  if(!this.confirm(enabled?(owner==='statistics'?'允许统计只读查询使用共享 NKN 引擎及已配置的 Wi-Fi/USB 网络？授权有时限；不会参与安装上报、生成统计身份或发送链上订阅。':'请求启用此项引擎使用？授权有效期有限，不会自动续期。'):'释放此项运行请求？其他功能仍可能使用共享引擎。'))return;this.current(g);
  const record=pendingInput({format:1,id:this.crypto.randomUUID(),owner,enabled,expected_revision:this.sample.data.revision,core_instance:this.sample.data.provider.core_instance});
  await this.savePending(record,null);this.current(g);
  requireValue(JSON.stringify(pendingInput(await this.loadPending()))===JSON.stringify(record),'本机回执未能读回；没有向设备提交');this.current(g);this.pending=record;this.update();
  const result=await this.request({op:'set_nkn_enabled',request_id:record.id,owner,enabled,expected_revision:record.expected_revision,expected_core_instance:record.core_instance});this.current(g);
  await this.accept(g,record,result);
 }
 async accept(g,record,value){
  const receipt=receiptInput(value,record);
  if(receipt.state==='unknown'){this.state.textContent='运行请求结果不确定；回执保留，不会自动重发。';return;}
  await this.archivePending({record,state:'accepted',admitted_revision:receipt.admitted_revision});this.current(g);
  await this.savePending(null,record.id);this.current(g);requireValue(pendingInput(await this.loadPending())===null,'回执清理尚未确认；请重新读取');this.pending=null;
  if(await this.read(g))this.state.textContent='此项运行请求已核对；实际进程是否退出请看状态证据。';
 }
 async query(g){
  this.current(g);const record=pendingInput(await this.loadPending());this.current(g);requireValue(record,'没有待核对回执');this.pending=record;
  const result=await this.request({op:'nkn_request',request_id:record.id,expected_core_instance:record.core_instance});this.current(g);
  requireValue(result?.request_id===record.id&&typeof result.known==='boolean'&&result.not_found_is_not_proof===true);
  if(!result.known){this.state.textContent='未找到原请求不证明未执行；原记录保留，不会重发。';return;}
  await this.accept(g,record,result);
 }
 async archive(g){
  this.current(g);const record=pendingInput(await this.loadPending());this.current(g);requireValue(record);
  if(!this.confirm('保留本次不确定记录并解除本页阻止？这不撤销设备操作，也不证明进程已停止。'))return;
  await this.archivePending({record,state:'unknown',admitted_revision:null});this.current(g);await this.savePending(null,record.id);this.current(g);requireValue(pendingInput(await this.loadPending())===null);this.pending=null;await this.read(g);
 }
}

export function nknJournal({stored, atomicStored}) {
 return {
  loadPending: () => stored('nkn-control-pending'),
  async savePending(value, expected) {
   const record = pendingInput(value);
   await atomicStored('nkn-control-pending', saved => {
    if ((pendingInput(saved)?.id ?? null) !== expected) throw Error('引擎操作记录已由另一页面更新，请先核对');
    return record;
   });
   if (JSON.stringify(pendingInput(await stored('nkn-control-pending'))) !== JSON.stringify(record)) throw Error('引擎记录未能读回，本次不提交');
  },
  async archivePending(value) {
   const entry = archiveInput(value), id = entry.record.id;
   await atomicStored('nkn-control-receipts', saved => {
    const raw = saved ?? [];
    if (!Array.isArray(raw) || raw.length > 64) throw Error('引擎回执不可用');
    const rows = raw.map(archiveInput);
    const old = rows.find(row => row.record.id === id);
    if (old?.state === 'accepted' && entry.state === 'unknown') throw Error('已确认回执不能覆盖为不确定');
    const next = rows.filter(row => row.record.id !== id);
    if (next.length >= 64) {
     const index = next.findIndex(row => row.state === 'accepted');
     if (index < 0) throw Error('不确定回执已满，请保留并通过维护入口导出');
     next.splice(index, 1);
    }
    return [...next, entry];
   });
   const rows = await stored('nkn-control-receipts');
   if (!Array.isArray(rows) || !rows.some(row => JSON.stringify(row) === JSON.stringify(entry))) throw Error('引擎归档未能读回；原待核对记录保留');
  }
 };
}
