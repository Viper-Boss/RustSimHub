// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';import {readFile} from 'node:fs/promises';
const code=await readFile(new URL('../crates/edge/src/web/usage-stats.js',import.meta.url));const {usageRows,UsageStatsPanel,bindUsageCounts}=await import('data:text/javascript;base64,'+code.toString('base64'));
const good=()=>({status:'success',entry:{window:'24h',count:42,source:'read_only_transport',observed_at_secs:1793203200,succeeded_at_secs:1793203201,expires_at_secs:1793203801,freshness_revoked:false}});
assert.match(JSON.stringify(usageRows(good())),/42/);assert.match(JSON.stringify(usageRows({status:'disabled',entry:good().entry})),/已关闭/);assert.doesNotMatch(JSON.stringify(usageRows({status:'disabled',entry:good().entry})),/42/);
for(const change of [{count:9007199254740992},{count:'18446744073709551615'},{count:NaN},{source:'mock'},{freshness_revoked:true}])assert.match(JSON.stringify(usageRows({...good(),entry:{...good().entry,...change}})),/未知|未确认/);
assert.match(JSON.stringify(usageRows({...good(),status:'cached',freshness:'expired'})),/缓存已过期/);assert.match(JSON.stringify(usageRows(good(),'30d')),/窗口/);
assert.doesNotMatch(JSON.stringify(usageRows({...good(),key:'SECRET',peer_count:99,entry:{...good().entry,token:'SECRET'}})),/SECRET|99/);
class Element{constructor(){this.style={};this.children=[];this.value='';}setAttribute(){}replaceChildren(...v){this.children=v;}append(...v){this.children.push(...v);}set innerHTML(_){throw Error('text only');}}
const doc={createElement:()=>new Element()};
{let now=0,calls=0;const panel=new UsageStatsPanel({document:doc,root:new Element(),clock:()=>now,read:async()=>{calls++;return good();}});assert.equal(calls,0);await panel.refresh();await panel.refresh();assert.equal(calls,1);now=5000;await panel.refresh();assert.equal(calls,2);panel.reset();}
{let resolve;const panel=new UsageStatsPanel({document:doc,root:new Element(),read:()=>new Promise(r=>{resolve=r;})});const reading=panel.refresh();panel.reset();resolve(good());await reading;assert.match(panel.state.textContent,/仅点击/);}
assert.ok(!code.toString().includes('fetch('));console.log('PASS: actual A QueryOutcome projection, windows/timestamps, disabled/cache/unknown, unsafe-u64 rejection, no engine/peer-count inference, manual reads and reset fencing');

{
 const button = { addEventListener(type, listener) { assert.equal(type, 'click'); this.click = listener; } };
 const status = {};
 const cells = [{textContent:'—'}, {textContent:'—'}, {textContent:'—'}];
 let calls = 0;
 const replies = [
  {ok:true, json:async()=>({source:'domestic', counts:[0,7,9]})},
  {ok:true, json:async()=>({source:'official', counts:[0,8,10]})},
  {ok:true, json:async()=>({source:'official', counts:[0,-1,10]})},
  {ok:false},
 ];
 bindUsageCounts({
  querySelector: selector => selector === '[data-refresh]' ? button : status,
  querySelectorAll: () => cells,
 }, async signal => {
  assert.ok(signal instanceof AbortSignal);
  return replies[calls++];
 }, {autoRefresh:false});
 assert.equal(calls, 0);
 await button.click();
 assert.deepEqual(cells.map(cell => cell.textContent), ['0','7','9']);
 assert.match(status.textContent, /国内节点/);
 await button.click();
 assert.match(status.textContent, /官方主网兜底/);
 await button.click();
 assert.match(status.textContent, /上次查询/);
 await button.click();
 assert.deepEqual(cells.map(cell => cell.textContent), ['0','8','10']);
 assert.equal(button.disabled, false);
}

{
 const entries = new Map();
 const storage = () => ({getItem: key => entries.get(key), setItem: (key, value) => entries.set(key, value)});
 let now = Date.now(), calls = 0, available = true;
 const read = async () => {
  calls++;
  return available ? {ok:true, json:async()=>({source:'official', counts:[0,0,0]})} : {ok:false, status:503};
 };
 function mount() {
  const button = {addEventListener(_event, listener) { this.click = listener; }};
  const status = {};
  const cells = Array.from({length:3}, () => ({textContent:'—'}));
  bindUsageCounts({querySelector: selector => selector === '[data-refresh]' ? button : status,
   querySelectorAll: () => cells}, read, {storage, now: () => now, autoRefresh:false});
  return {button, status, counts: () => cells.map(cell => cell.textContent)};
 }
 const first = mount();
 await first.button.click();
 assert.deepEqual(first.counts(), ['0','0','0']);
 assert.match(first.status.textContent, /暂无已确认订阅/);
 const restored = mount();
 assert.equal(calls, 1);
 assert.deepEqual(restored.counts(), first.counts());
 assert.match(restored.status.textContent, /^上次查询/);
 available = false;
 await restored.button.click();
 assert.deepEqual(restored.counts(), ['0','0','0']);
 assert.match(restored.status.textContent, /上次查询/);
 now -= 1;
 assert.deepEqual(mount().counts(), ['—','—','—']);
 now += 86400001;
 assert.deepEqual(mount().counts(), ['—','—','—']);
 assert.equal(calls, 2);
}

{
 const entries = new Map();
 const storage = () => ({getItem: key => entries.get(key), setItem: (key, value) => entries.set(key, value)});
 const button = {addEventListener(_event, listener) { this.click = listener; }};
 const status = {};
 const cells = Array.from({length:3}, () => ({textContent:'—'}));
 let calls = 0;
 let now = Date.now();
 let finish;
 let timer;
 const env = {
  setTimeout(callback, delay) { timer = {callback, delay}; return timer; },
  clearTimeout() { timer = null; }
 };
 const enterLogin = bindUsageCounts({querySelector: selector => selector === '[data-refresh]' ? button : status,
  querySelectorAll: () => cells}, () => {
  calls++;
  return new Promise(resolve => { finish = resolve; });
 }, {storage, now:()=>now, env});
 assert.equal(calls, 1);
 assert.equal(button.disabled, true);
 await button.click();
 assert.equal(calls, 1);
 finish({ok:true, json:async()=>({source:'domestic', counts:[1,2,3]})});
 await new Promise(setImmediate);
 assert.deepEqual(cells.map(cell=>cell.textContent), ['1','2','3']);
 assert.match(status.textContent, /国内节点/);
 assert.equal(timer.delay, 180000);
 assert.equal(button.disabled, false);
 await enterLogin();
 assert.equal(calls, 1);
 now += 5000;
 const loginRefresh = enterLogin();
 assert.equal(calls, 2);
 finish({ok:false, status:503});
 await loginRefresh;
 assert.deepEqual(cells.map(cell=>cell.textContent), ['1','2','3']);
 assert.match(status.textContent, /上次查询.*5 秒后重试/);
 assert.equal(timer.delay, 5000);
 now += timer.delay;
 const automaticRetry = timer.callback();
 assert.equal(calls, 3);
 finish({ok:true, json:async()=>({source:'domestic', counts:[2,3,4]})});
 await automaticRetry;
 assert.deepEqual(cells.map(cell=>cell.textContent), ['2','3','4']);
}
console.log('PASS: sidebar starts automatically, restores cached counts, retries after failure and refreshes without a click.');

{
 const makePanel = () => ({
  button:{addEventListener(event, fn){assert.equal(event, 'click'); this.click = fn;}},
  status:{}, cells:Array.from({length:3}, () => ({textContent:'—'})),
  querySelector(selector){return selector === '[data-refresh]' ? this.button : this.status;},
  querySelectorAll(){return this.cells;}
 });
 const top = makePanel(), tools = makePanel();
 const panels = [top, tools];
 const check = (labels, busy, message) => {
  assert.equal(top.status.textContent, tools.status.textContent);
  for (const panel of panels) {
   assert.deepEqual(panel.cells.map(cell => cell.textContent), labels);
   assert.equal(panel.button.disabled, busy);
   assert.match(panel.status.textContent, message);
  }
 };
 const timers = new Set(), entries = new Map();
 const storage = () => ({getItem:key => entries.get(key), setItem:(key,value) => entries.set(key,value)});
 const env = {
  setTimeout(fn, delay) { const t = {fn,delay}; timers.add(t); return t; },
  clearTimeout(t) { timers.delete(t); }
 };
 let requests = 0, finish;
 const read = () => { requests++; return new Promise(resolve => { finish=resolve; }); };
 bindUsageCounts(panels, read, {storage,env});
 check(['—','—','—'], true, /正在查询/);
 await tools.button.click();
 assert.equal(requests, 1);
 finish({ok:true,json:async()=>({source:'domestic',counts:[5,7,7]})});
 await new Promise(setImmediate);
 check(['5','7','7'], false, /国内节点/);
 assert.deepEqual([...timers].map(t=>t.delay), [180000]);
 const manual = tools.button.click();
 check(['5','7','7'], true, /正在查询/);
 await top.button.click();
 assert.equal(requests, 2);
 finish({ok:false,status:429});
 await manual;
 check(['5','7','7'], false, /等待下次更新/);
 assert.deepEqual([...timers].map(t=>t.delay), [15000]);
 const retry = top.button.click();
 finish({ok:true,json:async()=>({source:'official',counts:[0,6,9]})});
 await retry;
 check(['0','6','9'], false, /官方主网兜底/);
 assert.equal(requests, 3);
 assert.deepEqual([...timers].map(t=>t.delay), [180000]);
 const restored = [makePanel(),makePanel()];
 bindUsageCounts(restored,read,{storage,env,autoRefresh:false});
 for (const panel of restored) {
  assert.deepEqual(panel.cells.map(cell=>cell.textContent), ['0','6','9']);
  assert.match(panel.status.textContent,/上次查询/);
 }
 assert.equal(requests, 3);
 console.log('PASS: top bar and tools share NKN counts, cache, manual refresh, rate limits and one retry timer.');
}

for (const statusCode of [503,429]) {
 let now=10000, calls=0, scheduled;
 const cells=Array.from({length:3},()=>({textContent:'—'})), status={};
 const panel={querySelector:q=>q==='[data-refresh]'?{addEventListener(){}}:status,querySelectorAll:()=>cells};
 const env={
  clearTimeout(){scheduled=null;},
  setTimeout(callback,delay){return scheduled={callback,delay};}
 };
 const read=async()=>++calls<=2?{ok:false,status:statusCode}:{ok:true,json:async()=>({source:'official',counts:[5,7,7]})};
 const refresh=bindUsageCounts(panel,read,{env,now:()=>now,storage:()=>null});
 await new Promise(setImmediate);
 assert.equal(scheduled.delay,statusCode===503?5000:15000);
 assert.deepEqual(cells.map(c=>c.textContent),['—','—','—']);
 now+=scheduled.delay;
 await scheduled.callback();
 assert.equal(scheduled.delay,statusCode===503?15000:30000);
 now+=scheduled.delay;
 await scheduled.callback();
 assert.deepEqual(cells.map(c=>c.textContent),['5','7','7']);
 assert.equal(scheduled.delay,180000);
 now-=3600000;
 await refresh();
 assert.equal(scheduled.delay,5000);
 assert.equal(calls,3);
 now+=scheduled.delay;
 await scheduled.callback();
 assert.equal(calls,4);
 assert.equal(scheduled.delay,180000);
}
console.log('PASS NKN first uncached failure retries once at five seconds, respects 429 and recovers from clock rollback');

{
 const maxAge = 24 * 60 * 60 * 1000;
 let now = maxAge, finish;
 const panel = {
  button:{addEventListener(_, listener){this.click=listener;}},
  status:{}, cells:Array.from({length:3}, () => ({textContent:'—'})),
  querySelector(selector){return selector === '[data-refresh]' ? this.button : this.status;},
  querySelectorAll(){return this.cells;}
 };
 const counts = () => panel.cells.map(cell => cell.textContent);
 const storage = () => ({getItem: () => JSON.stringify({source:'official',counts:[5,7,9],checkedAt:1})});
 bindUsageCounts(panel, () => new Promise(resolve => {finish=resolve;}), {
  storage, now:() => now, autoRefresh:false
 });
 assert.deepEqual(counts(),['5','7','9']);
 const inFlight = panel.button.click();
 now++;
 finish({ok:false,status:503});
 await inFlight;
 assert.deepEqual(counts(),['—','—','—']);
 assert.match(panel.status.textContent,/上次统计已过期/);
 now++;
 const refreshed = panel.button.click();
 finish({ok:true,json:async()=>({source:'domestic',counts:[0,0,0]})});
 await refreshed;
 assert.deepEqual(counts(),['0','0','0']);
 now--;
 const clockRollback = panel.button.click();
 assert.deepEqual(counts(),['—','—','—']);
 finish({ok:false,status:429});
 await clockRollback;
 assert.deepEqual(counts(),['—','—','—']);
 console.log('PASS NKN active views clear expired totals during a failed request and reject future-dated totals after a clock rollback');
 const expiry = 5000 + maxAge;
 const timers = new Set();
 const env = {
  clearTimeout(timer){timers.delete(timer);},
  setTimeout(callback,delay){const timer={callback,delay};timers.add(timer);return timer;}
 };
 now = expiry - 1000;
 const nearExpiry = {source:'domestic',counts:[8,9,10],checkedAt:5000};
 bindUsageCounts(panel, async () => ({ok:false,status:503}), {
  now:() => now, env, storage:() => ({getItem:() => JSON.stringify(nearExpiry)})
 });
 await new Promise(setImmediate);
 assert.deepEqual(counts(),['8','9','10']);
 const [timer] = timers;
 assert.equal(timer.delay,1000);
 now = expiry;
 timers.delete(timer);
 await timer.callback();
 assert.deepEqual(counts(),['—','—','—']);
 assert.match(panel.status.textContent,/上次统计已过期/);
 console.log('PASS NKN refresh timer clears active cached counts at the configured expiry');
}

{
 const entries = new Map();
 const storage = () => ({getItem:key=>entries.get(key),setItem:(key,value)=>entries.set(key,value)});
 const autoKey = 'rustsimhub-usage-counts-auto-v1';
 const cacheKey = 'rustsimhub-usage-counts-v1';
 let now = 100000;
 const make = (storageProvider=storage) => {
  const events = {}, timers = new Set(), requests = [];
  const listen = (event,callback) => {events[event]=callback;};
  const env = {
   addEventListener:listen, document:{hidden:false,addEventListener:listen},
   setTimeout(callback,delay) { const timer={callback,delay};timers.add(timer);return timer; },
   clearTimeout(timer) {timers.delete(timer);}
  };
  const view = () => {
   const toggle={type:'checkbox',addEventListener(event,handler){this[event]=handler;}};
   const button={addEventListener(event,handler){this[event]=handler;}};
   const status={}, cells=Array.from({length:3},()=>({textContent:'—'}));
   return {toggle,button,status,cells,
    querySelector:selector=>({'[data-count-auto]':toggle,'[data-refresh]':button,'[data-status]':status})[selector],
    querySelectorAll:()=>cells};
  };
  const top=view(), tools=view();
  const read=signal=>new Promise(resolve=>requests.push({signal,resolve}));
  const login=bindUsageCounts([top,tools],read,{env,storage:storageProvider,now:()=>now});
  const set=value=>{tools.toggle.checked=value;tools.toggle.change();};
  return {login,events,timers,requests,set,top,tools};
 };
 const value=n=>({source:'domestic',counts:[n,n,n]});
 const response=n=>({ok:true,json:async()=>value(n)});
 const tick=()=>new Promise(setImmediate);
 const first=make();
 assert.equal(first.top.toggle.checked,true);
 assert.equal(first.requests.length,1);
 const [abandoned]=first.requests;
 first.set(false);
 assert.equal(first.top.toggle.checked,false);
 assert.equal(entries.get(autoKey),'off');
 assert.equal(abandoned.signal.aborted,true);
 assert.equal(first.timers.size,0);
 assert.equal(first.top.button.disabled,false);
 assert.match(first.top.status.textContent,/自动查询已关闭/);
 now+=300000;
 first.events.visibilitychange();
 await first.login();
 assert.equal(first.requests.length,1);
 const manual=first.tools.button.click();
 abandoned.resolve(response(91));
 await tick();
 assert.equal(first.top.button.disabled,true);
 assert.equal(entries.has(cacheKey),false);
 first.requests[1].resolve(response(2));
 await manual;
 assert.equal(first.top.cells[0].textContent,'2');
 assert.equal(first.timers.size,0);
 const second=make();
 assert.equal(second.tools.toggle.checked,false);
 assert.equal(second.requests.length,0);
 assert.match(second.tools.status.textContent,/关闭.*上次/);
 now+=6000;
 second.set(true);
 let deliverBody;
 second.requests[0].resolve({ok:true,json:()=>new Promise(resolve=>{deliverBody=resolve;})});
 await tick();
 first.set(false);
 second.events.storage({key:autoKey,newValue:'off'});
 assert.equal(second.requests[0].signal.aborted,true);
 deliverBody(value(51));
 await tick();
 assert.deepEqual(JSON.parse(entries.get(cacheKey)).counts,[2,2,2]);
 assert.equal(second.timers.size,0);
 second.set(true);
 const [oldRetry]=second.timers;
 second.set(false);
 assert.equal(second.timers.size,0);
 now+=6000;
 second.set(true);
 await oldRetry.callback();
 assert.equal(second.requests.length,2);
 second.login.suspend();
 assert.equal(second.requests[1].signal.aborted,true);
 second.requests[1].resolve(response(37));
 await tick();
 assert.equal(second.timers.size,0);
 assert.equal(second.top.cells[0].textContent,'2');
 now+=6000;
 const resumed=second.login.resume();
 second.requests[2].resolve(response(7));
 await resumed;
 assert.equal(second.timers.size,1);
 second.set(false);
 assert.equal(second.timers.size,0);
 const denied=make(()=>{throw Error('private storage disabled');});
 denied.set(false);
 assert.match(denied.top.status.textContent,/仅本页有效/);
 assert.equal(denied.requests[0].signal.aborted,true);
 await denied.login();
 assert.equal(denied.requests.length,1);
 console.log('PASS local query off persists, cancels fetch/body/retry, fences late replies across login and tabs, and preserves explicit manual reads');
}

{
 // A stored result must survive transient 503s without getting a new timestamp.
 const events={}, waiting=new Set(), writes=[];
 let now=500000, calls=0;
 const env={
  document:{hidden:false,addEventListener(name,cb){events[name]=cb;}},
  clearTimeout(t){waiting.delete(t);},
  setTimeout(cb,delay){const t={cb,delay};waiting.add(t);return t;}
 };
 const storage=()=>({
  getItem:key=>key==='rustsimhub-usage-counts-v1'
   ?JSON.stringify({checkedAt:now-60000,source:'official',counts:[2,4,6]}):null,
  setItem:(key,data)=>writes.push(JSON.parse(data))
 });
 const status={},cells=[{},{},{}],button={addEventListener(){}};
 const panel={querySelector:q=>q==='[data-refresh]'?button:status,querySelectorAll:()=>cells};
 const read=async()=>++calls===4
  ?{ok:true,json:async()=>({source:'official',counts:[3,5,7]})}
  :{ok:false,status:503};
 const login=bindUsageCounts(panel,read,{storage,env,now:()=>now});
 const tick=()=>new Promise(setImmediate);
 await tick();
 for (const delay of [5000,15000,30000]) {
  assert.equal(writes.length,0);
  assert.deepEqual(cells.map(c=>c.textContent),['2','4','6']);
  assert.deepEqual([...waiting].map(t=>t.delay),[delay]);
  const [timer]=waiting;
  now+=delay;await timer.cb();
 }
 assert.equal(writes.length,1);
 assert.deepEqual(cells.map(c=>c.textContent),['3','5','7']);
 now+=180000;await login();
 assert.deepEqual([...waiting].map(t=>t.delay),[5000]);
 const [retry]=waiting;
 env.document.hidden=true;events.visibilitychange();
 now+=5000;await retry.cb();
 assert.equal(calls,5);
 assert.equal(waiting.size,0);
 env.document.hidden=false;events.visibilitychange();await tick();
 assert.equal(calls,6);
 assert.deepEqual([...waiting].map(t=>t.delay),[15000]);
 login.suspend();
 assert.equal(waiting.size,0);
 console.log('PASS NKN cached 503 retries once, backs off, preserves timestamps, resets after recovery and cancels hidden work');
}
