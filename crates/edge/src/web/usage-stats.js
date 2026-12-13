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
 return [['统计状态',cached?`缓存估计：${freshness[value.freshness]}`:'原统计模块返回查询成功'],['统计窗口',windows[e.window]],['近期活跃安装估计',count],['原始观察时间',stamp(e.observed_at_secs)],['上次成功读取',stamp(e.succeeded_at_secs)],['缓存到期',stamp(e.expires_at_secs)],['说明','仅统计独立授权的近期活跃安装估计；不是人数、在线用户数或连接节点数。此页面不启用引擎、续订、转发或数据流量。']];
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
   this.display(usageRows(value,window));this.state.textContent='已读取展示结果；没有启动统计、网络或续订任务';
  }catch{if(epoch===this.epoch){this.display(usageRows(null));this.state.textContent='读取未确认，当前计数未知；没有自动重试';}}
  finally{clearTimeout(timer);if(epoch===this.epoch){this.busy=false;this.button.disabled=false;}}
 }
}

const countCacheKey = 'rustsimhub-usage-counts-v1';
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
  status: root.querySelector('[data-status]'),
  cells: root.querySelectorAll('[data-count]')
 }));
 if (!views.length) return;
 const windows = views[0].cells.length;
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
  if (busy) return;
  const expiredAtStart = expireDisplayedCounts();
  const firstUncached = autoRefresh && !lastSuccess && lastAttempt === -Infinity;
  lastAttempt = now();
  setBusy(true);
  setStatus('正在查询 NKN' + (lastSuccess ? ' · 上次 ' + lastSuccess.label : ''));
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 10500);
  let refreshed = false;
  let quickRetry = false;
  try {
   const response = await read(controller.signal);
   if (response.status === 429) {
    expireDisplayedCounts();
    setStatus((autoRefresh ? '等待下次更新' : '请稍后重新查询') + (lastSuccess ? ' · 上次 ' + lastSuccess.label : ''));
    return;
   }
   if (!response.ok) throw Error('count unavailable');
   const value = await response.json();
   if (!validCounts(value, windows)) throw Error('invalid counts');
   const snapshot = {source: value.source, counts: value.counts, checkedAt: now()};
   display(snapshot);
   refreshed = true;
   setStatus(lastSuccess.label);
   try { storage()?.setItem(countCacheKey, JSON.stringify(snapshot)); } catch { /* optional cache */ }
  } catch {
   // At startup a failed lookup can already have taken nine seconds. Give
   // an empty view one earlier retry, without bypassing an explicit 429.
   quickRetry = firstUncached;
   const expired = expireDisplayedCounts() || expiredAtStart;
   const unavailable = expired ? '上次统计已过期' : '暂未取到统计';
   setStatus(lastSuccess ? '上次查询 · ' + lastSuccess.label : quickRetry ? '5 秒后重试统计' :
    unavailable + (autoRefresh ? '，稍后自动重试。' : '，请稍后重新查询。'));
  } finally {
   clearTimeout(timer);
   setBusy(false);
   if (autoRefresh) {
    scheduleRefresh(refreshed ? countRefreshMs : quickRetry ? 5000 : retryMs);
    retryMs = refreshed || quickRetry ? 15000 : Math.min(60000, retryMs * 2);
   }
  }
 }
 function scheduleRefresh(delay) {
  env.clearTimeout(refreshTimer);
  if (env.document?.hidden) return;
  const untilExpiry = lastSuccess ? countCacheAge - (now() - lastSuccess.checkedAt) : delay;
  refreshTimer = env.setTimeout(refreshAutomatically, Math.max(0, Math.min(delay, untilExpiry)));
 }
 function refreshAutomatically() {
  if (env.document?.hidden) return;
  if (expireDisplayedCounts()) setStatus(busy ? '正在查询 NKN' : '上次统计已过期');
  if (busy) return;
  const elapsed = now() - lastAttempt;
  // A clock correction must not strand the automatic refresh timer.
  if (elapsed < 0) lastAttempt = now();
  const wait = 5000 - Math.max(0, elapsed);
  if (wait <= 0) return refresh();
  if (autoRefresh) scheduleRefresh(wait);
 }
 for (const {button} of views) button.addEventListener('click', refresh);
 if (autoRefresh) {
  env.document?.addEventListener('visibilitychange', () => {
   env.clearTimeout(refreshTimer);
   if (!env.document.hidden) void refreshAutomatically();
  });
  void refreshAutomatically();
 }
 return refreshAutomatically;
}
