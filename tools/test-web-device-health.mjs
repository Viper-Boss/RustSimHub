// SPDX-License-Identifier: AGPL-3.0-only
// Production health module with synthetic replies. No device and no network.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {deviceHealth} from './fixtures/device-health.mjs';

const web = new URL('../crates/edge/src/web/',import.meta.url);
const forwarding = await readFile(new URL('forwarding.js',web),'utf8');
const hints = /export const failureHints=\{[\s\S]*?\n\};/.exec(forwarding)[0];
const source = (await readFile(new URL('workspace/device-health.js',web),'utf8')).replace(/^import .*;$/m,hints.replace('export ',''));
const {checkedHealth,allNotices,diagnose,healthReport,trendPath,trendCsv,systemSummary,CHARTS} = await import('data:text/javascript;base64,'+Buffer.from(source).toString('base64'));

const reply = change => { const value = deviceHealth(60); change?.(value); return value; };
const area = (health,name) => diagnose(health).find(row => row.area === name);

{
  const report = {schema:1,age_seconds:4,radio_boot:{wifi:12,modem:5,last:37,resets:1,reason:'intentional',recovery:8},previous_radio_boot:{wifi:10,resets:0}};
  const read = () => checkedHealth(reply(v => { v.system_health = report; })).radioFacts;
  assert.equal(read().length,2);
  assert.match(checkedHealth(reply(v=>{v.system_health=report})).score,/复位.*15/);
  assert.match(read()[0].steps.join(' '),/调制解调器.*Wi-Fi.*37 秒.*主动复位.*8 秒/);
  report.radio_boot.reason='<img>';
  assert.ok(!JSON.stringify(read()).includes('<img>'));
  report.age_seconds = 151;
  assert.deepEqual(read(),[]);
}

// Every reason the device can send has wording, and nothing is left undefined.
const core = await readFile(new URL('../crates/core/src/device_health.rs',import.meta.url),'utf8');
const pairs = [...core.matchAll(/(?:network|delivery)\(\s*"(\w+)",\s*"(critical|warning|info)",\s*"(\w+)"\s*\)/g)].map(m => [m[1],m[2],m[3]]);
assert.ok(pairs.length >= 17);
for (const [id,level,reason] of pairs) {
  const [row] = checkedHealth(reply(v => { v.checks = [{id,area:id === 'forwarding' ? 'delivery' : 'network',level,reason,value:3}]; })).checks;
  assert.equal(row.reason,reason,id+'.'+reason);
  assert.ok(row.text && row.advice && !/undefined|null|NaN/.test(row.text+row.advice));
}

// Unknown, missing and malformed values never become "normal".
{
  const health = checkedHealth(reply(v => { v.checks = [{id:'power',area:'device',level:'warning',reason:'hot_load',value:81.2}]; }));
  const [notice] = allNotices(health);
  assert.match(notice.title,/疑似高耗电.*81\.2%/);
  assert.match(notice.advice,/未测量实际功耗/);
  assert.equal(notice.href,'processes');
  assert.equal(healthReport(health).checks[0].reason,'hot_load');
}
for (const value of [null,{},{schema:2},{schema:1,checks:[],notices:[]},{schema:1,checks:[{id:'<b>'}],notices:[]}]) assert.equal(checkedHealth(value),null);
{
  const health = checkedHealth(reply(v => { v.checks = [{id:'memory',area:'device',level:'warning',reason:'constructor',value:'<img>'},{id:'cpu',area:'device',level:'ok',reason:'ok'}]; v.notices=[]; }));
  assert.equal(health.checks[0].reason,'unread');
  assert.equal(area(health,'network').state,'unknown');
  assert.equal(area(health,'delivery').state,'unknown');
}
{
  const health = checkedHealth(reply(v => { v.checks = [{id:'forwarding',area:'delivery',level:'ok',reason:'ok'}]; v.notices=[]; v.notices_unavailable=['delivery']; }));
  assert.equal(area(health,'delivery').state,'unknown');
}

// Device, network and delivery faults stay apart, including the recorded cause.
{
  const health = checkedHealth(reply());
  assert.equal(area(health,'device').state,'critical');
  assert.equal(area(health,'network').state,'ok');
  assert.equal(area(health,'delivery').state,'warning');
  assert.match(area(health,'delivery').conclusion,/网络连接/);
  const channel = checkedHealth(reply(v => { v.notices = [{...v.notices[0],failure:'dingtalk_token'}]; }));
  assert.match(area(channel,'delivery').conclusion,/通道配置/);
  const none = checkedHealth(reply(v => { v.notices = [{...v.notices[0],failure:'surprise'}]; }));
  assert.match(area(none,'delivery').conclusion,/没有记录原因/);
}

// Notices keep their line, and one deadline stays one notice.
{
  const rows = allNotices(checkedHealth(reply()));
  assert.deepEqual(rows.filter(row => row.kind !== 'device').map(row => [row.kind,row.line]),[['delivery',7],['delivery',4],['missed_call',7],['prepaid',7]]);
  assert.equal(new Set(rows.map(row => row.key)).size,rows.length);
  const key = (days,at) => allNotices(checkedHealth(reply(v => { v.notices = [{...v.notices[3],value:days,at}]; }))).at(-1).key;
  assert.equal(key(9,1),key(8,2));
  const failed = seq => allNotices(checkedHealth(reply(v => { v.notices = [{...v.notices[0],reference:seq}]; }))).at(-1).key;
  assert.notEqual(failed('41'),failed('42'));
}

// The report holds codes and counts only, whatever a reply contains.
{
  const secret = '13800138000 HomeWifi 460001234567890';
  const health = checkedHealth(reply(v => {
    v.secret = v.firmware_epoch = secret;
    v.checks[2].note = secret; v.checks.push({id:'sim',area:'network',level:'warning',reason:secret,value:secret});
    v.notices[0].failure = secret; v.notices[0].number = secret; v.notices[1].reference = secret;
    v.notices.push({kind:secret,reason:secret,line:1,value:1},{kind:'prepaid',reason:secret,line:7,value:1});
    v.notices_unavailable = [secret];
  }));
  const report = healthReport(health,new Date(0)), text = JSON.stringify(report);
  for (const part of secret.split(' ')) assert.ok(!text.includes(part));
  assert.deepEqual(report.notices.map(row => row.line),['current','earlier','current','current']);
  assert.ok(report.manual_actions.length > 0);
  assert.equal(report.created_at,'1970-01-01T00:00:00.000Z');
}

// Lines break at missing readings and unmeasured time; zero is drawn, null is not.
{
  const trend = {span:600,gaps:[[400,200]],points:[[600,0],[500,50],[400,50],[200,100],[100,null],[0,10]].map(([age,v]) => ({age,values:[v]}))};
  assert.equal(trendPath(trend,0,100),'M0.0 120.0L0.0 120.0L100.0 60.0L200.0 60.0M400.0 0.0L400.0 0.0M600.0 108.0L600.0 108.0');
  const health = checkedHealth(reply());
  assert.equal(trendPath(health.trend,7,100),'');
  assert.equal((trendPath(health.trend,0,100).match(/M/g) ?? []).length,2);
  const bad = checkedHealth(reply(v => { v.trend.points = [[-1,1],[99999,1],'x',[30,'5']]; v.trend.gaps = [[1,2],['a',0]]; })).trend;
  assert.deepEqual(bad.points,[{age:30,values:Array(9).fill(null)}]);
  assert.deepEqual(bad.gaps,[]);
  assert.equal(CHARTS.flatMap(chart => chart.series).length,9);
}

{
  const report={schema:1,age_seconds:5,last_shutdown:'incomplete',shutdown_seconds:308,life_time_a:0,life_time_b:2,pre_eol:0,blocked_unit:'private marker'};
  const view=checkedHealth(reply(v=>{v.system_health=report;v.checks.push({id:'shutdown',area:'device',reason:'incomplete',level:'warning',value:308});}));
  assert.match(view.storageFacts,/未知 .*10–20%.*308/);
  assert.doesNotMatch(view.storageFacts,/private marker/);
  assert.match(view.checks.find(c=>c.id==='shutdown').text,/308/);
  assert.equal(checkedHealth(reply(v=>{v.system_health={...report,age_seconds:151}})).storageFacts,'');
}

{
  const raw={schema:1,age_seconds:150,boot:'ok',storage:'critical',pre_eol:2,life_time_a:10,life_time_b:1,
    read_only:false,last_shutdown:'normal',shutdown_seconds:19,recovery:'backoff',attempts:2,free_mb:1,
    write_mb:311,io_errors:0,blocked_unit:'synthetic private marker'};
  const view=changes=>checkedHealth(reply(r=>{r.system_health={...raw,...changes};}));
  const signals=changes=>systemSummary(view(changes));
  assert.equal(signals().storage.tone,'critical','a warning cannot override a critical state');
  assert.equal(signals().last_shutdown.detail,'用时 19 秒');
  assert.equal(signals({last_shutdown:'unknown'}).last_shutdown.detail,'未记录时长');
  assert.equal(signals({storage:'ok',pre_eol:0,life_time_a:0,life_time_b:0}).storage.tone,'unknown');
  assert.equal(signals({storage:'ok',read_only:true}).storage.tone,'critical');
  assert.equal(signals({recovery:'__proto__'}).recovery.tone,'unknown');
  assert.equal(signals({boot:['ok']}).boot.tone,'unknown');
  for (const age_seconds of [151,-1,1.5,Number.NaN,'1']) assert.equal(signals({age_seconds}),null);
  const report=healthReport(view({attempts:4,io_errors:-1,boot:'private marker'}));
  assert.equal(report.system_health.attempts,null);
  assert.equal(report.system_health.io_errors,null);
  assert.equal(report.system_health.boot,'unknown');
  assert.doesNotMatch(JSON.stringify(report),/private|blocked_unit/);
}
{
  const health=checkedHealth(reply(v=>{
    v.clock_valid=false;
    v.trend.fields[0]='=private marker';
    v.trend.points=[[5,1,101,-10,-1,50,1e25,800,null,'=123']];
    v.trend.gaps=[[500,200],[7200,3600]];
    v.trend.peaks=[1,2,1e90,999,-1,20,30,40,'bad'];
  }));
  assert.deepEqual(health.trend.points[0].values,[null,null,-10,null,50,null,800,null,null]);
  assert.deepEqual(health.trend.peaks,[null,2,null,null,null,20,30,40,null]);
  const output=trendCsv(health);
  assert.doesNotMatch(output,/private|undefined|NaN|[=]/);
  assert.match(output,/gap,,500,200,/);
  assert.equal(output.split('\r\n')[2],'sample,,5,,60,,,-10,,50,,800,,');
  assert.equal(trendCsv(null),null);
  assert.equal(trendCsv(checkedHealth(reply(v=>{v.trend.points=[];}))),null);
  const stamped = checkedHealth(reply(v=>{v.sampled_at=1787000000;}));
  assert.match(trendCsv(stamped),/sample,2026-[0-9T:.-]+Z,/);
  assert.equal(healthReport(checkedHealth(reply(v=>{v.sampled_at=Number.MAX_SAFE_INTEGER;}))).device_time,null);
}
console.log('PASS health summary, stale reports, redacted diagnosis, numeric CSV, gaps and chart rules');
