// SPDX-License-Identifier: AGPL-3.0-only
// Candidate projection of member A PR #41 QueryOutcome at 295c47655af1d69d2eb0568eda09023c4599c16b.
const windows={'24h':'最近24小时','30d':'最近30天','90d':'最近90天'};
const reasons=['offline','timeout','rejected','unavailable','clock_unavailable','clock_rollback','throttled','oversized','invalid_response','wrong_version','wrong_topic','wrong_window','invalid_page','inconsistent_pages','expired_response','invalid_time','count_overflow','count_out_of_range','invalid_cache'];
const stamp=n=>Number.isSafeInteger(n)&&n>=0&&n<=8640000000000&&Number.isFinite(new Date(n*1000).getTime())?new Date(n*1000).toLocaleString('zh-CN',{timeZone:'Asia/Shanghai'})+' UTC+8':'未知';
export function usageRows(value,expectedWindow=null){
 const unavailable=reason=>[['统计状态',reason],['近期活跃安装估计','未知'],['说明','这是安装活跃估计，不是人数、在线用户数或连接节点数']];
 if(value?.status==='disabled')return [['统计状态','已关闭'],['说明','不产生新的统计意图；已有公开订阅可能保留到链上到期，与转发、远程接入和蜂窝数据开关分别管理']];
 if(value?.status==='unknown')return unavailable(reasons.includes(value.reason)?`未知（${value.reason}）`:'未知');
 if(!['success','cached'].includes(value?.status))return unavailable('统计后端尚未接入或返回未知状态');
 const e=value.entry;if(!e||!Object.hasOwn(windows,e.window)||expectedWindow&&e.window!==expectedWindow||e.source!=='read_only_transport'||e.freshness_revoked!==false)return unavailable('来源、窗口或时间证据未确认');
 if(![e.observed_at_secs,e.succeeded_at_secs,e.expires_at_secs].every(n=>Number.isSafeInteger(n)&&n>=0)||e.observed_at_secs>e.succeeded_at_secs||e.expires_at_secs<=e.succeeded_at_secs||e.expires_at_secs-e.succeeded_at_secs>600)return unavailable('时间证据无效');
 const cached=value.status==='cached',freshness={within_ttl:'缓存仍在原期限内',expired:'缓存已过期',clock_rollback:'时钟回拨，缓存不能当作新鲜数据'};
 if(cached&&!Object.hasOwn(freshness,value.freshness))return unavailable('缓存新鲜度未知');
 const count=Number.isSafeInteger(e.count)&&e.count>=0?String(e.count):'未知（原始 u64 超出前端精确数值范围或格式无效）';
 return [['统计状态',cached?`缓存估计：${freshness[value.freshness]}`:'原统计模块返回查询成功'],['统计窗口',windows[e.window]],['近期活跃安装估计',count],['原始观察时间',stamp(e.observed_at_secs)],['上次成功读取',stamp(e.succeeded_at_secs)],['缓存到期',stamp(e.expires_at_secs)],['说明','仅统计独立授权的近期活跃安装估计；不是人数、在线用户数或连接节点数。仅在单独授权的引擎已运行时查询汇总计数；不参与安装上报，不续订、不启用转发或蜂窝数据。']];
}
export class UsageStatsPanel {
 constructor({document,root,read=null,clock=()=>performance.now()}){this.doc=document;this.read=read;this.clock=clock;this.epoch=0;this.lastRead=-Infinity;this.busy=false;this.select=document.createElement('select');this.select.setAttribute('aria-label','统计窗口');for(const [value,label] of Object.entries(windows)){const o=document.createElement('option');o.value=value;o.textContent=label;this.select.append(o);}this.select.value='24h';this.button=document.createElement('button');this.button.type='button';this.button.textContent='只读刷新统计';this.button.onclick=()=>this.refresh();this.state=document.createElement('p');this.state.setAttribute('role','status');this.rows=document.createElement('dl');this.rows.style.overflowWrap='anywhere';root.replaceChildren(this.select,this.button,this.state,this.rows);this.reset();}
 display(rows){this.rows.replaceChildren();for(const [label,value] of rows){const dt=this.doc.createElement('dt'),dd=this.doc.createElement('dd');dt.textContent=label;dd.textContent=value;this.rows.append(dt,dd);}}
 reset(){this.epoch++;this.controller?.abort();this.busy=false;this.button.disabled=typeof this.read!=='function';this.display(usageRows(null));this.state.textContent=typeof this.read==='function'?'仅点击时读取已授权的统计结果':'统计读取端口尚未安装';}
 async refresh(){
  if(this.busy||typeof this.read!=='function')return;const started=this.clock();
  if(!Number.isFinite(started)||started-this.lastRead<5000){this.state.textContent='请至少间隔5秒后再手动读取；没有自动请求';return;}
  const window=this.select.value;if(!Object.hasOwn(windows,window))return;this.lastRead=started;
  const epoch=this.epoch;this.busy=true;this.button.disabled=true;this.controller=new AbortController();const controller=this.controller;let timer;
  try{
   const timeout=new Promise((_,reject)=>{timer=setTimeout(()=>{reject(Error('deadline'));controller.abort();},10000);});
   const value=await Promise.race([this.read({window,signal:controller.signal}),timeout]);if(epoch!==this.epoch)return;
   const elapsed=this.clock()-started;if(!Number.isFinite(elapsed)||elapsed<0||elapsed>=10000){controller.abort();throw Error('deadline');}
   this.display(usageRows(value,window));this.state.textContent=value?.status==='disabled'?'统计查询已关闭；可在 NKN 区单独请求启用。设备签到授权单独管理。':'本次只读查询已结束；没有上报、续订或自动重试。设备签到授权单独管理。';
  }catch{if(epoch===this.epoch){this.display(usageRows(null));this.state.textContent='读取未确认，当前计数未知；没有自动重试';}}
  finally{clearTimeout(timer);if(epoch===this.epoch){this.busy=false;this.button.disabled=false;}}
 }
}

const permissionExact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const permissionContext=s=>typeof s==='string'&&/^[0-9a-f]{64}$/.test(s);
const permissionGeneration=s=>typeof s==='string'&&/^(0|[1-9][0-9]{0,18})$/.test(s)&&BigInt(s)<9223372036854775807n;
const permissionId=s=>typeof s==='string'&&/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(s);
const permissionRequire=v=>{if(!v)throw Error('授权记录未确认');};
export function participationPending(v){
 if(v==null)return null;
 permissionRequire(permissionExact(v,['format','id','enabled','disclosure_version','expected_generation','core_instance'])&&v.format===1&&permissionId(v.id)&&typeof v.enabled==='boolean'&&v.disclosure_version===(v.enabled?1:null)&&permissionGeneration(v.expected_generation)&&permissionContext(v.core_instance));
 return {...v};
}
export function participationStatus(v){
 permissionRequire(permissionExact(v,['format','available','core_instance','generation','enabled','disclosure_version','disabled_generation','owner_current','record_exists','reporting_available','runtime'])&&v.format===1&&v.available===true&&permissionContext(v.core_instance)&&permissionGeneration(v.generation)&&permissionGeneration(v.disabled_generation)&&BigInt(v.disabled_generation)<=BigInt(v.generation)&&typeof v.enabled==='boolean'&&v.disclosure_version===(v.enabled?1:null)&&typeof v.owner_current==='boolean'&&typeof v.record_exists==='boolean'&&v.record_exists===(v.generation!=='0')&&v.reporting_available===false);
 permissionRequire(v.runtime===(!v.enabled?'disabled':v.owner_current?'authorized_not_connected':'reauthorization_required'));
 return {...v};
}
export function participationReceipt(v,record){
 permissionRequire(v?.known===true&&v.state==='saved'&&v.request_id===record.id&&v.enabled===record.enabled&&v.disclosure_version===record.disclosure_version&&v.expected_generation===record.expected_generation&&v.core_instance===record.core_instance&&permissionContext(v.current_core_instance)&&permissionGeneration(v.generation)&&BigInt(v.generation)===BigInt(record.expected_generation)+1n&&v.not_found_is_not_proof===true&&v.reporting_available===false);
 return {state:'saved',generation:v.generation};
}
export function participationArchive(v){
 permissionRequire(permissionExact(v,['record','state','generation']));const record=participationPending(v.record);permissionRequire(record);
 permissionRequire(v.state==='unknown'&&v.generation===null||v.state==='saved'&&permissionGeneration(v.generation)&&BigInt(v.generation)===BigInt(record.expected_generation)+1n);
 return {record,state:v.state,generation:v.generation};
}

// Saves permission only. Querying counts, signing, submitting and renewing are
// separate ports; none of them is called or inferred from this component.
export function participationJournal({stored,atomicStored}){
 return {
  loadPending:()=>stored('usage-participation-pending'),
  savePending:async(value,expected)=>{
   const record=participationPending(value);await atomicStored('usage-participation-pending',saved=>{const old=participationPending(saved);if((old?.id??null)!==expected)throw Error('授权记录已由另一页面更新，请先核对');return record;});
   if(JSON.stringify(participationPending(await stored('usage-participation-pending')))!==JSON.stringify(record))throw Error('授权回执未能读回，不继续提交');
  },
  archivePending:async value=>{
   const entry=participationArchive(value);
   await atomicStored('usage-participation-receipts',saved=>{const raw=saved??[];if(!Array.isArray(raw)||raw.length>64)throw Error('授权回执不可用');const rows=raw.map(participationArchive),old=rows.find(r=>r.record.id===entry.record.id);
    if(old&&(JSON.stringify(old.record)!==JSON.stringify(entry.record)||old.state==='saved'&&entry.state!=='saved'))throw Error('原授权回执不能被覆盖');
    const next=rows.filter(r=>r.record.id!==entry.record.id);if(next.length>=64){const index=next.findIndex(r=>r.state==='saved');if(index<0)throw Error('不确定授权回执已满，请先通过维护入口保留');next.splice(index,1);}return [...next,entry];});
   const rows=await stored('usage-participation-receipts');if(!Array.isArray(rows)||!rows.some(r=>JSON.stringify(r)===JSON.stringify(entry)))throw Error('授权归档未能读回，原记录保留');
  }
 };
}
export class UsageParticipationPanel {
 constructor({document,root,request,getToken,login=null,confirm,loadPending,savePending,archivePending,crypto=globalThis.crypto}){
  Object.assign(this,{doc:document,request,getToken,login,confirm,loadPending,savePending,archivePending,crypto});this.epoch=0;
  const heading=document.createElement('h3');heading.textContent='是否参与安装统计';
  const label=document.createElement('label');this.consent=document.createElement('input');this.consent.type='checkbox';this.consent.setAttribute('aria-label','允许本设备参与活跃安装统计');
  const description=document.createElement('span');description.textContent='允许本设备参与活跃安装统计。独立统计公钥、产品主题和订阅有效期会公开，同一公钥可关联不同时段的签到。RPC 节点可见出口 IP 和请求时间。统计内容不含号码、短信、联系人、SIM 或硬件标识、Wi-Fi 名称及个人流量。';label.append(this.consent,description);
  this.state=document.createElement('p');this.state.setAttribute('role','status');this.output=document.createElement('p');this.output.style.whiteSpace='pre-wrap';this.output.style.overflowWrap='anywhere';this.buttons={};
  const button=(key,text,fn)=>{const b=document.createElement('button');b.type='button';b.className=key==='save'?'button primary':'button secondary';b.textContent=text;b.onclick=fn;this.buttons[key]=b;return b;};
  root.replaceChildren(heading,label,button('read','登录并读取上报授权',()=>this.loginRead()),button('save','保存设备签到选择',()=>this.save()),button('query','核对上次授权保存',()=>this.action(g=>this.query(g))),button('archive','保留不确定记录并解除阻止',()=>this.action(g=>this.archive(g))),this.state,this.output);this.reset();
 }
 reset(){this.epoch++;this.busy=false;this.starting=false;this.pending=null;this.sample=null;this.consent.checked=false;this.state.textContent='新设备默认不参与签到。取消勾选并保存可阻止配套服务继续签到，已有订阅到期前仍可能公开。';this.output.textContent='尚未读取设备授权。退出登录不会修改已保存的选择。';this.update();}
 update(){const working=this.busy||this.starting,blocked=working||!this.getToken();this.consent.disabled=working;this.buttons.read.disabled=working;this.buttons.save.disabled=working||(!this.getToken()&&!this.login);this.buttons.query.disabled=blocked||!this.pending;this.buttons.archive.disabled=blocked||!this.pending;}
 current(g){permissionRequire(g===this.epoch&&!!this.getToken());}
 async action(fn){if(this.busy)return;const g=this.epoch;this.busy=true;this.update();try{await fn(g);}catch{if(g===this.epoch)this.state.textContent=this.pending?'授权保存结果未确认，原记录保留；请核对，不会自动重发。':'授权或读取未确认；没有上报、启停引擎或自动重试。';}finally{if(g===this.epoch){this.busy=false;this.update();}}}
 async loginRead(){if(this.busy||this.starting)return;const epoch=this.epoch;this.starting=true;this.update();try{if(this.login)await this.login();if(epoch!==this.epoch)return;this.starting=false;await this.action(g=>this.read(g));}catch{if(epoch===this.epoch)this.state.textContent='登录未确认，原记录保留。';}finally{if(epoch===this.epoch){this.starting=false;this.update();}}}
 async read(g){
  this.current(g);this.sample=null;this.pending=participationPending(await this.loadPending());this.current(g);
  const value=participationStatus(await this.request({op:'usage_participation_status'}));this.current(g);this.sample=value;this.consent.checked=value.enabled;
  this.output.textContent=[value.enabled?(value.owner_current?'已保存参与授权，签到取决于是否已启用配套计时器。':'旧所有者授权不能作为当前授权，请重新确认。'):value.record_exists?'当前不参与安装上报。':'尚无参与记录。如需停用已单独启用的签到服务，请取消勾选并保存。','授权代次：'+value.generation,'本页不会生成统计密钥、签名、提交交易或自动续订。','查询开关、远程功能和短信转发分别管理。'].join('\n');
  this.state.textContent=this.pending?'有一笔上次授权保存待核对：'+this.pending.id:'已读取设备上的授权记录；未上报。';this.update();
 }
 async save(){
  if(this.busy||this.starting)return;const enabled=this.consent.checked===true,epoch=this.epoch;this.starting=true;this.update();
  try{if(this.login)await this.login();}catch{if(epoch===this.epoch){this.starting=false;this.state.textContent='登录未确认，没有提交授权。';this.update();}return;}
  if(epoch!==this.epoch)return;this.starting=false;
  await this.action(async g=>{
   await this.read(g);this.current(g);permissionRequire(!this.pending);
   if(!this.confirm(enabled?'保存参与活跃安装统计的授权？独立统计公钥、产品主题和订阅有效期会公开，同一公钥可关联多次签到。RPC 节点可见出口 IP 和请求时间。已公开的订阅在关闭后仍可能保留至到期。已启用的配套计时器可在下次运行时签到。保存不会安装或启动计时器。':'停止本设备签到？配套服务将停止提交，未决交易会保留，已公开订阅可能保留至到期。浏览器查询、远程和短信转发保持独立。'))return;
   this.current(g);const record=participationPending({format:1,id:this.crypto.randomUUID(),enabled,disclosure_version:enabled?1:null,expected_generation:this.sample.generation,core_instance:this.sample.core_instance});
   await this.savePending(record,null);this.current(g);permissionRequire(JSON.stringify(participationPending(await this.loadPending()))===JSON.stringify(record));this.current(g);this.pending=record;this.update();
   const value=await this.request({op:'usage_participation_set',enabled,disclosure_version:record.disclosure_version,expected_generation:record.expected_generation,expected_core_instance:record.core_instance,request_id:record.id});this.current(g);await this.accept(g,record,value);
  });
 }
 async accept(g,record,value){
  const receipt=participationReceipt(value,record);await this.archivePending({record,...receipt});this.current(g);
  await this.savePending(null,record.id);this.current(g);permissionRequire(participationPending(await this.loadPending())===null);this.pending=null;await this.read(g);
  this.state.textContent=this.sample.generation!==receipt.generation||this.sample.enabled!==record.enabled||this.sample.enabled&&!this.sample.owner_current?'原请求已保存；当前授权已有后续变更，请以最新读取为准。没有重新应用旧请求。':record.enabled?'参与授权已保存。已启用的配套计时器可在下次运行时签到，本页不启动计时器。':'不参与的授权已保存。配套服务将停止提交，未决交易会保留，已有订阅到期前仍可能公开。';
 }
 async query(g){
  this.current(g);const record=participationPending(await this.loadPending());this.current(g);permissionRequire(record);this.pending=record;
  const value=await this.request({op:'usage_participation_request',request_id:record.id});this.current(g);
  permissionRequire(value?.request_id===record.id&&typeof value.known==='boolean'&&value.not_found_is_not_proof===true);
  if(!value.known){this.state.textContent='未找到原保存记录不证明未执行；记录保留，不会重发。';return;}
  await this.accept(g,record,value);
 }
 async archive(g){
  this.current(g);const record=participationPending(await this.loadPending());this.current(g);permissionRequire(record);
  if(!this.confirm('保留原不确定回执并解除本页阻止？这不会撤销或再次提交设备上的授权，不能证明保存失败。'))return;
  this.current(g);await this.archivePending({record,state:'unknown',generation:null});this.current(g);await this.savePending(null,record.id);this.current(g);permissionRequire(participationPending(await this.loadPending())===null);this.pending=null;await this.read(g);
 }
}

const countCacheKey = 'rustsimhub-usage-counts-v1';
const countAutoKey = 'rustsimhub-usage-counts-auto-v1';
const countCacheAge = 24 * 60 * 60 * 1000;
const countRefreshMs = 180000;
const validCounts = (value, length) => ['domestic', 'official'].includes(value?.source)
 && Array.isArray(value.counts) && value.counts.length === length
 && value.counts.every(n => Number.isSafeInteger(n) && n >= 0);

export function bindUsageCounts(panel, read, {
 storage = () => globalThis.localStorage, now = Date.now, autoRefresh = true,
 env = globalThis
} = {}) {
 // All views share one snapshot, one in-flight request and one retry timer.
 const views = (Array.isArray(panel) ? panel : [panel]).filter(Boolean).map(root => ({
  button: root.querySelector('[data-refresh]'),
  toggle: root.querySelector('[data-count-auto]'),
  status: root.querySelector('[data-status]'),
  cells: root.querySelectorAll('[data-count]')
 }));
 if (!views.length) return;
 const windows = views[0].cells.length;
 const toggles = views.map(view => view.toggle).filter(toggle => toggle?.type === 'checkbox');
 let automatic = autoRefresh;
 let suspended = false;
 let active;
 if (autoRefresh) {
  try { automatic = storage()?.getItem(countAutoKey) !== 'off'; } catch { /* page-local preference */ }
 }
 let busy = false;
 function setBusy(value) {
  busy = value;
  for (const {button} of views) button.disabled = value;
 }
 function setStatus(message) {
  for (const {status} of views) status.textContent = message;
 }
 let lastSuccess;
 let lastAttempt = -Infinity;
 let refreshTimer;
 let retryMs = 15000;
 let fastRetryAvailable = true;
 function display(value) {
  value.counts.forEach((count, index) => {
   const label = count.toLocaleString('zh-CN');
   for (const {cells} of views) cells[index].textContent = label;
  });
  const source = value.source === 'domestic' ? '国内节点' : '官方主网兜底';
  const time = new Date(value.checkedAt).toLocaleTimeString('zh-CN', {timeZone: 'Asia/Shanghai'});
  const noSubscribers = value.counts.every(count => count === 0) ? ' · 暂无已确认订阅' : '';
  lastSuccess = {checkedAt:value.checkedAt, label:source + ' · ' + time + noSubscribers};
 }
 function expireDisplayedCounts() {
  if (!lastSuccess) return false;
  const age = now() - lastSuccess.checkedAt;
  if (age >= 0 && age < countCacheAge) return false;
  lastSuccess = undefined;
  for (const {cells} of views) {
   for (const cell of cells) cell.textContent = '—';
  }
  return true;
 }
 try {
  const raw = storage()?.getItem(countCacheKey);
  if (raw && raw.length <= 256) {
   const cached = JSON.parse(raw);
   const age = now() - cached?.checkedAt;
   if (Number.isSafeInteger(cached?.checkedAt) && validCounts(cached, windows)
       && age >= 0 && age < countCacheAge) {
    display(cached);
    setStatus('上次查询 · ' + lastSuccess.label);
   }
  }
 } catch {
  // Storage may be disabled. Refresh still works without the cache.
 }
 async function refresh() {
  if (busy || suspended) return;
  const expiredAtStart = expireDisplayedCounts();
  const firstUncached = automatic && !lastSuccess && lastAttempt === -Infinity;
  lastAttempt = now();
  setBusy(true);
  setStatus('正在查询 NKN' + (lastSuccess ? ' · 上次 ' + lastSuccess.label : ''));
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 10500);
  active = {controller, timer};
  let refreshed = false;
  let quickRetry = false;
  try {
   const response = await read(controller.signal);
   if (active?.controller !== controller) return;
   if (controller.signal.aborted) throw Error('count timeout');
   if (response.status === 429) {
    expireDisplayedCounts();
    setStatus((automatic ? '等待下次更新' : '请稍后重新查询') + (lastSuccess ? ' · 上次 ' + lastSuccess.label : ''));
    return;
   }
   if (!response.ok) {
    quickRetry = automatic && fastRetryAvailable && response.status === 503;
    throw Error('count unavailable');
   }
   const value = await response.json();
   if (active?.controller !== controller) return;
   if (controller.signal.aborted) throw Error('count timeout');
   if (!validCounts(value, windows)) throw Error('invalid counts');
   const snapshot = {source: value.source, counts: value.counts, checkedAt: now()};
   display(snapshot);
   refreshed = true;
   setStatus(lastSuccess.label);
   try { storage()?.setItem(countCacheKey, JSON.stringify(snapshot)); } catch { /* optional cache */ }
  } catch {
   if (active?.controller !== controller) return;
   // Allow one early recovery after a transient outage, even with a cached
   // count. A 429 above always uses the regular backoff.
   quickRetry ||= firstUncached;
   const expired = expireDisplayedCounts() || expiredAtStart;
   const unavailable = expired ? '上次统计已过期' : '暂未取到统计';
   const retry = quickRetry ? ' · 5 秒后重试' : '';
   setStatus(lastSuccess ? '上次查询 · ' + lastSuccess.label + retry : quickRetry ? '5 秒后重试统计' :
    unavailable + (automatic ? '，稍后自动重试。' : '，请稍后重新查询。'));
  } finally {
   clearTimeout(timer);
   if (active?.controller === controller) {
    active = undefined;
    setBusy(false);
    fastRetryAvailable = refreshed;
    if (automatic) {
     scheduleRefresh(refreshed ? countRefreshMs : quickRetry ? 5000 : retryMs);
     retryMs = refreshed || quickRetry ? 15000 : Math.min(60000, retryMs * 2);
    }
   }
  }
 }
 function stop() {
  env.clearTimeout(refreshTimer);
  refreshTimer = undefined;
  const old = active;
  active = undefined;
  if (old) {
   clearTimeout(old.timer);
   old.controller.abort();
   setBusy(false);
  }
 }
 function scheduleRefresh(delay) {
  env.clearTimeout(refreshTimer);
  if (!automatic || suspended || env.document?.hidden) return;
  const untilExpiry = lastSuccess ? countCacheAge - (now() - lastSuccess.checkedAt) : delay;
  const scheduled = env.setTimeout(() => {
   if (scheduled === refreshTimer) return refreshAutomatically();
  }, Math.max(0, Math.min(delay, untilExpiry)));
  refreshTimer = scheduled;
 }
 function refreshAutomatically() {
  if (suspended || env.document?.hidden) return;
  if (expireDisplayedCounts()) setStatus(busy ? '正在查询 NKN' : '上次统计已过期');
  if (!automatic || busy) return;
  const elapsed = now() - lastAttempt;
  // A clock correction must not strand the automatic refresh timer.
  if (elapsed < 0) lastAttempt = now();
  const wait = 5000 - Math.max(0, elapsed);
  if (wait <= 0) return refresh();
  scheduleRefresh(wait);
 }
 function applyPreference(enabled, persist) {
  const changed = enabled !== automatic;
  automatic = enabled;
  for (const toggle of toggles) toggle.checked = enabled;
  if (!enabled) {
   stop();
   expireDisplayedCounts();
   setStatus('自动查询已关闭' + (lastSuccess ? ' · 上次 ' + lastSuccess.label : ''));
  } else {
   if (changed) setStatus('自动查询已开启');
   void refreshAutomatically();
  }
  if (persist) {
   try {
    const value = enabled ? 'on' : 'off';
    const local = storage();
    local.setItem(countAutoKey, value);
    if (local.getItem(countAutoKey) !== value) throw Error('preference unavailable');
   } catch { setStatus('自动查询设置仅本页有效，未能保存'); }
  }
 }
 for (const {button} of views) button.addEventListener('click', refresh);
 if (autoRefresh) {
  for (const toggle of toggles) toggle.addEventListener('change', () => applyPreference(toggle.checked, true));
  env.addEventListener?.('storage', event => {
   if (event.key === countAutoKey && ['on','off'].includes(event.newValue)) {
    applyPreference(event.newValue === 'on', false);
   }
  });
  env.document?.addEventListener('visibilitychange', () => {
   env.clearTimeout(refreshTimer);
   refreshTimer = undefined;
   if (!env.document.hidden) void refreshAutomatically();
  });
  env.addEventListener?.('pagehide', stop);
  env.addEventListener?.('pageshow', event => { if (event.persisted) void refreshAutomatically(); });
  applyPreference(automatic, false);
 }
 refreshAutomatically.suspend = () => { suspended = true; stop(); };
 refreshAutomatically.resume = () => { suspended = false; return refreshAutomatically(); };
 return refreshAutomatically;
}
