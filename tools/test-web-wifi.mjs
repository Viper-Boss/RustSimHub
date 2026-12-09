// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {webcrypto} from 'node:crypto';
import vm from 'node:vm';

const web=new URL('../crates/edge/src/web/',import.meta.url);
const app=await readFile(new URL('app.js',web),'utf8');
const html=await readFile(new URL('index.html',web),'utf8');
const ids=[...html.matchAll(/\bid="([^"]+)"/g)].map(m=>m[1]);
assert.equal(new Set(ids).size,ids.length);
for(const match of app.matchAll(/\$\('(wifi-[^']+)'\)/g))assert(ids.includes(match[1]),match[1]+' missing from HTML');
assert(html.indexOf('id="v-network"')<html.indexOf('id="wifi-section"'));
assert(html.indexOf('id="wifi-section"')<html.indexOf('id="ap-wifi-panel"'));
assert.match(app,/wifi-section'\)\.addEventListener\('toggle'.*openWifiPanel/);
assert.match(app,/wifi-connect-form'\)\.onsubmit=.*act\(beginWifi\)/);

const row={ssid:'合成 <img src=x>',strength:80,frequency_mhz:2412,security:'wpa2_personal',selectable:true,connected:false};
const current={...row,ssid:'当前',strength:90,connected:true};
const open={...row,ssid:'开放',security:'open',selectable:false};
const catalogue={schema:1,source:'station_scan',scan_requested:true,hardware_mutations:false,wifi_enabled:true,scan_cache_known:true,omitted:0,truncated:false,networks:[current,row,open]};
const cached={...catalogue,source:'networkmanager_cache',scan_requested:false};
const source=app.slice(app.indexOf('const WIFI_RECEIPT='),app.indexOf('function clearHistory()'));
const turn=()=>new Promise(resolve=>setImmediate(resolve));

class Element{
 constructor(){this.value='';this.textContent='';this.children=[];this.disabled=false;this.open=false;this.hidden=false;}
 set innerHTML(_){throw Error('Network names must not be parsed as HTML');}
 append(...values){this.children.push(...values);}
 replaceChildren(...values){this.children=values;}
 setAttribute(){}
 focus(){this.focused=true;}
}
function fixture(respond=()=>catalogue,storage=new Map(),pin='device-pin'){
 const elements=new Map(),sent=[];
 const $=id=>{if(!elements.has(id))elements.set(id,new Element());return elements.get(id);};
 const context={
  $,token:'a'.repeat(64),authenticatedDevicePin:pin,wifiTrial:null,wifiCatalogueGeneration:0,
  document:{createElement:()=>new Element()},crypto:webcrypto,TextEncoder,
  setTimeout:()=>1,clearTimeout(){},
  sessionStorage:{getItem:key=>storage.get(key),setItem:(key,value)=>storage.set(key,value),removeItem:key=>storage.delete(key)},
  auth:async command=>{sent.push(command);return respond(command);},
 };
 vm.runInNewContext(source+'\nglobalThis.test={openWifiPanel,stopWifiPanel,loadWifiNetworks,beginWifi,checkWifiConnection};',context);
 const openPanel=()=>{$('wifi-section').open=true;context.test.openWifiPanel();};
 const fill=()=>{$('wifi-ssid').value=row.ssid;$('wifi-passphrase').value='synthetic-secret';};
 return {...context.test,$,sent,fill,openPanel,storage};
}
{
 const f=fixture();f.openPanel();await turn();
 assert.deepEqual(f.sent.map(c=>c.op),['wifi_scan']);
 const rows=f.$('wifi-networks').children.map(item=>item.children[0]);
 assert.equal(rows.length,3);
 assert(rows[0].disabled);assert.match(rows[0].children[2].textContent,/当前连接/);
 assert(rows[2].disabled);
 assert.equal(rows[1].children[0].textContent,row.ssid);
 assert.equal(rows[1].children[1].children[0].value,80);
 rows[1].onclick();
 assert.equal(f.$('wifi-ssid').value,row.ssid);
 assert(f.$('wifi-passphrase').focused);
 assert.equal(f.sent.length,1);
}
{
 const f=fixture(c=>{if(c.op==='wifi_scan')throw Error('unavailable');return cached;});
 f.openPanel();await turn();
 assert.deepEqual(f.sent.map(c=>c.op),['wifi_scan','wifi_networks']);
 assert.match(f.$('wifi-networks-state').textContent,/上次发现/);
 const button=f.$('wifi-networks').children[1].children[0];
 f.$('wifi-section').open=false;f.stopWifiPanel();button.onclick();
 assert.equal(f.$('wifi-ssid').value,'');
}
{
 const f=fixture(c=>c.op==='wifi_scan'?{...catalogue,networks:[row,{...row,strength:200}]}:null);
 f.openPanel();await turn();
 assert.equal(f.$('wifi-networks').children.length,0);
 assert.match(f.$('wifi-networks-state').textContent,/暂时无法读取/);
}
{
 const f=fixture(()=>{throw Object.assign(Error('denied'),{coreCode:'denied'});});
 f.openPanel();await turn();
 assert.equal(f.$('wifi-networks').children.length,0);
 assert(!f.$('wifi-login').hidden);
}
{
 const f=fixture(c=>c.op==='wifi_begin'?{state:'starting'}:{state:'saved'});
 f.fill();await Promise.all([f.beginWifi(),f.beginWifi()]);
 assert.equal(f.sent.length,1);
 assert.equal(f.sent[0].save_when_ready,true);
 assert.equal(f.$('wifi-passphrase').value,'');
 assert.equal(f.$('wifi-begin').disabled,true);
 assert(!JSON.stringify([...f.storage]).includes('synthetic-secret'));
 await f.checkWifiConnection();
 assert.deepEqual(f.sent.map(c=>c.op),['wifi_begin','wifi_connect_status']);
 assert.equal(f.sent[0].idempotency_key,f.sent[1].idempotency_key);
 assert.match(f.$('wifi-state').textContent,/已连接并保存/);
 assert.equal(f.storage.size,0);
}
{
 const f=fixture(()=>{throw Error('connection lost');});f.fill();await f.beginWifi();
 assert.equal(f.sent.length,1);assert.equal(f.$('wifi-begin').disabled,true);
 const reopened=fixture(()=>({state:'rolled_back'}),f.storage);
 reopened.openPanel();await turn();
 assert.deepEqual(reopened.sent.map(c=>c.op),['wifi_connect_status']);
 assert.equal(reopened.sent[0].idempotency_key,f.sent[0].idempotency_key);
 assert.match(reopened.$('wifi-state').textContent,/已恢复原 Wi-Fi/);
 assert.equal(reopened.$('wifi-begin').disabled,false);
}
{
 const f=fixture();f.fill();f.$('wifi-passphrase').value='short';
 await assert.rejects(f.beginWifi(),/WPA2/);
 assert.equal(f.sent.length,0);assert.equal(f.storage.size,0);
}
console.log('Station Wi-Fi: 7 cases passed');
