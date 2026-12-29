// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const web = new URL('../crates/edge/src/web/workspace/', import.meta.url);
const moduleUrl = source => 'data:text/javascript;base64,' + Buffer.from(source).toString('base64');
const helpers = moduleUrl(await readFile(new URL('desk-elements.js', web), 'utf8'));
const source = await readFile(new URL('link-check.js', web), 'utf8');
const { connectionReport, bindLinkCheck } = await import(moduleUrl(source.replace('./desk-elements.js', helpers)));
const line = {status:'ready', line:1};
const wifi = {kind:'wifi', state:'100 (connected)', gateway_ipv4:'192.0.2.1', dns_ipv4:['192.0.2.53']};
const cellular = {available:true, registration:'home', signal_recent:true, signal_percent:82};
const network = {available:true, devices:[wifi], cellular, mobile_data:{available:true, enabled:false}};
const report = (changes={}) => connectionReport({responded:true, protocol:'https:', network, line, ...changes});
const sample = changes => report({network:{...network, ...changes}});
const device = changes => sample({devices:[{...wifi,...changes}]});

for (const [input, label] of [
  [{responded:false,offline:true},'浏览器离线'], [{responded:false},'设备未响应'],
  [{responded:undefined},'等待读取'], [{expired:true},'状态已过期']
]) {
  const result = report(input);
  assert.equal(result.access.status,label);
  for (const key of ['wifi','sim','data','upstream']) assert.equal(result[key].status,'待确认');
}
assert.equal(report().access.status,'设备已响应');
assert.match(report().access.hint,/HTTPS.*外网可用性未知/);
assert.equal(report().wifi.status,'已连接');
assert.equal(report().upstream.status,'有网关和 DNS');
assert.equal(report({network:null}).wifi.status,'未报告');
assert.equal(report({network:null,wifi:{connected:false}}).wifi.status,'未连接');
assert.equal(report({network:null,wifi:{connected:true}}).upstream.status,'上游未知');
const basic = {schema:1,devices:[{kind:'wifi',state:100}]};
assert.equal(report({network:{available:false},basic}).wifi.status,'已连接');
assert.equal(report({network:null,basic:{...basic,wifi_enabled:false}}).wifi.status,'已关闭');
assert.equal(report({network:null,basic:{...basic,schema:0}}).wifi.status,'未报告');
for (const [state,label] of [[20,'接口不可用'],[30,'未连接'],['60 (need-auth)','连接中'],
  [110,'正在断开'],[120,'连接失败'],['100x','未报告'],[null,'未报告']]) {
  const result = device({state});
  assert.equal(result.wifi.status,label);
  assert.equal(result.upstream.status,'上游未知');
}
assert.equal(sample({devices:[null,{kind:'wifi',state:30},wifi]}).wifi.status,'已连接');
assert.equal(device({dns_ipv4:['999.1.2.3','0.0.0.0']}).upstream.status,'未报告 DNS');
assert.equal(device({gateway_ipv4:null,gateway_ipv6:':::'}).upstream.status,'未报告网关');
assert.equal(device({gateway_ipv4:null,gateway_ipv6:'fe80::1',dns_ipv4:null,dns_ipv6:['2001:db8::53']}).upstream.status,'有网关和 DNS');
assert.doesNotMatch(JSON.stringify(sample({reason:'<device>',apn:'sensitive'})),/192\.0\.2|<device>|sensitive/);

assert.match(report().sim.status,/82%/);
assert.match(sample({sample_age_seconds:15}).sim.status,/82%/);
assert.doesNotMatch(sample({sample_age_seconds:16}).sim.status,/%/);
assert.doesNotMatch(report({network:{...network,sample_age_seconds:14},elapsed:1.01}).sim.status,/%/);
for (const age of [-1, null, 31, NaN, '0']) {
  const result = sample({sample_age_seconds:age});
  assert.doesNotMatch(result.sim.status,/%/);
  assert.equal(result.data.status,'未报告');
}
for (const signal_percent of ['44', -1, 101, NaN, Infinity, null]) {
  assert.doesNotMatch(sample({cellular:{...cellular,signal_percent}}).sim.status,/%/);
}
assert.doesNotMatch(sample({cellular:{...cellular,signal_recent:false}}).sim.status,/%/);
const radio = {registration:'roaming', signal_percent:0};
assert.equal(report({line:{...line,radio}}).sim.status,'漫游中 · 0%');
assert.doesNotMatch(report({line:{...line,radio},elapsed:15.01}).sim.status,/%/);
for (const [status,sim,data] of [['absent','未检测到卡','无卡'],['locked','已锁定','卡已锁定'],
  ['observing','正在识别','待确认'],['unavailable','暂不可用','待确认']]) {
  const result = report({line:{status}, dataState:'on'});
  assert.equal(result.sim.status,sim);
  assert.equal(result.data.status,data);
}
assert.equal(report().data.status,'已关闭');
assert.equal(sample({mobile_data:{available:true,enabled:true}}).data.status,'已连接');
assert.equal(sample({mobile_data:{available:false,enabled:true}}).data.status,'未报告');
assert.equal(sample({usage:{uncertain:true}}).data.status,'已关闭 · 计量待核对');
assert.equal(sample({policy:{enabled:true},usage:{limit_reached:true}}).data.status,'已关闭 · 已达限额');
assert.equal(report({network:null,dataState:'on'}).data.status,'未报告');

class Node {
  children = [];
  dataset = {};
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; }
  addEventListener(name,fn) { this[name] = fn; }
  setAttribute() {}
}
const host = new Node();
globalThis.document = {getElementById:() => host, createElement:() => new Node(), createElementNS:() => new Node()};
globalThis.window = new Node();
globalThis.location = {protocol:'https:'};
Object.defineProperty(globalThis,'navigator',{value:{onLine:true},configurable:true});
globalThis.fetch = () => assert.fail('unexpected request');
let now = 100000, timer;
Date.now = () => now;
globalThis.setTimeout = (fn, ms) => timer = {fn, ms};
globalThis.clearTimeout = () => { timer = null; };
const view = {real:true, network, line, api:{auth:() => assert.fail('unexpected RPC')}};
const panel = bindLinkCheck(view);
const [details] = host.children;
const [summary,rows] = details.children;
const headline = () => summary.children[2].textContent;
const statuses = () => rows.children.map(row => row.children[0].children[2].textContent);
assert.equal(host.hidden,true);
panel.render({responded:true});
assert.equal(details.open,false);
details.open = true;
assert.match(headline(),/82%/);
now += timer.ms;
timer.fn();
assert.doesNotMatch(headline(),/%/);
assert.equal(details.open,true);
now += timer.ms;
timer.fn();
assert.equal(headline(),'状态已过期');
view.lastRadioSample = {time:10,boot:'test'};
view.network = {...network,boot_id:'test',sample_unix_seconds:10,sample_age_seconds:1};
view.lastRadioAt = now - 16000;
panel.render({responded:true});
assert.doesNotMatch(headline(),/%/);
view.network = {...view.network,sample_unix_seconds:11};
view.lastRadioSample = {time:11,boot:'test'};
view.lastRadioAt = now - 1000;
panel.render({responded:true});
assert.match(headline(),/82%/);
// Match renderLine: retire the old card's network before the new read returns.
view.line = {status:'ready',line:2};
view.network = null;
panel.render();
assert.deepEqual(statuses().slice(3),['卡已就绪','未报告']);
view.network = {available:true,cellular:{...cellular,signal_percent:45}};
panel.render({responded:true});
assert.match(headline(),/45%/);
view.line = {status:'ready',line:2,radio};
view.network = null;
panel.render();
assert.match(headline(),/0%/);
now += 16000;
// A late network reply must not renew the earlier Core signal.
panel.render({responded:true});
assert.doesNotMatch(headline(),/%/);
navigator.onLine = false;
window.offline();
assert.equal(headline(),'浏览器离线');
navigator.onLine = true;
window.online();
assert.equal(headline(),'等待读取');
panel.render({responded:true});
view.real = false;
panel.render();
assert.equal(host.hidden,true);
assert.equal(details.open,false);
assert.deepEqual(statuses(),['','','','','']);
assert.equal(timer,null);
view.real = true;
panel.render();
assert.equal(headline(),'等待读取');
console.log('Link check passed: passive readings, Wi-Fi/DNS, SIM isolation, signal expiry, offline recovery and reset.');
