// SPDX-License-Identifier: AGPL-3.0-only
// Exercise the shared workspace/classic event handlers with synthetic replies.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';

const web=new URL('../crates/edge/src/web/',import.meta.url);
const source=await readFile(new URL('usb-share.js',web));
const {bindUsbShare}=await import('data:text/javascript;base64,'+source.toString('base64'));
const live={enabled:true,dns:'cloudflare',usb_connected:true,wifi_ready:true,ipv6_ready:true,gateway:'10.55.0.2'};
const off={...live,enabled:false,ipv6_ready:false};
const fail=coreCode=>Object.assign(Error(),{coreCode});
function gate() {
 let resolve;
 return {promise:new Promise(done=>{resolve=done;}),resolve};
}
function fixture() {
 const elements=new Map(),calls=[],replies=[];
 for (const key of ['share-read','share-dns','share-toggle','share-stop','share-state','share-ipv6',
  'dns-fields','dns-save','dns-hint','dns-custom','dns-actions','dns-cancel',
  'dns-primary','dns-secondary','dns-primary6','dns-secondary6']) {
  const attributes=new Map();
  elements.set('usb-'+key,{disabled:true,value:'',textContent:'',
   setAttribute:(key,value)=>attributes.set(key,value),
   getAttribute:key=>attributes.get(key),removeAttribute:key=>attributes.delete(key)});
 }
 const $=id=>elements.get(id);
 const session={online:true,epoch:0};
 const panel=bindUsbShare({$,signedIn:()=>session.online,sessionEpoch:()=>session.epoch,
  auth:async command=>{
   calls.push(command);
   const reply=replies.shift();
   if (reply instanceof Error) throw reply;
   return reply;
  }});
 return {panel,calls,$,session,replies,refresh:$('usb-share-read'),dns:$('usb-share-dns'),
  toggle:$('usb-share-toggle'),stop:$('usb-share-stop'),state:()=>$('usb-share-state').textContent,ipv6:()=>$('usb-share-ipv6').textContent};
}
for (const entry of ['index.html','workspace/index.html']) {
 const html=await readFile(new URL(entry,web),'utf8');
 for (const key of ['read','dns','toggle','stop','state','ipv6']) assert.ok(html.includes('id="usb-share-'+key+'"'));
 const select=html.match(/<select id="usb-share-dns"[^>]*>(.*?)<\/select>/s)[1];
 assert.deepEqual([...select.matchAll(/value="([^"]+)"/g)].map(match=>match[1]),['cloudflare','quad9','custom']);
}
{
 const {panel,calls,$,refresh,dns,toggle,state,ipv6,replies}=fixture();
 const {ipv6_ready,...legacy}=live;
 replies.push(legacy,{...live,usb_connected:false,ipv6_ready:false},{...live,wifi_ready:false,ipv6_ready:false},off);
 await panel.read();assert.match(ipv6(),/组件待更新/);assert.match(state(),/均已就绪/);
 await refresh.onclick();assert.match(state(),/等待 USB 连接/);
 await refresh.onclick();assert.match(state(),/等待 Wi-Fi/);
 await refresh.onclick();assert.equal(state(),'供网已关闭，检测到 USB 连接。');assert.equal(ipv6(),'已关闭');
 assert.ok(calls.every(c=>c.op==='usb_share_status'));
 dns.value='invalid';await dns.onchange();await dns.onchange();
 assert.equal(dns.value,'cloudflare');assert.equal(calls.length,4);
 const pending=gate();replies.push(pending.promise);
 dns.value='quad9';dns.onchange();assert.equal(calls.length,4);
 const changing=$('usb-dns-save').onclick();
 assert.equal(dns.value,'quad9');assert.ok(dns.disabled&&toggle.disabled&&refresh.disabled);
 assert.match(state(),/正在应用/);
 assert.deepEqual(calls.at(-1),{op:'usb_share_set',enabled:false,dns:'quad9'});
 panel.suspend();toggle.onclick();dns.onchange();assert.equal(panel.read(),changing);
 assert.equal(calls.length,5);
 pending.resolve({...off,dns:'quad9'});await changing;
 assert.equal(dns.value,'quad9');assert.equal(toggle.getAttribute('aria-checked'),'false');
 replies.push({...live,dns:'quad9'});
 await toggle.onclick();
 assert.deepEqual(calls.at(-1),{op:'usb_share_set',enabled:true,dns:'quad9'});
 assert.equal(toggle.getAttribute('aria-checked'),'true');assert.match(ipv6(),/自动获取/);
 assert.ok(!dns.disabled&&!toggle.disabled&&!refresh.disabled);
}
{
 const {panel,calls,replies,toggle,dns,state,ipv6,refresh}=fixture();
 for (const reply of [null,{...live,dns:'invalid'},{...live,usb_connected:'false'},{...live,wifi_ready:1},{...live,ipv6_ready:null},{...live,apply_unconfirmed:'false'}]) {
  replies.push(reply);await panel.read();
  assert.ok(toggle.disabled&&dns.disabled&&!refresh.disabled);
  assert.equal(ipv6(),'—');assert.match(state(),/无效/);
  assert.equal(toggle.getAttribute('aria-checked'),undefined);
 }
 assert.ok(calls.every(c=>c.op==='usb_share_status'));
}
{
 const {panel,calls,replies,toggle,state,ipv6}=fixture();
 replies.push({...off,usb_connected:false});
 await panel.read();
 assert.equal(state(),'供网已关闭，未检测到 USB 连接。');
 assert.equal(toggle.getAttribute('aria-checked'),'false');
 assert.equal(ipv6(),'已关闭');
 assert.deepEqual(calls,[{op:'usb_share_status'}]);
}
for (const [reply,reason] of [
 [live,/回执与请求不一致/],[{...off,dns:'quad9'},/回执与请求不一致/],
 [fail('apply_failed'),/未能应用/],[fail('owner_reauthentication_required'),/请重新登录/],
 [fail('busy'),/暂时不可用/],[new Error('timeout'),/未收到有效/]
]) {
 const {panel,calls,replies,toggle,dns,state,refresh}=fixture();
 replies.push(live,reply,fail('denied'),off);
 await panel.read();await toggle.onclick();
 assert.match(state(),reason);assert.match(state(),/设置结果尚未确认/);
 assert.equal(calls.length,2);assert.ok(toggle.disabled&&dns.disabled&&!refresh.disabled);
 assert.equal(toggle.getAttribute('aria-checked'),undefined);
 panel.suspend();await panel.read();
 assert.match(state(),/所有者/);assert.match(state(),/设置结果尚未确认/);
 await refresh.onclick();assert.match(state(),/当前设置与上次请求一致/);
 assert.equal(toggle.getAttribute('aria-checked'),'false');
 assert.equal(calls.filter(c=>c.op==='usb_share_set').length,1);
}
{
 const {panel,calls,replies,toggle,dns,state,$}=fixture();
 replies.push(fail('busy'),live,live,live);
 await panel.read();assert.equal(calls.length,2);assert.ok(!toggle.disabled);
 dns.value='quad9';dns.onchange();await $('usb-dns-save').onclick();assert.match(state(),/不一致/);
 await panel.read();assert.match(state(),/当前设置与上次请求不同/);
 assert.equal(dns.value,'cloudflare');assert.equal(calls.filter(c=>c.op==='usb_share_set').length,1);
}
for (const configured of [live,off]) {
 const {panel,calls,replies,toggle,dns,state,ipv6}=fixture();
 replies.push({...configured,apply_unconfirmed:true}, {...configured,apply_unconfirmed:false});
 await panel.read();
 assert.match(state(),/尚未确认已保存/);
 assert.equal(toggle.textContent,configured.enabled?'重新开启 USB 供网':'重新关闭 USB 供网');
 assert.equal(toggle.getAttribute('aria-checked'),undefined);
 assert.ok(!toggle.disabled && dns.disabled);
 assert.equal(ipv6(),'—');
 dns.value='quad9';await dns.onchange();
 assert.deepEqual(calls,[{op:'usb_share_status'}],'a guarded read must never retry automatically');
 await toggle.onclick();
 assert.deepEqual(calls.at(-1),{op:'usb_share_set',enabled:configured.enabled,dns:configured.dns});
 assert.equal(toggle.getAttribute('aria-checked'),String(configured.enabled));
 assert.equal(dns.disabled,false);
}
{
 const {panel,calls,replies,toggle,stop}=fixture();
 replies.push({...live,apply_unconfirmed:true},{...off,apply_unconfirmed:false});
 await panel.read();
 assert.ok(!stop.hidden && !stop.disabled);
 await stop.onclick();
 assert.deepEqual(calls.at(-1),{op:'usb_share_set',enabled:false,dns:'cloudflare'});
 assert.equal(toggle.getAttribute('aria-checked'),'false');
 assert.equal(stop.hidden,true);
}
{
 const {session,panel,replies,calls,toggle,state,refresh}=fixture();
 const old=gate(),write=gate();
 replies.push(old.promise,live,write.promise,off);
 const reading=panel.read();panel.suspend();await panel.read();
 old.resolve(off);await reading;assert.equal(toggle.getAttribute('aria-checked'),'true');
 const changing=toggle.onclick();session.epoch++;session.online=false;panel.reset();
 assert.ok(refresh.disabled);assert.match(state(),/登录后读取/);
 session.online=true;await panel.read();write.resolve(live);await changing;
 assert.equal(toggle.getAttribute('aria-checked'),'false');assert.match(state(),/已关闭/);
 assert.equal(calls.length,4);
}
console.log('PASS USB sharing: DNS selection, exact receipts, stale visits, permission recovery, read-only retry and no write replay');

const v2={...live,dns_profiles:true};
const custom={custom:{primary:'192.168.50.1',secondary:'10.0.0.10',primary6:'2001:db8::1',secondary6:null}};
{
 const {panel,calls,replies,$,toggle,refresh,dns,session,state}=fixture();
 const save=$('usb-dns-save'),cancel=$('usb-dns-cancel');
 const fill=(k,v)=>{const el=$('usb-dns-'+k);el.value=v;el.oninput();};
 replies.push(live,v2);await panel.read();
 assert.ok($('usb-dns-custom').disabled);
 dns.value='custom';dns.onchange();
 assert.equal(dns.value,'cloudflare');
 await panel.read();assert.ok(!$('usb-dns-custom').disabled);
 dns.value='custom';dns.onchange();assert.ok(save.disabled&&toggle.disabled&&refresh.disabled);
 for (const bad of ['','255.255.255.255','192.168.1.256','10.55.0.2','1.2.03.4','127.0.0.1','169.254.1.2','10.0.0.1\n1 quad9','host.example','1.1.1.1:53']) {
  fill('primary',bad);assert.equal(save.disabled,true,bad);
  save.onclick();
 }
 fill('primary','192.168.50.1');assert.equal(save.disabled,false);
 fill('secondary','192.168.50.1');assert.equal(save.disabled,true);
 fill('secondary','10.0.0.10');
 for(const bad of ['::1','fe80::1','fd55::1','2001:db8::1%wlan0','2001:db8::1]','2001:db8:::1']){
  fill('primary6',bad);assert.equal(save.disabled,true,bad);
 }
 fill('primary6','');fill('secondary6','2001:db8::1');assert.ok(save.disabled);
 fill('primary6','2001:0db8:0000:0000:0000:0000:0000:0001');assert.ok(save.disabled);
 fill('secondary6','');assert.ok(!save.disabled);
 await panel.read();toggle.onclick();assert.deepEqual(calls.map(c=>c.op),['usb_share_status','usb_share_status']);
 const pending=gate();replies.push(pending.promise);
 const first=save.onclick();save.onclick();toggle.onclick();cancel.onclick();
 assert.equal(calls.length,3);
 assert.deepEqual(calls.at(-1),{op:'usb_share_set',enabled:true,dns:custom,expected:{enabled:true,dns:'cloudflare',apply_unconfirmed:false}});
 pending.resolve({...v2,dns:custom});await first;
 assert.match(state(),/DNS 已保存/);assert.equal(dns.value,'custom');
 assert.equal($('usb-dns-primary6').value,'2001:db8::1');
 fill('primary','192.168.0.1');cancel.onclick();assert.equal($('usb-dns-primary').value,'192.168.50.1');
 assert.equal(calls.length,3);
 replies.push({...v2,dns:custom,enabled:false,ipv6_ready:false});
 await toggle.onclick();
 assert.deepEqual(calls.at(-1),{op:'usb_share_set',enabled:false,dns:custom,expected:{enabled:true,dns:custom,apply_unconfirmed:false}});
 dns.value='quad9';dns.onchange();replies.push({error:'settings_changed'});
 await save.onclick();
 assert.match(state(),/其他页面/);assert.ok(toggle.disabled&&!refresh.disabled);
 assert.equal($('usb-dns-primary').value,'');
 replies.push({...v2,dns:custom});await refresh.onclick();
 fill('primary','10.0.0.1');session.epoch++;session.online=false;panel.reset();await save.onclick();
 assert.equal($('usb-dns-primary').value,'');assert.ok($('usb-dns-fields').hidden);
 assert.equal(calls.filter(c=>c.op==='usb_share_set').length,3);
}
{
 const {panel,calls,replies,$,dns,state,toggle}=fixture();
 for(const bad of [null,'text',{}, {primary:'127.0.0.1',secondary:null,primary6:null,secondary6:null},
   {...custom.custom,extra:1},{...custom.custom,primary6:'::1'}]){
  replies.push({...v2,dns:{custom:bad}});await panel.read();
  assert.match(state(),/无效/);assert.ok(toggle.disabled);
 }
 replies.push(v2,new Error('lost response'),{...v2,dns:custom});
 await panel.read();dns.value='custom';dns.onchange();
 for(const [k,v] of Object.entries(custom.custom)){
  const el=$('usb-dns-'+k);el.value=v||'';el.oninput();
 }
 await $('usb-dns-save').onclick();assert.match(state(),/尚未确认/);
 await panel.read();assert.match(state(),/上次请求一致/);
 assert.equal(calls.filter(c=>c.op==='usb_share_set').length,1);
}
console.log('PASS USB DNS profiles: typed v4/v6, old helper, stale writes, cancel, lost receipt, user switch and no silent changes');
