// SPDX-License-Identifier: AGPL-3.0-only
// No passive polling or automatic mutation. Explicit synthetic tests have a
// bounded read-only receipt observation. Credentials stay in password inputs.
class FormError extends Error {}
const uuid=s=>typeof s==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(s);
const generation=n=>Number.isSafeInteger(n)&&n>=0;
const testKind=kind=>kind==='test'||kind==='quick_test';
const retryableRead=error=>error?.coreCode==='busy'||[429,502,503,504].includes(error?.httpStatus);
const accessDenied=error=>error?.coreCode==='denied'||[401,403].includes(error?.httpStatus);
const accessHint='设备拒绝了请求。请确认已使用所有者账号登录，且设备支持短信转发。';
const quickRouteHint='暂未读到可用的投递网络。请检查设备的网络和 DNS，再刷新。';
const serviceCheckHint='转发策略已开启，后台投递服务尚未确认运行。请点「恢复投递服务」重新校验并启动，或在下方历史补发中手动处理失败项。';
async function readDuringPoll(read){
 try{return await read();}catch(error){if(!retryableRead(error))throw error;}
}
const kinds={webhook:'Webhook',bark:'Bark',telegram:'Telegram',dingtalk:'钉钉群机器人',wecom:'企业微信群机器人',feishu:'飞书群机器人',serverchan:'Server酱',pushplus:'PushPlus',gotify:'Gotify',email:'邮件（SMTP TLS）'};
// 聊天类通道：key 是主凭据，chat 复用为可选的加签密钥。可以直接粘贴完整的机器人地址，页面只取其中的凭据。
const chatKinds={dingtalk:{key:'access_token（或粘贴完整 Webhook 地址）',secret:'加签密钥 SEC…（可选）',from:/[?&]access_token=([A-Za-z0-9._-]+)/},wecom:{key:'key（或粘贴完整 Webhook 地址）',from:/[?&]key=([A-Za-z0-9._-]+)/},feishu:{key:'Webhook 末尾的 hook 标识（或粘贴完整地址）',secret:'签名校验密钥（可选）',from:/\/hook\/([A-Za-z0-9._-]+)/},serverchan:{key:'SendKey',from:/\/([A-Za-z0-9._-]+)\.send/},pushplus:{key:'token'},gotify:{key:'应用 token',endpoint:'Gotify 服务地址（HTTPS 根地址）'}};
const tokenText=s=>typeof s==='string'&&/^[A-Za-z0-9._-]{1,128}$/.test(s);
export function chatToken(kind,value){const s=String(value??'').trim(),m=/^https:\/\//.test(s)?chatKinds[kind]?.from?.exec(s):null;return m?m[1]:s;}
const states={queued:'排队中',in_flight:'递送中',confirmed:'已确认',failed:'失败',unknown:'结果不确定，不会自动重发',cancelled:'已取消'};
export const failureHints={
 connect:'未能连接投递目标，请在设备上核对网络、DNS 和目标地址。',
 tls:'未能建立安全连接，请核对目标地址、服务证书和设备时间。',
 invalid_request:'投递请求无效，请核对通道配置和消息格式。',
 denied:'设备或目标拒绝本次投递，请核对投递网络、目标权限和通道凭据。',
 protocol:'投递协议交互未完成，请核对目标接口和服务状态。',
 too_large:'目标响应超过处理限制，请检查通知接口返回的数据大小。',
 unconfirmed:'目标是否收到尚需核对，请检查接收端与转发记录。',
 cancelled:'本次投递流程已取消，请核对服务开关与接收端。',
 deadline:'投递在期限内未获确认，请先核对接收端，再检查设备网络。',
 dingtalk_token:'请核对钉钉通道的机器人令牌是否仍有效。',
 dingtalk_robot:'请确认钉钉机器人仍在群内且已启用。',
 dingtalk_keywords:'请核对钉钉群机器人的关键词设置，以及通知是否包含所需关键词。',
 dingtalk_timestamp:'请核对设备时间是否准确，以及钉钉通道的加签配置。',
 dingtalk_signature:'钉钉签名校验未通过，请核对通道加签密钥和设备时间。',
 dingtalk_ip:'请核对钉钉群机器人的 IP 白名单是否包含设备所用的公网出口。',
 dingtalk_security:'钉钉安全策略拦截，请核对群机器人的关键词、加签或 IP 白名单。',
 dingtalk_rate:'钉钉对机器人限流，请检查通知频率，等待限制解除。',
};
function failureHint({state,failure_reason:reason}){
 return ['failed','unknown','cancelled'].includes(state)&&typeof reason==='string'&&Object.hasOwn(failureHints,reason)?failureHints[reason]:'';
}
const stopped=s=>s?.quick_test_active===false&&s.enabled===false&&s.state==='disabled'&&s.process_state_verified===true;
function requireValue(ok,message='响应无效，请重新读取状态'){if(!ok)throw new FormError(message);}
function text(s,max,empty=true){return typeof s==='string'&&(!empty?s.length>0:true)&&!s.includes('\0')&&new TextEncoder().encode(s).length<=max;}
function https(s,base=false){
 requireValue(text(s,2048,false)&&!/[\s\x00-\x1f\x7f]/.test(s),'请输入有效的 HTTPS 地址');
 let u;try{u=new URL(s);}catch{throw new FormError('请输入有效的 HTTPS 地址');}
 requireValue(u.protocol==='https:'&&!u.username&&!u.password&&!u.hash,'地址须为 HTTPS，且不含用户名、密码或片段');
 if(base)requireValue(u.pathname==='/'&&!u.search,'Bark 服务地址不能含路径或查询参数');
 return s;
}
function minute(value){
 requireValue(typeof value==='string'&&/^[0-9]{2}:[0-9]{2}$/.test(value),'时间须为 HH:MM');
 const [h,m]=value.split(':').map(Number);requireValue(h<24&&m<60,'时间超出范围');return h*60+m;
}
const clock=n=>String(Math.floor(n/60)).padStart(2,'0')+':'+String(n%60).padStart(2,'0');
const callKinds={missed_call:'未接来电',answered_call:'已接来电',rejected_call:'主动拒接',outgoing_call:'主动呼叫'};
const callRule=r=>Object.hasOwn(callKinds,r?.share);
const callNumber=kind=>kind==='outgoing_call'?'所拨号码':'来电号码';
const callsSupported=s=>s?.missed_call_supported===true&&s.rules_revision===2;
const smsTargets=v=>new Set(v.rules.filter(r=>!callRule(r)).flatMap(r=>r.targets));
function ruleRow(r){
 const w=r?.conditions?.time_window;
 return {id:r?.id,targets:r?.targets,callKind:callRule(r)?r.share:null,sender:r?.sender_equals||'',contains:r?.body_contains||'',line:r?.line??'',full:r?.share==='full_text',masked:r?.share==='masked_text',regex:r?.conditions?.body_regex??'',window:!!w,start:w?clock(w.start_minute):'09:00',end:w?clock(w.end_minute):'18:00',offset:String(w?.utc_offset_minutes??480)};
}
const emailFields=['smtp_host','username','password','mail_from','rcpt_to'];
function dns(s){return text(s,253,false)&&s.split('.').every(p=>p.length<=63&&/^[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?$/.test(p))&&!/^[0-9.]+$/.test(s);}
function mailbox(s){if(!text(s,254,false))return false;const parts=s.split('@');return parts.length===2&&parts[0].length<=64&&parts[0].split('.').every(p=>p.length>0&&/^[A-Za-z0-9!#$%&'*+\/=?^_`{|}~-]+$/.test(p))&&dns(parts[1]);}
export function policyInput(targets,rules,enabled,rulesRevision=null,emailRevision=null,allowCalls=false){
 requireValue(emailRevision===null||emailRevision===1,'邮件接口版本不支持，请更新页面');
 requireValue(rulesRevision===null||rulesRevision===2,'规则版本不支持，请更新页面');
 requireValue(typeof enabled==='boolean','开关状态无效');
 requireValue(Array.isArray(targets)&&targets.length<=8&&Array.isArray(rules)&&rules.length<=32,'最多8个目标、32条规则');
 const ids=new Set();
 const selected=targets.map(t=>{
  requireValue(uuid(t.id)&&!ids.has(t.id)&&Object.hasOwn(kinds,t.kind),'目标无效');ids.add(t.id);
  requireValue(t.kind!=='email'||emailRevision===1,'设备尚未启用邮件发送，请保留原配置');
  let destination;
  if(t.copyFrom){requireValue(!t.existing&&uuid(t.copyFrom)&&t.copyFrom!==t.id,'复制来源无效');destination={kind:'copy',source_id:t.copyFrom};}
  else if(t.keep){requireValue(t.existing===true,'新目标需要填写凭据');destination={kind:'keep'};}
  else if(t.kind==='webhook'){
   requireValue(!t.bearer||text(t.bearer,2048,false)&&/^[\x21-\x7e]+$/.test(t.bearer),'Webhook Bearer 格式无效');
   destination={kind:'webhook',url:https(t.endpoint),bearer:t.bearer||null};
  }else if(t.kind==='bark'){
   requireValue(text(t.key,256,false),'请输入 Bark key（最多256字节）');
   destination={kind:'bark',server:https(t.endpoint,true),key:t.key};
  }else if(t.kind==='email'){
   requireValue(dns(t.smtp_host),'请输入 SMTP DNS 主机名');
   requireValue(text(t.username,64,false)&&/^[\x21-\x7e]+$/.test(t.username),'邮件用户名须为1至64个可见 ASCII 字符');
   requireValue(text(t.password,256,false)&&/^[\x20-\x7e]+$/.test(t.password),'邮件密码须为1至256个可打印 ASCII 字符');
   requireValue(mailbox(t.mail_from)&&mailbox(t.rcpt_to),'发件人和唯一收件人须为单个 ASCII 邮箱地址');
   destination={kind:'email',smtp_host:t.smtp_host,port:465,tls:'implicit',username:t.username,password:t.password,mail_from:t.mail_from,rcpt_to:t.rcpt_to};
  }else if(Object.hasOwn(chatKinds,t.kind)){
   const key=chatToken(t.kind,t.key),secret=String(t.chat??'').trim();
   requireValue(tokenText(key),`请输入有效的${kinds[t.kind]}凭据（只含字母、数字、点、横线、下划线，最多128个字符）`);
   requireValue(!secret||chatKinds[t.kind].secret&&tokenText(secret),'加签密钥格式无效');
   destination=t.kind==='dingtalk'?{kind:'dingtalk',access_token:key,secret:secret||null}:t.kind==='wecom'?{kind:'wecom',key}:t.kind==='feishu'?{kind:'feishu',hook:key,secret:secret||null}:t.kind==='serverchan'?{kind:'serverchan',send_key:key}:t.kind==='pushplus'?{kind:'pushplus',token:key}:{kind:'gotify',server:https(t.endpoint,true),token:key};
  }else{
   requireValue(text(t.key,256,false)&&/^[0-9]+:[A-Za-z0-9_-]+$/.test(t.key),'请输入有效的 Telegram bot token');
   requireValue(text(t.chat,128,false),'请输入 Telegram chat ID（最多128字节）');
   destination={kind:'telegram',bot_token:t.key,chat_id:t.chat};
  }
  return {id:t.id,destination};
 });
 const ruleIds=new Set();
 const seenCalls=new Set();
 const matched=rules.map(r=>{
  requireValue(uuid(r.id)&&!ruleIds.has(r.id),'规则无效');ruleIds.add(r.id);
  requireValue(Array.isArray(r.targets)&&r.targets.length>0&&r.targets.length<=8&&new Set(r.targets).size===r.targets.length&&r.targets.every(id=>ids.has(id)),'每条规则至少选择一个现有目标');
  requireValue(text(r.sender,256)&&text(r.contains,256),'发送方和正文条件各最多256字节');
  const line=r.line===''||r.line===null?null:Number(r.line);
  requireValue(line===null||generation(line)&&line>0,'SIM 代次须为正整数，留空表示不限');
  const regex=r.regex??'';requireValue(text(regex,256),'正则条件最多256个UTF-8字节');
  if(r.callKind){
   requireValue(allowCalls===true&&rulesRevision===2&&Object.hasOwn(callKinds,r.callKind)&&!seenCalls.has(r.callKind),'设备不支持通话通知或规则重复，请刷新配置');
   requireValue(!r.sender&&!r.contains&&line===null&&!regex&&!r.window&&!r.full&&!r.masked,'通话通知不能使用短信条件');
   seenCalls.add(r.callKind);
   return {id:r.id,targets:r.targets.slice(),sender_equals:null,body_contains:null,line:null,share:r.callKind};
  }
  requireValue(!(r.full&&r.masked),'请只选择一种正文模式');
  let time_window=null;
  if(r.window){
   const start_minute=minute(r.start),end_minute=minute(r.end);
   requireValue(typeof r.offset==='string'&&/^-?[0-9]{1,3}$/.test(r.offset),'UTC偏移须为分钟整数');
   const utc_offset_minutes=Number(r.offset);requireValue(start_minute!==end_minute&&utc_offset_minutes>=-840&&utc_offset_minutes<=840,'起止不能相同，UTC偏移须在-840到840分钟内');
   time_window={start_minute,end_minute,utc_offset_minutes};
  }
  requireValue(!regex&&!time_window&&!r.masked||rulesRevision===2,'设备尚不支持新版规则，请保持原配置并升级');
  return {id:r.id,targets:r.targets.slice(),sender_equals:r.sender||null,body_contains:r.contains||null,line,share:r.full?'full_text':r.masked?'masked_text':'notice',...(regex||time_window?{conditions:{body_regex:regex||null,time_window}}:{})};
 });
 requireValue(!enabled||selected.length>0&&matched.length>0,'请先保存至少一个目标和一条规则');
 return {enabled:enabled===true,targets:selected,rules:matched,...(rulesRevision===2?{rules_revision:2}:{})};
}
export function pendingInput(value){
 if(value===null||value===undefined)return null;
 requireValue(value&&value.format===1&&uuid(value.id)&&['configure','enable','disable','test','quick_test'].includes(value.kind)&&generation(value.expected_generation)&&Object.keys(value).every(k=>['format','id','kind','expected_generation','target_id'].includes(k))&&(testKind(value.kind)?value.expected_generation>0&&uuid(value.target_id):!Object.hasOwn(value,'target_id')),'本机保存回执损坏，请保留记录并使用维护入口核对');
 return {format:1,id:value.id,kind:value.kind,expected_generation:value.expected_generation,...(testKind(value.kind)?{target_id:value.target_id}:{})};
}
export function processText(s){
 if(s?.quick_test_active===true)return '合成测试进行中；真实短信转发保持关闭';
 if(s?.process_state_verified===true&&s.enabled===false&&s.state==='disabled')return '转发进程已关闭';
 if(s?.process_state_verified===true&&s.enabled===true&&s.state==='running')return '转发服务运行中';
 if(s?.enabled===false)return '开关意图为关闭，进程尚未确认';
 if(s?.enabled===true)return '开关意图为开启，服务尚未确认';
 return '尚未读取转发状态';
}
// Attempts and waiting time come from the device clock. This never triggers one.
export function recoveryText(s){
 const r=s?.recovery;
 if(!r||s.enabled!==true||!generation(r.attempts))return '';
 const tried=r.attempts>0?'已尝试自动恢复 '+r.attempts+' 次':'';
 if(r.observing===true)return tried&&tried+'，正在观察服务是否稳定';
 const wait=r.next_attempt_seconds;
 if(!generation(wait))return tried;
 const next=wait===0?'有待发消息且线路就绪时自动恢复':wait<60?'约 '+wait+' 秒后自动恢复':'约 '+Math.ceil(wait/60)+' 分钟后自动恢复';
 return tried?tried+'，'+next:next;
}
function viewInput(v,s){
 requireValue(v&&v.generation===s.generation&&v.enabled===s.enabled&&Array.isArray(v.targets)&&v.targets.length<=8&&Array.isArray(v.rules)&&v.rules.length<=32,'配置已变化或响应无效，请重新读取');
 const ids=new Set();
 for(const t of v.targets){requireValue(uuid(t.id)&&!ids.has(t.id)&&Object.hasOwn(kinds,t.kind)&&t.credentials_redacted===true&&Object.keys(t).every(k=>['id','kind','credentials_redacted'].includes(k)));ids.add(t.id);}
 const ruleIds=new Set();
 for(const r of v.rules){requireValue(uuid(r.id)&&!ruleIds.has(r.id)&&Array.isArray(r.targets)&&r.targets.length>0&&r.targets.length<=8&&r.targets.every(id=>ids.has(id))&&new Set(r.targets).size===r.targets.length&&text(r.sender_equals??'',256)&&text(r.body_contains??'',256)&&Object.keys(r).every(k=>['id','targets','sender_equals','body_contains','line','share','conditions'].includes(k)));ruleIds.add(r.id);
  if(callRule(r))requireValue(r.sender_equals==null&&r.body_contains==null&&r.line==null&&r.conditions==null);
  if(r.conditions!==null&&r.conditions!==undefined){
   const c=r.conditions;requireValue(c&&typeof c==='object'&&!Array.isArray(c)&&Object.keys(c).every(k=>['body_regex','time_window'].includes(k))&&(c.body_regex!==null&&c.body_regex!==undefined||c.time_window!==null&&c.time_window!==undefined));
   if(c.body_regex!==null&&c.body_regex!==undefined)requireValue(text(c.body_regex,256,false));
   if(c.time_window!==null&&c.time_window!==undefined){const w=c.time_window;requireValue(w&&typeof w==='object'&&!Array.isArray(w)&&Object.keys(w).every(k=>['start_minute','end_minute','utc_offset_minutes'].includes(k))&&generation(w.start_minute)&&w.start_minute<1440&&generation(w.end_minute)&&w.end_minute<1440&&w.start_minute!==w.end_minute&&Number.isSafeInteger(w.utc_offset_minutes)&&Math.abs(w.utc_offset_minutes)<=840);}
  }
 }
 // Reuse production input limits without requesting any retained secret.
 policyInput(v.targets.map(t=>({id:t.id,kind:t.kind,existing:true,keep:true})),v.rules.map(ruleRow),v.enabled,s.rules_revision??null,s.email_revision??null,callsSupported(s));
 for(const r of v.rules)requireValue(callRule(r)||['notice','masked_text','full_text'].includes(r.share));
 return v;
}
export class ForwardingPanel {
 constructor({document,request,getToken,confirm,loadPending,savePending,archivePending,crypto=globalThis.crypto,delay=()=>new Promise(resolve=>setTimeout(resolve,1000))}){
  Object.assign(this,{doc:document,request,getToken,confirm,loadPending,savePending,archivePending,crypto,delay});
  this.epoch=0;
  this.secretInputs=new Set();
  for(const [id,fn] of [
   ['forwarding-refresh',g=>this.read(g)],['forwarding-toggle',g=>this.toggle(g)],
   ['forwarding-query',g=>this.query(g)],['forwarding-archive',g=>this.archiveUnknown(g)],
   ['forwarding-receipts-refresh',g=>this.read(g)],['forwarding-receipts-more',g=>this.receipts(g,false)],
  ])this.$(id).onclick=()=>this.action(fn);
  const recoverBtn=this.$('forwarding-recover');
  if(recoverBtn)recoverBtn.onclick=()=>this.action(g=>this.recover(g));
  this.pages=['records','channels','rules','settings'];
  for(const page of this.pages)this.$('fw-nav-'+page).onclick=()=>this.select(page);
  for(const id of ['fw-record-filter','fw-log-kind','fw-log-target'])this.$(id).onchange=()=>this.action(g=>this.receipts(g,true));
  this.$('fw-log-reset').onclick=()=>{this.resetLogFilter();return this.action(g=>this.receipts(g,true));};
  this.$('fw-log-clear').onclick=()=>this.action(g=>this.clearLog(g));

  this.$('forwarding-add-target').onclick=()=>this.edit('channel');
  this.$('forwarding-add-rule').onclick=()=>this.edit('rule');
  this.callRows=Object.entries(callKinds).map(([kind,label])=>this.callRow(kind,label));
  this.$('fw-rule-channel').onclick=()=>this.select('channels');
  this.$('fw-next').onclick=()=>this.select(this.nextPage);
  this.$('fw-dialog-form').onsubmit=event=>{event.preventDefault();return this.action(g=>this.save(g));};
  this.$('fw-dialog-remove').onclick=()=>this.action(g=>this.openReceipt?this.clearLog(g,this.openReceipt):this.remove(g));
  this.$('fw-dialog-close').onclick=this.$('fw-dialog-cancel').onclick=()=>this.closeEditor();
  this.$('fw-dialog').oncancel=event=>{event.preventDefault();if(!this.busy)this.closeEditor();};
  this.reset();
 }
 $(id){return this.doc.getElementById(id);}
 current(g){if(g!==this.epoch||!this.getToken())throw new FormError('会话已变化，请重新读取');}
 clearSecrets(){for(const input of this.secretInputs)input.value='';}
 suspend(){this.reset();}
 reset(){
  this.epoch++;this.busy=false;this.pending=null;
  this.resetLogFilter();
  this.closeEditor(false);this.message('');this.select('records',false);
  this.clearView();
 }
 resetReceipts(){
  this.cursor=null;this.more=false;this.receiptsLoaded=false;this.receiptRows=[];this.logSnapshot=null;
 }
 clearView(){
  this.ready=false;this.sample=null;this.view=null;
  this.resetReceipts();this.render();
 }
 message(text,logNotice=false){this.$('forwarding-state').textContent=text;this.logNotice=logNotice;}
 get blocked(){return this.busy||!this.ready||!!this.pending||this.sample?.quick_test_active===true;}
 get quickTestReady(){
  return this.sample?.service_management_api===true&&this.sample.quick_test_api===true&&this.sample.enabled===false&&this.sample.process_state_verified===true&&this.sample.state==='disabled'&&this.sample.quick_test_route_ready!==false;
 }
 get testReady(){
  return this.quickTestReady||this.sample?.service_management_api===true&&this.sample.synthetic_test_api===true&&this.sample.enabled===true&&
   this.sample.process_state_verified===true&&this.sample.state==='running'&&this.sample.delivery_api===true;
 }
 select(page,load=true){
  this.page=page;
  for(const key of this.pages){
   this.$('fw-page-'+key).hidden=page!==key;
   const nav=this.$('fw-nav-'+key);
   if(page===key)nav.setAttribute('aria-current','page');
   else nav.removeAttribute('aria-current');
  }
  if(load&&page==='records'&&this.ready&&!this.receiptsLoaded)void this.action(g=>this.receipts(g,true));
 }
 enter(){
  if(this.getToken()&&!this.view)return this.action(g=>this.read(g));
 }
 update(){
  const blocked=this.blocked,targets=this.view?.targets?.length??0,rules=this.view?.rules?.length??0;
  this.$('forwarding-toggle').disabled=blocked||this.sample?.service_management_api!==true||(!this.sample?.enabled&&(!targets||!rules));
  this.$('forwarding-toggle').textContent=this.sample?.enabled?'关闭转发':'开启转发';
  const supported=callsSupported(this.sample);
  const shares=new Set(this.view?.rules.map(r=>r.share));
  const sms=['notice','masked_text','full_text'].filter(key=>shares.has(key))
    .map(key=>({notice:'短信通知',masked_text:'脱敏短信',full_text:'短信全文'})[key]);
  const callLabels=Object.keys(callKinds).filter(key=>shares.has(key)).map(key=>callKinds[key]);
  const scope=[...sms,...callLabels].join('、');
  const summary=this.$('fw-scope');
  summary.hidden=!scope;
  summary.textContent=scope?'规则范围 · '+scope:'';
  this.$('fw-toggle-hint').textContent=!this.view?'请先读取转发配置。':this.sample.service_management_api!==true?'设备未提供投递服务，无法操作总开关。':
   !targets?'先添加发送通道。':!rules?(supported?'请添加短信规则或设置通话通知。':'请添加短信规则。'):(this.sample.enabled?'按规则处理':'开启后按规则处理')+scope+'。';
  const badge=this.$('forwarding-status-badge');
  const running=this.sample?.state==='running'&&this.sample.enabled===true&&this.sample.process_state_verified===true;
  badge.textContent=!this.sample?'未读取':this.sample.quick_test_active?'正在测试':running?'转发已开启':this.sample.process_state_verified&&this.sample.state==='disabled'?'转发已关闭':this.sample.enabled===false?'转发策略已关闭':'等待投递服务';
  badge.className='fw-status'+(running?' is-on':'');
  const recoverBtn=this.$('forwarding-recover');
  if(recoverBtn){
   const canRecover=this.sample?.enabled===true&&this.sample.service_management_api===true&&!running;
   recoverBtn.hidden=!canRecover;
   recoverBtn.disabled=blocked||!canRecover;
  }
  const policyEl=this.$('fw-policy-state'),serviceEl=this.$('fw-service-state'),queueEl=this.$('fw-queue-state'),failureEl=this.$('fw-last-failure');
  if(policyEl)policyEl.textContent=!this.sample?'未读取':this.sample.enabled?'已开启':'已关闭';
  if(serviceEl)serviceEl.textContent=processText(this.sample);
  const recoveryEl=this.$('fw-recovery-state');
  if(recoveryEl)recoveryEl.textContent=!this.sample?'未读取':[
   this.sampledAt?'核对于 '+this.sampledAt.toLocaleTimeString('zh-CN',{hour12:false}):'',recoveryText(this.sample)].filter(Boolean).join(' · ')||'—';
  if(queueEl){
   if(!this.sample)queueEl.textContent='—';
   else queueEl.textContent=['queued','in_flight','unknown','failed'].map((key,i)=>{
    const n=this.sample[key];
    return ['待发','递送中','结果不明','失败'][i]+' '+(generation(n)?n:'—');
   }).join(' · ');
  }
  if(failureEl){
   const reason=this.sample?.last_failure_reason;
   failureEl.setAttribute('data-attention',String(reason!=null||this.sample?.failed>0||this.sample?.unknown>0));
   failureEl.textContent=!this.sample?'未读取':typeof reason==='string'&&Object.hasOwn(failureHints,reason)
    ?failureHints[reason]:reason!=null||this.sample.failed>0||this.sample.unknown>0?'原因未报告'
    :this.sample.failed===0&&this.sample.unknown===0?'无':'—';
  }
  this.$('fw-calls').hidden=!supported;
  for(const {kind,filter,toggle,hint,edit} of this.callRows){
   const rule=this.view?.rules.find(r=>r.share===kind),full=!rule&&rules>=32;
   filter.hidden=filter.disabled=!supported;
   toggle.setAttribute('aria-checked',String(!!rule));
   toggle.textContent=rule?'已选':'关闭';
   toggle.disabled=blocked||!supported||full||!targets;
   hint.textContent=full?'规则已满，请先删除一条规则。':!rule?'未选择通道':
    (!this.sample.enabled?'总开关已关闭 · ':!running?'等待投递服务 · ':'')+rule.targets.map(id=>this.channelName(id)).join('、');
   edit.disabled=blocked||!supported||full;
   edit.textContent=!targets?'去添加通道':rule?'修改通道':'选择通道';
  }
  this.$('forwarding-add-target').disabled=blocked||targets>=8;
  this.$('forwarding-add-rule').disabled=blocked||!targets||rules>=32;
  this.$('fw-rule-channel').hidden=targets>0||!this.ready;
  this.$('fw-rule-hint').textContent=!targets?'先添加发送通道，再为它设置转发规则。':'选择哪些短信需要转发，以及发送到哪些通道。';
  this.$('fw-recovery').hidden=!this.pending;
  this.$('forwarding-query').disabled=this.busy||!this.pending;
  this.$('forwarding-archive').disabled=this.busy||!this.pending;
  this.$('forwarding-pending').textContent=this.pending?'上次请求结果待核对。查询回执不会重复提交。':'';
  for(const id of ['forwarding-refresh','forwarding-receipts-refresh'])this.$(id).disabled=this.busy||!this.getToken();
  this.$('forwarding-receipts-more').disabled=this.busy||!this.more;
  this.$('forwarding-receipts-more').hidden=!this.more;
  this.$('forwarding-save').disabled=blocked||!this.draft;
  this.$('fw-dialog-remove').disabled=blocked||!!this.openReceipt&&!this.canClearLog(this.openReceipt);
  const filtered=Object.keys(this.logFilter()).length>0;
  this.$('fw-log-clear').textContent=filtered?'清空筛选结果':'清空记录';
  this.$('fw-log-clear').disabled=blocked||!this.canClearLog();
  this.$('fw-log-reset').hidden=!filtered;
  for(const id of ['fw-record-filter','fw-log-kind','fw-log-target','fw-log-reset'])this.$(id).disabled=this.busy||!this.getToken()||!this.view;
  for(const id of ['fw-dialog-close','fw-dialog-cancel'])this.$(id).disabled=this.busy;
  for(const {button,test} of this.rowActions??[])button.disabled=blocked||(test&&!this.testReady);
  this.renderReceiptEmpty();
 }
 async action(fn){
  if(this.busy)return;
  const g=this.epoch,records=this.page==='records';this.busy=true;this.update();
  try{await fn(g);}
  catch(error){
   if(g===this.epoch){
    if(this.pending)this.closeEditor();
    const denied=accessDenied(error);
    if(denied&&!this.draft){if(this.openReceipt)this.closeEditor();this.resetLogFilter();this.clearView();}
    const message=error instanceof FormError?error.message:
     denied?accessHint+(this.pending?'回执已保留，请稍后核对。':''):
     this.pending?'上次请求还需核对，记录已保留。请点「核对上次请求」。':'转发操作暂未确认，请先刷新状态。';
    if(this.draft||this.openReceipt){const issue=this.$('fw-dialog-error');issue.textContent=message;issue.hidden=false;}
    else this.message(message,records&&!!this.view&&!this.pending);
   }
  }finally{if(g===this.epoch){this.busy=false;this.update();}}
 }
 status(s){requireValue(s&&s.available===true&&s.configuration_api===true&&generation(s.generation)&&typeof s.enabled==='boolean'&&typeof s.process_state_verified==='boolean'&&(s.owner_session_management===undefined||typeof s.owner_session_management==='boolean'));this.sampledAt=s.process_state_verified?new Date():null;return s;}
 manageable(s){return (s.service_management_api===true||s.enabled===false)&&s.retained_credentials_api===true&&s.request_receipt_api===true;}
 async observe(g,command){
  this.current(g);
  try{return await this.request(command);}catch(error){
   if(!retryableRead(error))throw error;
   this.current(g);await this.delay();this.current(g);
   return this.request(command);
  }
 }
 async load(g,readPending=false){
  requireValue(!!this.getToken(),'请先使用所有者浏览器登录');
  const target=this.$('fw-log-target').value;
  this.clearView();
  if(readPending){
   const pending=pendingInput(await this.loadPending());this.current(g);this.pending=pending;
  }
  const s=this.status(await this.observe(g,{op:'forwarding_status'}));this.current(g);
  const v=viewInput(await this.observe(g,{op:'forwarding_rules'}),s);this.current(g);
  if(!callsSupported(s)&&Object.hasOwn(callKinds,this.$('fw-log-kind').value))this.$('fw-log-kind').value='all';
  this.sample=s;this.view=v;this.ready=this.manageable(s);this.render();
  if(v.targets.some(t=>t.id===target))this.$('fw-log-target').value=target;
  return s;
 }
 async read(g){
  this.current(g);
  const filter=this.logFilter();
  await this.load(g,true);
  this.message(!this.ready?'当前设备尚未启用完整的转发管理。':
   this.sample.service_management_api!==true?'可保存通道和规则。设备当前未提供投递服务。':
   this.sample.quick_test_route_ready===false?quickRouteHint:
   this.sample.enabled===true&&!(this.sample.state==='running'&&this.sample.process_state_verified===true)?serviceCheckHint:'');
  if(this.pending&&this.ready)await this.query(g);
  if(this.page==='records'){
   // Never silently widen the log and its deletion boundary when a target
   // disappeared or the refreshed service no longer supports a call filter.
   requireValue(this.sameLogFilter(filter),'可用筛选项已变化，请核对筛选范围后刷新记录。');
   await this.receipts(g,true);
  }
 }
 refresh(){
  if(this.draft||this.openReceipt||this.pending||!this.getToken())return;
  return this.action(g=>this.read(g));
 }
 element(tag,text){const e=this.doc.createElement(tag);if(text!==undefined)e.textContent=text;return e;}
 label(text,input,cls=''){const label=this.element('label',text);if(cls)label.className=cls;label.append(input);return label;}
 button(text,fn,cls=''){
  const button=this.element('button',text);button.type='button';button.className=cls;button.onclick=fn;return button;
 }
 options(entries,value){
  const select=this.element('select');
  for(const [key,label] of entries){const option=this.element('option',label);option.value=key;select.append(option);}
  select.value=value;
  return select;
 }
 callRow(kind,label){
  const filter=this.element('option',label);filter.value=kind;this.$('fw-log-kind').append(filter);
  const row=this.element('div'),hint=this.element('small');row.className='fw-call-option';
  const current=()=>this.view?.rules.find(r=>r.share===kind);
  const edit=this.button('选择通道',()=>{
   if(this.blocked||!callsSupported(this.sample))return;
   if(!this.view.targets.length){this.select('channels');return;}
   this.edit(kind,current(),edit);
  });
  edit.setAttribute('aria-label',label+'通知通道');
  const toggle=this.button('关闭',()=>{
   if(toggle.disabled)return;
   const rule=current();
   if(!rule){this.edit(kind,null,toggle);return;}
   return this.action(g=>this.remove(g,{kind,row:rule,existing:true}));
  });
  toggle.setAttribute('role','switch');toggle.setAttribute('aria-label',label+'通知');
  row.append(this.element('strong',label),toggle,hint,edit);
  this.$('fw-call-choices').append(row);
  return {kind,filter,toggle,hint,edit};
 }
 channelName(id){
  const channel=this.view?.targets.find(t=>t.id===id);
  if(!channel)return '通道 '+id.slice(-8);
  const count=this.view.targets.filter(t=>t.kind===channel.kind).length;
  return kinds[channel.kind]+(count>1?' · '+id.slice(-8):'');
 }
 target(t=null){
  return {id:t?.id||this.crypto.randomUUID(),existing:!!t,kind:t?.kind||'webhook',keep:!!t};
 }
 rule(r=null){return {...ruleRow(r),id:r?.id||this.crypto.randomUUID(),targets:r?.targets.slice()||(this.view.targets.length===1?[this.view.targets[0].id]:[])};}
 shareLabel(r){return {notice:'仅发送通知',masked_text:'发送脱敏正文',full_text:'发送完整正文'}[r.share];}
 ruleTitle(r){
  const conditions=[];
  if(r.sender_equals)conditions.push('发送方等于 '+r.sender_equals);
  if(r.body_contains)conditions.push('正文包含 '+r.body_contains);
  if(r.conditions?.body_regex)conditions.push('正文匹配正则');
  if(r.line)conditions.push('SIM 代次 '+r.line);
  if(r.conditions?.time_window)conditions.push('指定时间段');
  return conditions.join(' · ')||'所有新短信';
 }
 listRow(mark,title,subtitle){
  const row=this.element('li');row.className='fw-row';
  const icon=this.element('span',mark);icon.className='fw-row-icon';icon.setAttribute('aria-hidden','true');
  const body=this.element('div');body.className='fw-row-body';body.append(this.element('strong',title),this.element('small',subtitle));
  const actions=this.element('div');actions.className='fw-actions';
  row.append(icon,body,actions);return {row,actions};
 }
 render(){
  const channels=this.view?.targets??[],rules=this.view?.rules??[];
  if(this.view){
   const select=this.$('fw-log-target'),previous=select.value;
   const options=[['all','全部通道'],...channels.map(target=>[target.id,this.channelName(target.id)])];
   select.replaceChildren(...options.map(([value,label])=>{const option=this.element('option',label);option.value=value;return option;}));
   select.value=options.some(([value])=>value===previous)?previous:'all';
  }else if(!this.sample){
   const all=this.element('option','全部通道');all.value='all';
   this.$('fw-log-target').replaceChildren(all);
  }
  this.rowActions=[];
  const pressed=(text,fn,test=false)=>{
   const button=this.button(text,fn);this.rowActions.push({button,test});return button;
  };
  this.$('forwarding-targets').replaceChildren(...channels.map(t=>{
   const count=rules.filter(r=>r.targets.includes(t.id)).length;
   const {row,actions}=this.listRow(kinds[t.kind].slice(0,1),this.channelName(t.id),count?`关联 ${count} 条规则`:'尚未关联规则');
   const test=pressed('测试',()=>this.action(g=>this.test(g,t.id)),true);
   test.title=this.testReady?'发送一条合成测试通知':
    this.sample?.quick_test_route_ready===false?quickRouteHint:
    this.sample?.enabled&&this.sample.state!=='running'?serviceCheckHint:'请先刷新转发配置。';
   actions.append(test,pressed('编辑',event=>this.edit('channel',t,event.currentTarget)),
    pressed('复制',event=>this.edit('channel',t,event.currentTarget,true)));return row;
  }));
  this.$('forwarding-rules').replaceChildren(...rules.map(r=>{
   if(callRule(r)){
    const {row,actions}=this.listRow('电',callKinds[r.share]+'通知',r.targets.map(id=>this.channelName(id)).join('、')+' · '+callNumber(r.share)+'和时间');
    actions.append(pressed('管理通知',event=>this.edit(r.share,r,event.currentTarget)));return row;
   }
   const {row,actions}=this.listRow('规',this.ruleTitle(r),r.targets.map(id=>this.channelName(id)).join('、')+' · '+this.shareLabel(r));
   actions.append(pressed('编辑',event=>this.edit('rule',r,event.currentTarget)),
    pressed('复制',event=>this.edit('rule',r,event.currentTarget,true)));return row;
  }));
  if(this.sample?.restore_rules_available===true && this.sample.enabled===false && this.view){
   this.$('forwarding-rules').append(pressed('恢复备份规则',()=>this.action(async g=>{
    if(!this.confirm('用本机维护快照替换现有转发规则？通道凭据保持不变，总开关保持关闭。'))return;
    await this.mutate(g,'configure',{op:'forwarding_configure',policy:{restore_snapshot:true}},'规则已恢复，请检查规则后手动开启转发。');
   })));
  }
  for(const [key,rows] of [['target',channels],['rule',rules]]){
   this.$('forwarding-'+key+'-count').textContent=this.view?String(rows.length):'';
   this.$('forwarding-'+key+'-empty').hidden=!this.view||rows.length>0;
  }
  this.renderReceipts();this.update();
 }
 edit(kind,item=null,trigger=null,copy=false){
  if(this.blocked||((!item||copy)&&this.$(kind==='channel'?'forwarding-add-target':'forwarding-add-rule').disabled))return;
  if(kind==='rule'&&callRule(item))return;
  const isCall=Object.hasOwn(callKinds,kind);
  if(isCall&&(copy||!callsSupported(this.sample)||!this.view.targets.length||(item??null)!==(this.view.rules.find(r=>r.share===kind)??null)))return;
  const row=kind==='channel'?this.target(copy?null:item):this.rule(item);
  if(isCall)row.callKind=kind;
  if(copy){
   row.id=this.crypto.randomUUID();
   if(kind==='channel'){row.kind=item.kind;row.copyFrom=item.id;}
  }
  this.draft={kind,row,existing:!!item&&!copy};
  this.lastTrigger=trigger??this.$(kind==='channel'?'forwarding-add-target':'forwarding-add-rule');
  this.$('fw-dialog-title').textContent=isCall?callKinds[kind]+'通知':(copy?'复制':item?'编辑':'添加')+(kind==='channel'?'发送通道':'转发规则');
  this.$('fw-dialog-error').hidden=true;
  this.$('fw-dialog-remove').hidden=!item||copy;
  this.$('fw-dialog-remove').textContent=isCall?'关闭通知':'删除';
  this.$('forwarding-save').hidden=false;this.$('fw-dialog-cancel').textContent='取消';
  if(kind==='channel')this.channelFields();else this.ruleFields();
  this.update();this.$('fw-dialog').showModal();
 }
 closeEditor(restore=true){
  const trigger=this.lastTrigger;this.lastTrigger=null;
  this.clearSecrets();this.secretInputs.clear();this.draft=null;this.openReceipt=null;
  this.$('fw-dialog-body').replaceChildren();
  const issue=this.$('fw-dialog-error');issue.textContent='';issue.hidden=true;
  if(this.$('fw-dialog').open)this.$('fw-dialog').close();
  if(restore)trigger?.focus?.();
 }
 field(row,name,label,{secret=false,max=256,placeholder='',mode=''}={}){
  const input=this.element('input');input.type=secret?'password':'text';input.autocomplete=secret?'new-password':'off';
  input.maxLength=max;input.placeholder=placeholder;if(mode)input.inputMode=mode;
  if(secret){this.secretInputs.add(input);row[name+'Input']=input;}
  else{input.value=row[name]??'';input.oninput=()=>{row[name]=input.value;};}
  return this.label(label,input);
 }
 channelFields(){
  const t=this.draft.row;
  this.clearSecrets();this.secretInputs.clear();
  for(const name of ['endpoint','bearer','key','chat',...emailFields])delete t[name+'Input'];
  const body=this.$('fw-dialog-body');body.replaceChildren();
  const kind=this.options(Object.entries(kinds).filter(([key])=>key!=='email'||this.sample.email_revision===1),t.kind);
  kind.disabled=t.keep||!!t.copyFrom;
  kind.onchange=()=>{t.kind=kind.value;this.channelFields();body.firstElementChild?.querySelector('select')?.focus();};
  body.append(this.label('通道类型',kind));
  if(t.existing){
   const replace=this.element('input');replace.type='checkbox';replace.checked=!t.keep;
   replace.onchange=()=>{t.keep=!replace.checked;this.channelFields();body.querySelector('input[type=checkbox]')?.focus();};
   const label=this.label('更换地址或凭据',replace,'fw-check');label.prepend(replace);body.append(label);
  }
  if(t.copyFrom){
   body.append(this.element('p','将沿用 '+this.channelName(t.copyFrom)+' 的地址和凭据。'));
   body.append(this.button('填写新的地址和凭据',()=>{t.copyFrom=null;this.channelFields();}));
   return;
  }
  if(t.keep){body.append(this.element('p','设备已保存此通道的凭据。'));return;}
  const secret=(name,label,max=256,placeholder='')=>this.field(t,name,label,{secret:true,max,placeholder});
  if(t.kind==='email'){
   for(const [name,label,max] of [['smtp_host','SMTP 服务器',253],['username','用户名',64],['password','密码或应用专用密码',256],['mail_from','发件地址',254],['rcpt_to','收件地址',254]])body.append(secret(name,label,max));
   body.append(this.element('p','使用 TLS，端口 465。记录中的“已确认”表示邮件服务器已接受。'));
  }else if(Object.hasOwn(chatKinds,t.kind)){
   const c=chatKinds[t.kind];if(c.endpoint)body.append(secret('endpoint',c.endpoint,2048));
   body.append(secret('key',c.key,2048));if(c.secret)body.append(secret('chat',c.secret,128));
   if(['dingtalk','wecom','feishu'].includes(t.kind))body.append(this.element('p','如果机器人设有关键词，请添加 RustSimHub。'));
  }else if(t.kind==='webhook'){
   body.append(secret('endpoint','Webhook HTTPS 地址',2048,'https://'),secret('bearer','Bearer 令牌（选填）',2048));
  }else if(t.kind==='bark'){
   body.append(secret('endpoint','Bark 服务地址',2048,'https://api.day.app/'),secret('key','设备 Key'));
  }else{
   body.append(secret('key','机器人 Token'),secret('chat','接收方 Chat ID',128));
  }
 }
 ruleFields(){
  const r=this.draft.row,body=this.$('fw-dialog-body');
  const group=this.element('fieldset');group.className='fw-channel-choices';group.append(this.element('legend','发送通道'));
  for(const t of this.view.targets){
   const box=this.element('input');box.type='checkbox';box.checked=r.targets.includes(t.id);
   box.onchange=()=>{r.targets=box.checked?[...r.targets,t.id]:r.targets.filter(id=>id!==t.id);};
   const label=this.label(this.channelName(t.id),box,'fw-check');label.prepend(box);group.append(label);
  }
  if(r.callKind){
   body.replaceChildren(this.element('p','仅通知新发生的'+callKinds[r.callKind]+'。所选通道将收到'+callNumber(r.callKind)+'和时间。'),group);
   if(!this.sample.enabled)body.append(this.element('p','总开关已关闭。保存后需开启转发才会发送。'));
   return;
  }
  const extended=this.sample.rules_revision===2;
  const share=this.options([['notice','仅发送通知'],...(extended?[['masked_text','发送脱敏正文']]:[]),['full_text','发送完整正文和发送方']],r.full?'full_text':r.masked?'masked_text':'notice');
  share.onchange=()=>{r.full=share.value==='full_text';r.masked=share.value==='masked_text';};
  const match=this.element('div');match.className='fw-match';
  match.append(this.field(r,'sender','发送方等于',{placeholder:'不限发送方'}),this.field(r,'contains','短信正文包含',{placeholder:'不限关键词'}));
  const advanced=this.element('details');advanced.open=!!(r.regex||r.window||r.line);
  advanced.append(this.element('summary','高级筛选'),this.field(r,'line','SIM 代次',{max:16,placeholder:'不限 SIM 代次',mode:'numeric'}));
  if(extended){
   const timed=this.element('input');timed.type='checkbox';timed.checked=r.window;
   const times=this.element('div');times.className='fw-times';times.hidden=!r.window;
   timed.onchange=()=>{r.window=timed.checked;times.hidden=!r.window;};
   const label=this.label('限定短信时间段',timed,'fw-check');label.prepend(timed);
   times.append(this.field(r,'start','开始 HH:MM',{max:5}),this.field(r,'end','结束 HH:MM',{max:5}),this.field(r,'offset','UTC 偏移分钟',{max:4}));
   advanced.append(this.field(r,'regex','正文正则',{placeholder:'可留空'}),label,times);
  }
  body.replaceChildren(group,this.label('转发内容',share),match,this.element('p','填写的条件需同时满足。条件全部留空时匹配所有新短信。'),advanced);
 }
 payload(t){
  return {...t,...Object.fromEntries(['endpoint','bearer','key','chat',...emailFields].map(name=>[name,t[name+'Input']?.value??'']))};
 }
 async save(g){
  this.current(g);
  requireValue(this.ready&&!this.pending&&this.draft,'请先读取配置并核对上次请求');
  const {row,kind,existing}=this.draft;
  if(kind==='channel'&&row.keep){this.closeEditor();return;}
  const targets=this.view.targets.map(t=>t.id===row.id&&kind==='channel'?this.payload(row):this.target(t));
  const rules=this.view.rules.map(r=>r.id===row.id&&kind!=='channel'?row:this.rule(r));
  if(!existing){if(kind==='channel')targets.push(this.payload(row));else rules.push(row);}
  const policy=this.policy(targets,rules);
  if(kind==='rule'&&row.full&&!this.confirm('允许这条规则向所选通道发送完整短信正文和发送方？'))return;
  if(row.callKind&&!this.confirm('允许将「'+callKinds[kind]+'」的'+callNumber(kind)+'和时间发送到 '+row.targets.map(id=>this.channelName(id)).join('、')+' 吗？'))return;
  const linked=this.view.rules.some(r=>callRule(r)&&r.targets.includes(row.id));
  if(kind==='channel'&&existing&&!row.keep&&(policy.enabled||linked)&&!this.confirm('替换发送通道？'+(linked?'关联的通话号码和时间，以及匹配的短信，将发送到新地址。':'符合规则的短信将发送到新地址。')))return;
  await this.mutate(g,'configure',{op:'forwarding_configure',policy},kind==='channel'?'通道已保存。':row.callKind?callKinds[kind]+(policy.enabled?'通知已保存。':'通知已保存，请开启转发总开关。'):'规则已保存。');
 }
 async remove(g,draft=this.draft){
  this.current(g);requireValue(this.ready&&!this.pending&&draft?.existing,'请先读取配置并核对上次请求');
  const {kind,row}=draft;const channel=kind==='channel',isCall=Object.hasOwn(callKinds,kind);
  const uses=this.view.rules.filter(r=>r.targets.includes(row.id)).length;
  requireValue(!channel||uses===0,`此通道关联 ${uses} 条规则。请先编辑这些规则，取消关联。`);
  const targets=this.view.targets.filter(t=>!channel||t.id!==row.id).map(t=>this.target(t));
  const rules=this.view.rules.filter(r=>channel||r.id!==row.id).map(r=>this.rule(r));
  const last=this.sample.enabled&&!rules.length;
  requireValue(!last||isCall,'请先关闭转发，再删除最后一条规则。');
  const question=isCall?'关闭'+callKinds[kind]+'通知？'+(last?'这是最后一条规则，转发总开关也会关闭。':'其他规则将保留。'):channel?'删除这个发送通道？':'删除这条转发规则？';
  if(!this.confirm(question))return;
  const policy=this.policy(targets,rules,this.sample.enabled&&!last);
  await this.mutate(g,'configure',{op:'forwarding_configure',policy},channel?'通道已删除。':isCall?callKinds[kind]+'通知已关闭。':'规则已删除。');
 }
 policy(targets,rules,enabled=this.sample.enabled){
  return policyInput(targets,rules,enabled,this.sample.rules_revision??null,this.sample.email_revision??null,callsSupported(this.sample));
 }
 async archive(record,applied,g){
  await this.archivePending({...record,applied_generation:applied,uncertain:applied===null});this.current(g);
  requireValue(this.pending?.id===record.id,'保存记录已变化，请重新读取');
  await this.savePending(null,record.id);this.current(g);this.pending=null;
 }
 async verifyWriteAuthority(g){
  const sample=this.status(await this.observe(g,{op:'forwarding_status'}));this.current(g);
  requireValue(sample.owner_session_management===true || sample.recent_owner_verified!==false,
   '当前设备需要新版才能使用统一登录。本次未提交。');
  requireValue(this.ready&&this.manageable(sample)&&callsSupported(sample)===callsSupported(this.sample)&&(sample.service_management_api===true)===(this.sample?.service_management_api===true)&&sample.enabled===this.sample.enabled&&sample.generation===this.sample.generation&&sample.quick_test_active!==true,'转发配置或状态已变化，请刷新后重试。本次未提交。');
  return sample;
 }
 async mutate(g,kind,fields,description){
  this.current(g);requireValue(this.ready&&this.sample&&!this.pending,'请先读取状态并核对上次保存');
  await this.verifyWriteAuthority(g);
  requireValue(this.sample.generation<Number.MAX_SAFE_INTEGER,'配置代次超出网页可编辑范围，请使用维护入口');
  const record={format:1,id:this.crypto.randomUUID(),kind,expected_generation:this.sample.generation};
  this.clearSecrets();
  try{await this.savePending(record,null);}catch{throw new FormError('无法保存本机回执，本次未提交。请刷新配置并重新填写凭据。');}this.current(g);this.pending=record;this.update();
  const result=await this.request({...fields,expected_generation:record.expected_generation,request_id:record.id});this.current(g);
  const mismatch='保存回执不匹配，请核对上次保存';
  this.status(result);
  requireValue(result.generation===record.expected_generation+1,mismatch);
  if(kind==='configure'&&this.sample.service_management_api!==true){
   requireValue(!result.enabled&&this.manageable(result),mismatch);
   const receipt=await this.observe(g,{op:'forwarding_request',request_id:record.id});this.current(g);
   requireValue(receipt.known===true&&receipt.request_id===record.id&&receipt.applied_generation===result.generation&&
    receipt.current_generation===result.generation&&receipt.not_found_is_not_proof===true,mismatch);
  }else requireValue(result.configuration_applied===true&&result.request_id===record.id,mismatch);
  await this.archive(record,result.generation,g);
  this.closeEditor();
  // Rebuilding the selector can remove the active target. Never reuse a
  // previous generation's receipt rows or its deletion scope.
  this.resetReceipts();
  this.ready=false;this.sample=result;this.view=null;this.render();
  const view=viewInput(await this.observe(g,{op:'forwarding_rules'}),result);this.current(g);
  this.view=view;this.ready=this.manageable(result);this.render();
  this.message(description??processText(result)+'。');
 }
 async toggle(g){
  this.current(g);requireValue(this.ready&&!this.pending,'请先读取状态并核对上次保存');
  requireValue(this.sample?.service_management_api===true&&this.view,'设备未提供转发服务开关。');const enabled=!this.sample.enabled;
  requireValue(!enabled||this.view.targets.length>0&&this.view.rules.length>0,'请先保存至少一个目标和一条规则');
  const hint=this.view.rules.filter(callRule).map(r=>callKinds[r.share]+'的'+callNumber(r.share)+'和时间会发送到 '+r.targets.map(id=>this.channelName(id)).join('、')+'。').join('');
  if(!this.confirm((enabled?'开启转发？'+(this.view.rules.some(r=>!callRule(r))?'按规则处理新短信。':'')+hint:'关闭总开关并停止所有转发？')+(enabled&&this.view.rules.some(r=>r.share==='full_text')?'现有规则会向目标发送完整短信正文。':'')))return;
  await this.mutate(g,enabled?'enable':'disable',{op:'set_forwarding_enabled',enabled});
 }
 async recover(g){
  this.current(g);requireValue(this.ready&&this.sample&&!this.pending,'请先读取状态并核对上次保存');
  requireValue(this.sample.service_management_api===true&&this.sample.enabled===true&&this.sample.quick_test_active!==true,'当前状态无需或暂不能恢复投递服务。');
  const result=await this.request({op:'forwarding_recover',expected_generation:this.sample.generation});
  this.current(g);
  // Another owner may have changed rules while the service was starting.
  // Never pair the new service status with a previous set of destinations.
  if(result?.generation!==this.view?.generation||result?.enabled!==true||result.quick_test_active===true){
   this.clearView();
   throw new FormError('恢复期间转发配置或状态已变化，请刷新配置后核对。');
  }
  this.sample=this.status(result);this.ready=this.manageable(result);this.render();
  const running=result.state==='running'&&result.process_state_verified===true;
  this.message(running?'投递服务已恢复运行，待发队列将继续投递。':'已尝试恢复投递服务，但尚未确认运行。请检查网络出口或稍后重试。');
 }
 async query(g){
  this.current(g);
  requireValue(!!this.pending,'没有待核对的保存');const record=this.pending;
  if(testKind(record.kind)){await this.inspectTest(g,record,await this.observe(g,{op:'forwarding_test_request',request_id:record.id}));return;}
  const result=await this.observe(g,{op:'forwarding_request',request_id:record.id});this.current(g);
  requireValue(result.request_id===record.id&&typeof result.known==='boolean'&&result.not_found_is_not_proof===true&&generation(result.current_generation));
  if(!result.known){
   requireValue(result.applied_generation===null);
   // The missing receipt proves neither admission nor rejection. Only unblock
   // editing once a fresh status/rules pair agrees, keeping the uncertain record.
   const sample=await this.load(g);
   if(!this.ready||!sample.process_state_verified||sample.quick_test_active===true||
      sample.generation!==result.current_generation||sample.generation<record.expected_generation){
    this.message('没有找到旧保存回执，当前配置尚未核对一致。记录已保留，请刷新后再核对。');return;
   }
   await this.archive(record,null,g);
   this.message('旧保存结果未确认，已保留回执并读取当前配置。'+processText(sample)+'。');return;
  }
  requireValue(generation(result.applied_generation)&&result.applied_generation===record.expected_generation+1&&result.applied_generation<=result.current_generation);
  await this.archive(record,result.applied_generation,g);const sample=await this.load(g);this.message('已核对并保存回执。'+processText(sample)+'。');
 }
 async inspectTest(g,record,result){
  this.current(g);requireValue(result.request_id===record.id&&(result.accepted===true||typeof result.known==='boolean'));
  if(result.known===false){requireValue(result.not_found_is_not_proof===true);this.message('没有找到这笔合成测试回执；不代表从未外发，不会重新提交。');return true;}
  const r=result.receipt;requireValue(r&&r.id===record.id&&r.target_id===record.target_id&&r.generation===record.expected_generation&&r.synthetic===true&&Object.hasOwn(states,r.state));
  if(record.kind==='quick_test'&&result.automatic_stop_verified!==true){
   if(result.quick_active===true||result.accepted===true){this.message('正在核对测试回执和服务停止状态…');return false;}
   this.message('测试已停止，转发进程关闭尚待核对。回执已保留，请勿重复测试。');return true;
  }
  const closed=record.kind==='quick_test'?'已确认转发服务回到关闭状态。':'';
  const hint=failureHint(r);
  if(['confirmed','failed','cancelled'].includes(r.state)){
   await this.archive(record,r.generation,g);this.receiptsLoaded=false;await this.load(g);
   const outcome=r.state==='confirmed'?'合成测试已获目标确认。':'合成测试'+states[r.state]+'。';
   this.message(outcome+closed+hint);return true;
  }
  if(r.state==='unknown'){this.message('合成测试结果不确定，回执已保留；不会自动重发。'+closed+hint);return true;}
  this.message('合成测试'+states[r.state]+'，正在核对回执；只提交一次。');return false;
 }
 async test(g,target){
  this.current(g);requireValue(this.ready&&!this.pending&&this.testReady,
   this.sample?.quick_test_route_ready===false?quickRouteHint:'请先刷新服务状态');
  requireValue(this.view.targets.some(t=>t.id===target),'请选择已保存的测试通道');
  const quick=this.quickTestReady;
  if(!this.confirm('向 '+this.channelName(target)+' 发送一条合成测试通知？'+(quick?'短信转发总开关保持关闭。':'')))return;
  const sample=await this.verifyWriteAuthority(g);
  // The service can stop between rendering and confirmation without a new
  // configuration generation. Recheck before creating a durable request.
  this.sample=sample;
  if(!this.testReady){
   this.render();
   throw new FormError(quick&&sample.quick_test_route_ready===false?quickRouteHint:
    '当前投递服务暂不可用，本次未提交测试。请在「设置与补发」刷新配置。');
  }
  const record={format:1,id:this.crypto.randomUUID(),kind:quick?'quick_test':'test',expected_generation:this.sample.generation,target_id:target};
  this.clearSecrets();
  try{await this.savePending(record,null);}catch{throw new FormError('本机回执未能保存或另一页面已有请求；本次未提交测试');}this.current(g);this.pending=record;this.update();
  const deadline=Date.now()+(quick?36000:15000);
  const result=await this.request({op:quick?'forwarding_quick_test':'forwarding_test',expected_generation:record.expected_generation,request_id:record.id,target_id:target});
  if(await this.inspectTest(g,record,result))return;
  for(let i=0;i<(quick?35:10)&&Date.now()<deadline;i++){
   await this.delay();this.current(g);if(Date.now()>=deadline)break;
   const receipt=await readDuringPoll(()=>this.request({op:'forwarding_test_request',request_id:record.id}));
   if(receipt!==undefined&&await this.inspectTest(g,record,receipt))return;
  }
  this.message('合成测试仍在处理，回执已保留；可点击核对上次请求，不会重新提交。');
 }
 async archiveUnknown(g){
  this.current(g);
  requireValue(!!this.pending,'没有待核对的保存');
  if(!this.confirm('将这笔未确认保存保留在本机回执中，再读取当前配置？这不会撤回、重发或证明旧请求未执行。'))return;
  const s=await this.load(g);
  requireValue(s.quick_test_active!==true,'合成测试仍在运行，结束后再归档。');
  requireValue(this.pending.kind!=='quick_test'||stopped(s),'转发进程关闭尚待核对。回执已保留，请勿重复测试。');
  await this.archive(this.pending,null,g);this.message('未确认记录已保留；'+processText(s)+'。后续改动使用当前配置代次。');
 }
 resetLogFilter(){
  for(const id of ['fw-record-filter','fw-log-kind','fw-log-target'])this.$(id).value='all';
 }
 logFilter(){
  const filter={};
  for(const [id,key] of [['fw-record-filter','state'],['fw-log-kind','kind'],['fw-log-target','target']]){
   const value=this.$(id).value;
   if(value&&value!=='all')filter[key]=value;
  }
  return filter;
 }
 terminalReceipt(r){return ['confirmed','failed','cancelled'].includes(r.state);}
 sameLogFilter(filter){
  const current=this.logFilter();
  return !!filter&&filter.target===current.target&&filter.kind===current.kind&&filter.state===current.state;
 }
 canClearLog(receipt=null){
  const snapshot=this.logSnapshot;
  return this.receiptsLoaded&&snapshot?.removable>0&&this.sameLogFilter(snapshot.filter)&&
   (!receipt||this.receiptRows.includes(receipt)&&this.terminalReceipt(receipt));
 }
 async clearLog(g,receipt=null){
  this.current(g);
  requireValue(this.ready&&!this.pending&&this.canClearLog(receipt),'没有可删除的记录，请先刷新');
  const snapshot=this.logSnapshot,{through,filter}=snapshot;
  const scope=receipt?'这条转发记录':Object.keys(filter).length?'符合筛选的已结束记录':'全部已结束的转发记录';
  if(!this.confirm('删除'+scope+'？正在发送和待核对的记录会保留。'))return;
  await this.verifyWriteAuthority(g);
  requireValue(this.logSnapshot===snapshot&&this.canClearLog(receipt),'筛选范围已变化，请刷新后再删除。');
  // A lost response must not leave the same deletion armed.
  this.closeEditor();this.resetReceipts();this.renderReceipts();
  let result;
  try{result=await this.request({op:'forwarding_log_clear',through,only:receipt?.seq??null,filter});}
  catch(error){
   if(accessDenied(error))throw error;
   throw new FormError('删除结果待核对，请刷新记录。');
  }
  this.current(g);
  requireValue(Number.isSafeInteger(result?.changed)&&result.changed>=0,'删除结果待核对，请刷新记录');
  try{await this.receipts(g,true);}
  catch(error){
   if(accessDenied(error))throw error;
   throw new FormError('已删除 '+result.changed+' 条转发记录。列表读取失败，请刷新记录。');
  }
  this.message('已删除 '+result.changed+' 条转发记录。',true);
 }
 renderReceiptEmpty(){
  const empty=this.$('fw-record-empty'),next=this.$('fw-next'),hint=this.$('fw-record-hint');
  empty.hidden=this.receiptRows.length>0;
  next.hidden=true;hint.textContent='';this.nextPage='channels';
  const title=this.$('forwarding-receipts-empty');
  if(!this.receiptsLoaded){
   title.textContent=this.busy?'正在读取…':'还未读取转发记录';
   hint.textContent=this.getToken()?'点“刷新记录”重试。':'用所有者浏览器登录后查看。';
  }else if(Object.keys(this.logFilter()).length>0){
   title.textContent='没有匹配的转发记录';
   hint.textContent=this.more?'可以继续加载更早的记录。':'';
  }else{
   title.textContent='还没有转发记录';
   if(!this.ready)return;
   if(!this.view.targets.length){
    hint.textContent='先添加一个接收通知的发送通道。';next.textContent='去添加通道';
   }else if(!this.view.rules.length){
    hint.textContent=callsSupported(this.sample)?'为已保存的通道添加短信规则，或在设置中配置通话通知。':'为已保存的通道添加短信规则。';next.textContent='去添加规则';this.nextPage='rules';
   }else if(this.sample.service_management_api!==true){
    hint.textContent='通道和规则已保存，设备未提供投递服务。';return;
   }else if(!this.sample.enabled){
    hint.textContent='通道和规则已就绪，可以在设置中开启转发。';next.textContent='去转发设置';this.nextPage='settings';
   }else{
    hint.textContent='符合规则的新通知或已提交的测试会出现在这里。';return;
   }
   next.hidden=false;
  }
 }
 renderReceipts(){
  this.$('forwarding-receipts').replaceChildren(...this.receiptRows.map(r=>{
   const {row,actions}=this.listRow(r.synthetic?'测':r.notice?'醒':r.call_kind?'电':'信',r.synthetic?'合成测试':r.notice?'系统提醒':r.call_kind?callKinds[r.call_kind]:'短信转发',this.channelName(r.target_id)+' · '+(r.recorded_at===null?'记录 #'+r.seq:new Date(r.recorded_at*1000).toLocaleString()));
   const badge=this.element('span',r.state==='unknown'?'待核对':states[r.state]);badge.className='fw-receipt-status fw-'+r.state;
   actions.append(badge,this.button('详情',event=>this.receiptDetails(r,event.currentTarget)));
   return row;
  }));
  this.renderReceiptEmpty();
 }
 receiptDetails(r,trigger){
  this.lastTrigger=trigger;this.openReceipt=r;
  this.$('fw-dialog-remove').disabled=this.blocked||!this.canClearLog(r);
  this.$('fw-dialog-title').textContent=r.synthetic?'合成测试详情':r.notice?'系统提醒详情':r.call_kind?callKinds[r.call_kind]+'通知详情':'转发详情';
  this.$('fw-dialog-remove').hidden=!this.terminalReceipt(r);this.$('fw-dialog-remove').textContent='删除记录';this.$('forwarding-save').hidden=true;this.$('fw-dialog-cancel').textContent='完成';
  const fields=this.element('dl');fields.className='fw-details';
  for(const [label,value] of [
   ['状态',states[r.state]],['发送通道',this.channelName(r.target_id)],
   ['记录时间',r.recorded_at===null?'未记录':new Date(r.recorded_at*1000).toLocaleString()],
   ['SIM 代次',String(r.line)],['记录编号',r.seq],['回执 ID',r.id],
  ])fields.append(this.element('dt',label),this.element('dd',value));
  const body=this.$('fw-dialog-body');
  body.replaceChildren(fields);
  if(r.failureHint){
   const advice=this.element('div');advice.className='fw-receipt-advice';
   advice.append(this.element('strong','处理建议'),this.element('p',r.failureHint));
   body.prepend(advice);
  }
  this.$('fw-dialog').showModal();
 }
 async receipts(g,reset){
  this.current(g);
  const before=reset?null:this.cursor,filter=this.logFilter();
  if(reset){this.resetReceipts();this.renderReceipts();}
  else requireValue(this.more&&this.sameLogFilter(this.logSnapshot?.filter),'筛选范围已变化，请刷新记录。');
  const result=await this.observe(g,{op:'forwarding_log_page',before,limit:16,filter});this.current(g);
  requireValue(this.sameLogFilter(filter),'筛选范围已变化，请刷新记录。');
  requireValue(Array.isArray(result?.records)&&result.records.length<=16&&sequence(result.through)&&Number.isSafeInteger(result.removable)&&result.removable>=0);
  let cursor=before;
  const rows=result.records.map(r=>{
   requireValue(typeof r.seq==='string'&&/^[1-9][0-9]{0,18}$/.test(r.seq)&&BigInt(r.seq)<=9223372036854775807n&&
    (cursor===null||BigInt(r.seq)<BigInt(cursor))&&uuid(r.id)&&uuid(r.message_id)&&uuid(r.target_id)&&Object.hasOwn(states,r.state));
   requireValue(BigInt(r.seq)<=BigInt(result.through));
   requireValue(r.call_kind==null||(!r.synthetic&&Object.hasOwn(callKinds,r.call_kind)));
   requireValue(r.notice==null||typeof r.notice==='boolean');
   if(r.notice)requireValue(!r.synthetic&&r.call_kind==null&&r.message_id===r.id);
   const kind=r.synthetic?'test':r.notice?'notice':r.call_kind??'sms';
   requireValue((!filter.target||r.target_id===filter.target)&&(!filter.kind||kind===filter.kind)&&
    (!filter.state||(filter.state==='pending'?!this.terminalReceipt(r):r.state===filter.state)));
   cursor=r.seq;
   return {seq:r.seq,id:r.id,target_id:r.target_id,state:r.state,synthetic:r.synthetic===true,notice:r.notice===true,call_kind:r.call_kind??null,line:generation(r.line)?r.line:'—',recorded_at:generation(r.recorded_at)?r.recorded_at:null,failureHint:failureHint(r)};
  });
  // Publish the deletion boundary only once the entire first page validates.
  if(reset){
   requireValue(!result.removable||rows.length>0);
   this.logSnapshot={through:result.through,removable:result.removable,filter};
  }
  this.receiptRows=reset?rows:this.receiptRows.concat(rows);
  this.cursor=cursor;this.more=rows.length===16&&cursor!=='1';this.receiptsLoaded=true;
  this.renderReceipts();
  if(this.logNotice)this.message('');
  if(!reset&&!rows.length&&!this.pending)this.message('没有更早的转发记录。',true);
 }

}

// A single explicit button owns only the browser receipt. Core owns the finite
// test window and its cleanup even when this page disappears or logs out.
export class ForwardingQuickTest {
 constructor({login,request,loadPending,savePending,archivePending,notify,crypto=globalThis.crypto,delay=()=>new Promise(resolve=>setTimeout(resolve,1000))}){
  Object.assign(this,{login,request,loadPending,savePending,archivePending,notify,crypto,delay});this.busy=false;
 }
 async recoverConfiguration(record){
  const r=await this.request({op:'forwarding_request',request_id:record.id});
  requireValue(r.request_id===record.id&&typeof r.known==='boolean'&&generation(r.current_generation)&&r.not_found_is_not_proof===true,'上次配置回执未获确认；本次没有发送。');
  let applied=null;
  if(r.known){requireValue(r.applied_generation===record.expected_generation+1&&r.applied_generation<=r.current_generation,'上次配置回执不匹配；本次没有发送。');applied=r.applied_generation;}
  else {
   const s=await this.request({op:'forwarding_status'});
   requireValue(s.quick_test_api===true&&s.enabled===false&&s.quick_test_active===false&&s.state==='disabled'&&s.process_state_verified===true&&s.generation===r.current_generation&&s.generation>=record.expected_generation,'上次配置结果仍需核对；本次没有发送。');
  }
  // Missing configuration receipts remain explicitly uncertain in history.
  // Never replay the old switch/rule write; the probe is a separate, OFF-only,
  // generation-checked operation and cannot turn ordinary forwarding on.
  await this.archivePending({...record,applied_generation:applied,uncertain:applied===null});
  await this.savePending(null,record.id);
 }
 async run(){
  if(this.busy)return;this.busy=true;
  try{
   this.notify('正在自动登录并检查 Bark 目标…');await this.login();
   let record=pendingInput(await this.loadPending());
   if(record&&!testKind(record.kind)){this.notify('正在自动核对并保存上次配置回执；不会重做旧操作…');await this.recoverConfiguration(record);record=null;}
   if(record){this.notify('正在核对上一次测试，不会重新发送…');}
   else {
    const s=await this.request({op:'forwarding_status'});
    requireValue(s.quick_test_api===true&&s.service_management_api===true,'当前设备尚未支持一键转发测试，请等待新版部署。');
    requireValue(s.enabled===false&&s.process_state_verified===true&&s.state==='disabled'&&s.quick_test_active===false,'转发尚未确认关闭，或另一测试正在运行；本次未发送。');
    requireValue(s.quick_test_route_ready!==false,quickRouteHint);
    const v=await this.request({op:'forwarding_rules'});
    requireValue(v.generation===s.generation&&v.enabled===false&&Array.isArray(v.targets),'配置已变化；本次未发送。');
    const targets=v.targets.filter(t=>t.kind==='bark'&&t.credentials_redacted===true&&uuid(t.id));
    requireValue(targets.length===1,'请先保存一个 Bark 目标；多个 Bark 目标需先选定，避免发错设备。');
    record=pendingInput({format:1,id:this.crypto.randomUUID(),kind:'quick_test',expected_generation:s.generation,target_id:targets[0].id});
    await this.savePending(record,null);
    this.notify('正在临时准备 Bark 测试；不会开启真实短信转发…');
    const r=await this.request({op:'forwarding_quick_test',request_id:record.id,expected_generation:record.expected_generation,target_id:record.target_id});
    requireValue(r.accepted===true&&r.quick_test===true&&r.request_id===record.id,'测试受理结果未确认；回执已保留，不会重新发送。');
   }
   const deadline=Date.now()+65000;
   for(let attempt=0;attempt<65&&Date.now()<deadline;attempt++){
    const r=await readDuringPoll(()=>this.request({op:'forwarding_test_request',request_id:record.id}));
    if(r===undefined){await this.delay();continue;}
    requireValue(r.request_id===record.id&&typeof r.known==='boolean','测试回执无效；不会重新发送。');
    requireValue(r.known===true,'没有找到这笔测试回执；不代表未外发，记录已保留，不会重新发送。');
    const receipt=r.receipt;
    requireValue(receipt&&receipt.id===record.id&&receipt.target_id===record.target_id&&receipt.generation===record.expected_generation&&receipt.synthetic===true&&Object.hasOwn(states,receipt.state)&&typeof r.quick_active==='boolean','测试回执不匹配；不会重新发送。');
    if(r.quick_active===false){
     let closed=r.automatic_stop_verified===true;
     if(!closed){
      const s=await readDuringPoll(()=>this.request({op:'forwarding_status'}));
      if(s===undefined){await this.delay();continue;}
      closed=stopped(s);
     }
     requireValue(closed,'测试已停止，但转发进程关闭尚未确认；回执已保留，请勿重复测试。');
     const hint=failureHint(receipt);
     if(['confirmed','failed','cancelled'].includes(receipt.state)){
      await this.archivePending({...record,applied_generation:record.expected_generation,uncertain:false});
      await this.savePending(null,record.id);
      this.notify(receipt.state==='confirmed'?(record.kind==='quick_test'?'测试完成：Bark 已确认，转发已自动关闭。请看手机是否收到“RustSimHub 合成测试”。':'上次合成测试已确认，转发已关闭；本次没有再次发送。'):`测试${states[receipt.state]}；${record.kind==='quick_test'?'转发已自动关闭':'转发已确认关闭'}，不会自动重发。${hint}`);return;
     }
     this.notify('测试结果未确认；转发已关闭，回执已保留，不会自动重发。'+hint);return;
    }
    this.notify(receipt.state==='confirmed'?'Bark 已确认，正在自动关闭测试进程…':'正在发送并核对一次合成通知；结束后自动关闭…');
    await this.delay();
   }
   this.notify('等待测试结果超时；回执已保留，不会重复发送。设备会按测试期限自动收尾。');
  }catch(error){this.notify(error instanceof FormError?error.message:'测试未获确认；回执已保留，不会自动重发。已受理的设备测试会自动收尾。');}
  finally{this.busy=false;}
 }
}

// Historical batches have separate durable markers. Refresh/read never repeats
// either mutation, and the server challenge also fences archived/reused IDs.
export function historyPendingInput(value){
 if(value===null||value===undefined)return null;
 requireValue(value&&value.format===1&&uuid(value.id)&&generation(value.expected_generation)&&value.expected_generation>0&&(value.confirmation_id===null||uuid(value.confirmation_id))&&typeof value.submit_started==='boolean'&&typeof value.archive_started==='boolean'&&(!value.submit_started||uuid(value.confirmation_id))&&Object.keys(value).every(k=>['format','id','expected_generation','confirmation_id','submit_started','archive_started'].includes(k)),'历史补发记录损坏；请保留记录并通过维护入口核对');
 return {format:1,id:value.id,expected_generation:value.expected_generation,confirmation_id:value.confirmation_id,submit_started:value.submit_started,archive_started:value.archive_started};
}
const sequence=s=>typeof s==='string'&&/^(0|[1-9][0-9]{0,18})$/.test(s)&&BigInt(s)<=9223372036854775807n;
const shares={notice:'仅通知',masked_text:'正文隐藏英数字',full_text:'完整正文和发送方'};
const batchStates={prepared:'等待确认',submitted:'已入队',cancelled:'已取消',expired:'预览已失效'};
export function historyReceiptInput(value,record){
 requireValue(value&&Object.hasOwn(batchStates,value.state)&&value.not_found_is_not_proof===true&&typeof value.missing_receipts==='boolean'&&generation(value.expires_in_seconds)&&value.expires_in_seconds<=300&&Array.isArray(value.receipts)&&value.receipts.length<=64);
 const p=value.preview;
 requireValue(p&&p.id===record.id&&p.generation===record.expected_generation&&uuid(p.confirmation_id)&&(!record.confirmation_id||p.confirmation_id===record.confirmation_id)&&generation(p.line)&&p.line>0&&uuid(p.cursor?.db_epoch)&&sequence(p.cursor.seq)&&generation(p.scanned)&&p.scanned<=32&&generation(p.skipped_messages)&&p.skipped_messages<=p.scanned&&generation(p.already_queued_or_recorded)&&p.already_queued_or_recorded<=256&&Array.isArray(p.deliveries)&&p.deliveries.length<=64);
 const r=p.range;requireValue(r&&generation(r.limit)&&r.limit>=1&&r.limit<=32&&Array.isArray(r.targets)&&r.targets.length>=1&&r.targets.length<=8&&r.targets.every(uuid)&&new Set(r.targets).size===r.targets.length&&(r.after===null||r.after&&r.after.db_epoch===p.cursor.db_epoch&&sequence(r.after.seq)&&BigInt(p.cursor.seq)>=BigInt(r.after.seq)));
 const seen=new Set();const deliveries=p.deliveries.map(d=>{requireValue(d&&uuid(d.id)&&!seen.has(d.id)&&uuid(d.message_id)&&r.targets.includes(d.target_id)&&uuid(d.rule_id)&&Object.hasOwn(shares,d.share));seen.add(d.id);return {id:d.id,message_id:d.message_id,target_id:d.target_id,rule_id:d.rule_id,share:d.share};});
 const receipts=value.receipts.map(x=>{const d=deliveries.find(d=>d.id===x?.id);requireValue(d&&sequence(x.seq)&&x.message_id===d.message_id&&x.target_id===d.target_id&&x.rule_id===d.rule_id&&x.generation===p.generation&&x.synthetic===false&&Object.hasOwn(states,x.state));return {seq:x.seq,id:x.id,message_id:x.message_id,target_id:x.target_id,rule_id:x.rule_id,generation:x.generation,synthetic:false,state:x.state};});
 requireValue(new Set(receipts.map(r=>r.id)).size===receipts.length&&(value.state==='submitted'?value.missing_receipts||receipts.length===deliveries.length:receipts.length===0));
 return {preview:{id:p.id,confirmation_id:p.confirmation_id,generation:p.generation,line:p.line,range:{after:r.after?{db_epoch:r.after.db_epoch,seq:r.after.seq}:null,limit:r.limit,targets:r.targets.slice()},cursor:{db_epoch:p.cursor.db_epoch,seq:p.cursor.seq},scanned:p.scanned,skipped_messages:p.skipped_messages,already_queued_or_recorded:p.already_queued_or_recorded,deliveries},state:value.state,expires_in_seconds:value.expires_in_seconds,receipts,missing_receipts:value.missing_receipts,not_found_is_not_proof:true};
}
export class ForwardingHistory {
 constructor({document,request,getToken,confirm,loadPending,savePending,archivePending,loadArchives,crypto=globalThis.crypto}){
  Object.assign(this,{doc:document,request,getToken,confirm,loadPending,savePending,archivePending,loadArchives,crypto});this.epoch=0;
  for(const name of ['prepare','commit','cancel','query','archive'])this.$('forwarding-history-'+name).onclick=()=>this.action(g=>this[name](g));
  this.reset();
 }
 $(id){return this.doc.getElementById(id);}
 current(g){requireValue(g===this.epoch&&!!this.getToken(),'会话已变化，请重新读取历史补发状态');}
 reset(){
  this.epoch++;this.busy=false;this.pending=null;this.nextCursor=null;
  this.clearView();this.message('读取补发配置后，选择范围和目标再预览。');this.update();
 }
 clearView(){
  this.sample=null;this.result=null;this.view=null;
  for(const suffix of ['after','targets','preview','saved'])this.$('forwarding-history-'+suffix).replaceChildren();
  this.$('forwarding-history-full').checked=false;
 }
 message(s){this.$('forwarding-history-state').textContent=s;}
 update(){
  const ready=!!this.sample&&!this.busy,prepared=this.result?.state==='prepared'&&!!this.pending?.confirmation_id&&!this.pending.submit_started&&!this.pending.archive_started;
  this.$('forwarding-history-refresh').disabled=this.busy||!this.getToken();
  for(const suffix of ['after','limit','targets'])this.$('forwarding-history-'+suffix).disabled=!ready||!!this.pending;
  this.$('forwarding-history-prepare').disabled=!ready||!!this.pending||(!this.view||!smsTargets(this.view).size)||this.sample?.quick_test_active===true;
  this.$('forwarding-history-commit').disabled=!ready||!prepared||!this.result?.preview.deliveries.length||!this.sample.enabled||this.pending.expected_generation!==this.sample.generation||this.result.expires_in_seconds===0;
  this.$('forwarding-history-cancel').disabled=!ready||this.result?.state!=='prepared'||!this.pending?.confirmation_id||this.pending.archive_started;
  this.$('forwarding-history-query').disabled=!ready||!this.pending;
  this.$('forwarding-history-archive').disabled=!ready||!this.pending||this.result?.state==='prepared';
  this.$('forwarding-history-full').disabled=!ready||!prepared||!this.result?.preview.deliveries.some(d=>d.share==='full_text');
 }
 async action(fn){
  if(this.busy)return;
  const g=this.epoch;this.busy=true;this.update();
  try{await fn(g);}
  catch(e){
   if(g!==this.epoch)return;
   const denied=accessDenied(e);
   if(denied)this.clearView();
   this.message(e instanceof FormError?e.message:
    denied?accessHint+(this.pending?'本批记录已保留，请重新读取后核对。':''):
    this.pending?'操作结果未确认；请核对本批回执。记录已保留，不会重新提交。':
    this.sample?'操作未完成，请重新读取补发配置。':'未能读取补发配置，请重试。');
  }finally{if(g===this.epoch){this.busy=false;this.update();}}
 }
 async replace(next,expected,g){this.current(g);await this.savePending(next,expected);this.current(g);this.pending=next;}
 rangeOptions(next=null){
  if(next&&next.db_epoch===this.sample?.history_realm&&sequence(next.seq))this.nextCursor=next;
  const select=this.$('forwarding-history-after');select.replaceChildren();const first=this.doc.createElement('option');first.value='0';first.textContent='从最早保存的短信开始';select.append(first);
  if(this.nextCursor?.db_epoch===this.sample?.history_realm&&this.nextCursor.seq!=='0'){const option=this.doc.createElement('option');option.value=this.nextCursor.seq;option.textContent='继续上一批之后的短信';select.append(option);select.value=option.value;}else select.value='0';
 }
 async read(g){
  this.current(g);this.clearView();
  const pending=historyPendingInput(await this.loadPending());this.current(g);this.pending=pending;
  const s=await this.request({op:'forwarding_status'});this.current(g);
  requireValue(s?.history_api===true&&s.history_revision===2&&uuid(s.history_realm)&&generation(s.generation)&&typeof s.enabled==='boolean','此设备尚不支持这版历史补发，请保持原记录并升级');
  const v=viewInput(await this.request({op:'forwarding_rules'}),s);this.current(g);this.sample=s;this.view=v;this.rangeOptions();
  const select=this.$('forwarding-history-targets');select.replaceChildren();
  const sms=smsTargets(v);
  for(const [i,t] of v.targets.entries()){if(!sms.has(t.id))continue;const o=this.doc.createElement('option');o.value=t.id;o.textContent=`目标 ${i+1} · ${kinds[t.kind]} · ${t.id.slice(0,8)}`;o.selected=sms.size===1;select.append(o);}
  if(this.pending)await this.query(g);
  else{
   this.render();
   this.message(!v.targets.length?'请先添加发送通道。':!sms.size?'请先添加短信转发规则。通话通知不参与补发。':
    !s.enabled&&s.service_management_api!==true?'设备未提供投递服务，仅可预览，无法补发。':
    s.enabled?'选择本批范围和目标，先预览；不会自动发送。':'转发关闭。可预览；如需补发，请先在上方开启，再读取并重新预览。');
  }
  await this.showArchives(g);
 }
 async accept(value,g){
  this.current(g);const r=historyReceiptInput(value,this.pending);
  if(!this.pending.confirmation_id){const old=this.pending;await this.replace({...old,confirmation_id:r.preview.confirmation_id},old,g);}
  this.current(g);this.result=r;this.rangeOptions(r.preview.range.after);this.$('forwarding-history-after').value=r.preview.range.after?.seq??'0';this.$('forwarding-history-limit').value=String(r.preview.range.limit);for(const o of this.$('forwarding-history-targets').options)o.selected=r.preview.range.targets.includes(o.value);this.$('forwarding-history-full').checked=false;this.render();
  this.message(r.state==='prepared'?(this.pending.submit_started?'提交结果尚需核对；设备仍显示预览。不会再次提交，可取消后核对。':`预览已准备：${r.preview.deliveries.length}个递送；确认前不会发送。`):r.state==='submitted'?'本批已入队。请核对逐项回执；Unknown不会自动重投。':batchStates[r.state]+'，没有因此再次发送。');
 }
 async prepare(g){
  this.current(g);requireValue(this.sample&&!this.pending&&this.view,'请先读取并核对上次补发');
  const seq=this.$('forwarding-history-after').value,limit=Number(this.$('forwarding-history-limit').value),targets=Array.from(this.$('forwarding-history-targets').options).filter(o=>o.selected).map(o=>o.value);
  const sms=smsTargets(this.view);
  requireValue(sequence(seq)&&Number.isSafeInteger(limit)&&limit>=1&&limit<=32&&targets.length>=1&&targets.length<=8&&targets.every(id=>sms.has(id)),'请填写有效列表位置、1～32条范围，并选择目标');
  const record={format:1,id:this.crypto.randomUUID(),expected_generation:this.sample.generation,confirmation_id:null,submit_started:false,archive_started:false};historyPendingInput(record);
  await this.replace(record,null,g);
  await this.accept(await this.request({op:'forwarding_history_prepare',expected_generation:record.expected_generation,request_id:record.id,range:{after:seq==='0'?null:{db_epoch:this.sample.history_realm,seq},limit,targets}}),g);
 }
 async commit(g){
  this.current(g);const old=this.pending,r=this.result;
  requireValue(old&&r?.state==='prepared'&&!old.submit_started&&!old.archive_started&&r.expires_in_seconds>0&&r.preview.deliveries.length&&this.sample.enabled&&old.expected_generation===this.sample.generation,'请先核对有效预览；不能重复确认或在关闭时补发');
  const full=r.preview.deliveries.some(d=>d.share==='full_text');requireValue(!full||this.$('forwarding-history-full').checked,'本批包含完整正文；请先明确勾选同意');
  if(!this.confirm(`按预览向已选目标补发${r.preview.deliveries.length}个递送？${full?'包含完整正文和发送方。':''}已发出的请求无法撤回；仅提交一次。`))return;
  const record={...old,submit_started:true};await this.replace(record,old,g);
  await this.accept(await this.request({op:'forwarding_history_commit',expected_generation:record.expected_generation,request_id:record.id,confirmation_id:record.confirmation_id,accept_full_text:full}),g);
 }
 async cancel(g){
  this.current(g);requireValue(this.pending?.confirmation_id&&this.result?.state==='prepared'&&!this.pending.archive_started,'只可取消未提交预览');
  if(!this.confirm('取消这份未提交预览？如提交已被受理，设备会拒绝取消；请继续核对。'))return;
  await this.accept(await this.request({op:'forwarding_history_cancel',request_id:this.pending.id,confirmation_id:this.pending.confirmation_id}),g);
 }
 async query(g){
  this.current(g);requireValue(this.pending,'没有本批记录，请先读取');const record=this.pending;
  const v=await this.request({op:'forwarding_history_request',request_id:record.id});this.current(g);
  requireValue(v?.request_id===record.id&&typeof v.known==='boolean'&&v.not_found_is_not_proof===true);
  if(!v.known){this.result=null;this.render();this.message('没有找到本批索引；不代表从未入队或外发。记录继续保留，可保存不确定摘要后继续；不会重新提交。');return;}
  await this.accept(v.receipt,g);
 }
 async archive(g){
  this.current(g);const old=this.pending,r=this.result;requireValue(old&&r?.state!=='prepared'&&this.sample,'先取消未提交预览，或查询本批回执');
  const uncertain=!r||r.missing_receipts||r.receipts.some(x=>['queued','in_flight','unknown'].includes(x.state));
  if(!this.confirm(uncertain?'将本批不确定摘要保存在浏览器并继续？设备索引和Unknown保持，不会再次发送。':'保存本批摘要并归档设备批次索引？递送回执保留，不会重新发送。'))return;
  await this.archivePending({record:old,state:r?.state??'not_found',uncertain});this.current(g);
  if(!uncertain){
   const marker={...old,archive_started:true};await this.replace(marker,old,g);
   const ack=await this.request({op:'forwarding_history_archive',expected_generation:this.sample.generation,request_id:marker.id,confirmation_id:marker.confirmation_id});this.current(g);
   requireValue(ack?.archived===true&&ack.jobs_preserved===true&&ack.request_id===marker.id&&ack.confirmation_id===marker.confirmation_id,'归档未获确认；摘要已保留，请查询');
   await this.replace(null,marker,g);
  }else await this.replace(null,old,g);
  this.rangeOptions(r?.preview.cursor);this.result=null;this.render();this.message(uncertain?'不确定摘要已保留，设备索引和递送回执保持；不会自动重投。':'本批摘要已保存并归档；设备递送回执保持。');await this.showArchives(g);
 }
 render(){
  const area=this.$('forwarding-history-preview');area.replaceChildren();if(!this.result)return;
  const r=this.result,p=r.preview;const summary=this.doc.createElement('p');summary.textContent=`${batchStates[r.state]} · 查看${p.scanned}条 · 跳过${p.skipped_messages}条 · 已有任务/回执${p.already_queued_or_recorded}个 · ${p.deliveries.length}个递送`;area.append(summary);
  for(const [i,d] of p.deliveries.entries()){const row=this.doc.createElement('p');const index=this.view?.targets.findIndex(t=>t.id===d.target_id);const receipt=r.receipts.find(x=>x.id===d.id);row.textContent=`第${i+1}条短信 → 目标 ${index>=0?index+1:d.target_id} · ${shares[d.share]} · ${receipt?states[receipt.state]:r.state==='submitted'?'回执缺失，不能推断未发送':'尚未入队'}`;const details=this.doc.createElement('details'),label=this.doc.createElement('summary'),id=this.doc.createElement('p');label.textContent='查看记录标识';id.className='mono';id.textContent='短信 '+d.message_id+' · 递送 '+d.id;details.append(label,id);area.append(row,details);}
 }
 async showArchives(g){
  const rows=await this.loadArchives();this.current(g);requireValue(Array.isArray(rows)&&rows.length<=64,'保存的补发摘要无效');
  const area=this.$('forwarding-history-saved');area.replaceChildren();
  for(const entry of rows){const record=historyPendingInput(entry.record);const row=this.doc.createElement('div');row.className='row mono';row.textContent=`${record.id} · ${entry.uncertain?'未决摘要保留':batchStates[entry.state]??'已保存'} `;const button=this.doc.createElement('button');button.textContent='核对';button.disabled=!!this.pending;button.onclick=()=>this.action(async g=>{requireValue(!this.pending,'请先处理当前批次');await this.replace(record,null,g);await this.query(g);});row.append(button);area.append(row);}
 }
}

// Both console entry points share the same IndexedDB markers and conflict checks.
export function forwardingJournals({stored, atomicStored, getEpoch, current}) {
 const config = {
  loadPending:()=>stored('forwarding-pending'),savePending:(value,expected)=>atomicStored('forwarding-pending',saved=>{
  const current=pendingInput(saved);if((current?.id??null)!==expected)throw Error('转发保存记录已由另一页面更新');return value;
 }),archivePending:async value=>{
  const epoch=getEpoch(),record=pendingInput({format:value.format,id:value.id,kind:value.kind,expected_generation:value.expected_generation,...(['test','quick_test'].includes(value.kind)?{target_id:value.target_id}:{})});
  if(value.applied_generation!==null&&(!Number.isSafeInteger(value.applied_generation)||(['test','quick_test'].includes(record.kind)?value.applied_generation!==record.expected_generation:value.applied_generation<=record.expected_generation)))throw Error('转发回执无效');
  await atomicStored('forwarding-config-receipts',saved=>{current(epoch);let receipts=saved||[];
  if(!Array.isArray(receipts)||receipts.length>64)throw Error('转发回执不可用');
  const previous=receipts.find(r=>r.id===record.id);if(previous?.applied_generation!==null&&previous?.applied_generation!==undefined&&value.applied_generation===null)return receipts;
  receipts=receipts.filter(r=>r.id!==record.id);
  if(receipts.length>=64){const known=receipts.findIndex(r=>Number.isSafeInteger(r.applied_generation));if(known<0)throw Error('未确认回执已满，请使用维护入口导出处理');receipts.splice(known,1);}
  return [...receipts,{...record,applied_generation:value.applied_generation,uncertain:value.applied_generation===null}];});current(epoch);
 }};
 const history = {
  loadPending:()=>stored('forwarding-history-pending'),savePending:(value,expected)=>atomicStored('forwarding-history-pending',saved=>{
  const actual=historyPendingInput(saved);if(JSON.stringify(actual)!==JSON.stringify(expected))throw Error('补发记录已由另一页面更新；请重新读取');return historyPendingInput(value);
 }),loadArchives:async()=>await stored('forwarding-history-receipts')||[],archivePending:async entry=>{
  const epoch=getEpoch(),record=historyPendingInput(entry.record);if(!record||!['submitted','cancelled','expired','not_found'].includes(entry.state)||typeof entry.uncertain!=='boolean')throw Error('补发摘要无效');
  await atomicStored('forwarding-history-receipts',saved=>{current(epoch);let rows=saved||[];
   if(!Array.isArray(rows)||rows.length>64||rows.some(r=>!historyPendingInput(r.record)||typeof r.uncertain!=='boolean'||!['submitted','cancelled','expired','not_found'].includes(r.state)))throw Error('补发摘要不可用');
   rows=rows.filter(r=>r.record.id!==record.id||r.record.confirmation_id!==record.confirmation_id);
   if(rows.length>=64){const index=rows.findIndex(r=>r.uncertain===false);if(index<0)throw Error('未决摘要已满，请保留并通过维护入口导出');rows.splice(index,1);}
   return [...rows,{record,state:entry.state,uncertain:entry.uncertain}];});current(epoch);
 }};
 return {config, history};
}
