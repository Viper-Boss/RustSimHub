// SPDX-License-Identifier: AGPL-3.0-only
// Actual workspace controller + CallTest, isolated DOM, no device or microphone.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {setImmediate as tick} from 'node:timers/promises';
import test from 'node:test';
import vm from 'node:vm';
import {CallTest} from '../crates/edge/src/web/call-test.js';
import {findFeatures} from '../crates/edge/src/web/workspace/feature-finder.js';

const source = await readFile(new URL('../crates/edge/src/web/workspace/integration.js',import.meta.url),'utf8');
test('daily navigation and the one-click test landmark stay separate from manual controls',async()=>{
  const html=await readFile(new URL('../crates/edge/src/web/workspace/index.html',import.meta.url),'utf8');
  for (const [term,page] of [['短信','messages'],['电话','phone'],['网络','network'],['一键测试','tools']]) {
    assert.ok(html.includes('data-page="'+page+'"'));
    assert.ok(findFeatures(term).some(hit=>hit.page===page && html.includes('id="page-'+hit.page+'"')));
  }
  assert.equal(findFeatures('一键测试')[0].selector,'#testState');
  const overview=html.split('id="page-overview"')[1].split('id="page-messages"')[0];
  assert.match(overview,/id="quickSmsButton"/);
  assert.doesNotMatch(overview,/data-test=|id="phone-manual-|id="diagnosticsReport"/);
  const tools=html.split('id="page-tools"')[1].split('</section>')[0];
  assert.match(tools,/id="testState"/);
  assert.deepEqual([...tools.matchAll(/data-test="([^"]+)"/g)].map(m=>m[1]).sort(),
    ['check','forwarding','incoming','outgoing','sms']);
  for (const id of ['phone-manual','diagnosticsReport','pendingOperationReference']) {
    const disclosure=[...html.matchAll(/<details\b[^>]*>/g)].find(m=>m[0].includes(id));
    assert.ok(disclosure);
    assert.doesNotMatch(disclosure[0],/\sopen\b/);
  }
});

function fixture() {
  const nodes = new Map(), requests = [], confirmations = [], events = [];
  const get = id => {
    if (!nodes.has(id)) nodes.set(id,{textContent:''});
    return nodes.get(id);
  };
  const buttons = ['outgoing','incoming','sms','check','forwarding'].map(test => ({
    dataset:{test}, querySelector:() => get(test)
  }));
  buttons.forEach(b => get(b.dataset.test).textContent=b.dataset.test);
  const document = {getElementById:get,querySelectorAll:()=>buttons};
  const Controller = vm.runInNewContext(source.replace(/^import .*;$/gm,'').replace(/^export /gm,'')+
    '\nDeviceIntegration;', {document,confirm:question=>{ confirmations.push(question); return true; }});
  const api = {auth:async ({op}) => {
    requests.push(op);
    assert.equal(op,'call_status');
    return {available:true,control_api:true};
  }};
  const ui = Object.assign(Object.create(Controller.prototype),{
    api, real:true, viewEpoch:1, mediaAvailable:true, line:{status:'ready',radio:{registration:'home'}},
    apWifi:{}, wifiReceipt:()=>null, phone:{render(){},calls:[]}, renderCallStatus(){},
    restorePendingOperation:async()=>{},
  });
  ui.callTest = new CallTest({
    notify:text=>get('testReport').textContent=text,
    onLease(){}, request:api.auth,
    audio:{input:async()=>{ events.push('permission'); throw Error('模拟麦克风拒绝'); },
      stop:async()=>events.push('stop')}
  });
  return {ui,get,buttons,requests,confirmations,events};
}

test('unregistered and SMS-only restrictions are visible and recover without changing test actions',async()=>{
  const {ui,get,buttons,confirmations,requests} = fixture();
  for (const state of ['idle','denied','searching','emergency-only','attached-rlos']) {
    ui.line.radio.registration=state;
    ui.updateTestButtons();
    assert.deepEqual(buttons.map(b=>b.disabled),[true,true,true,false,false]);
    assert.match(get('outgoing').textContent,/注册/);
    await assert.rejects(ui.runTest('sms'),/注册/);
    assert.equal(get('testState').textContent,'未开始');
    assert.equal(get('testReport').textContent,get('sms').textContent);
  }
  ui.line.radio.registration='home-sms-only';
  ui.updateTestButtons();
  assert.deepEqual(buttons.map(b=>b.disabled),[true,true,false,false,false]);
  assert.match(get('incoming').textContent,/仅支持短信/);
  delete ui.line.radio;
  ui.updateTestButtons();
  for (const b of buttons) assert.equal(get(b.dataset.test).textContent,b.dataset.test);
  assert.deepEqual([requests,confirmations],[[],[]]);
});

test('read-only controls and pending receipts prevent confirmation, preparation and capture',async()=>{
  const {ui,get,events,requests,confirmations} = fixture();
  ui.phone.controlHold='电话只读';
  ui.updateTestButtons();
  await assert.rejects(ui.runTest('incoming'),/电话只读/);
  assert.equal(get('incoming').textContent,'电话只读');
  ui.phone.controlHold='';
  for (const pending of [{type:'sms',state:'unknown'}, {type:'call',state:'submitting'},
    {type:'call',state:'submitted',prior_operation:{state:'unknown'}}]) {
    ui.pendingOperation=pending;
    await assert.rejects(ui.runTest('outgoing'),/核对原操作/);
    assert.match(get('testReport').textContent,/核对原操作/);
    assert.equal(ui.pendingOperation,pending);
  }
  assert.deepEqual([events,requests,confirmations],[[],[],[]]);
});

test('a pending operation discovered after confirmation is rechecked before microphone access',async()=>{
  const {ui,get,events,requests,confirmations} = fixture();
  ui.restorePendingOperation=async()=>{ ui.pendingOperation={type:'sms',state:'prepared'}; };
  await ui.runTest('incoming');
  assert.equal(confirmations.length,1);
  assert.equal(get('testState').textContent,'待核对');
  assert.match(get('testReport').textContent,/核对原操作/);
  assert.deepEqual([events,requests],[[],[]]);
});

test('microphone rejection and two different stop boundaries have distinct terminal reports',async()=>{
  const {ui,get,events,requests} = fixture();
  await ui.runTest('incoming');
  assert.equal(get('testState').textContent,'未通过');
  assert.match(get('testReport').textContent,/麦克风拒绝/);
  ui.restorePendingOperation=async()=>{ ui.stopTestRequested=true; };
  await ui.runTest('outgoing');
  assert.equal(get('testState').textContent,'已停止');
  assert.match(get('testReport').textContent,/已停止/);
  ui.restorePendingOperation=async()=>{};
  ui.callTest.audio.input=()=>new Promise(()=>{ events.push('waiting'); });
  const running=ui.runTest('incoming');
  await tick();
  assert.equal(get('testStop').disabled,false);
  ui.stopTestRequested=true;
  await ui.callTest.stop();
  await running;
  assert.equal(get('testState').textContent,'已停止');
  assert.equal(get('testStop').disabled,true);
  assert.deepEqual(events,['permission','stop','waiting','stop']);
  assert.deepEqual(requests,['call_status','call_status']);
});

test('stopped after submission without terminal evidence stays unresolved',async()=>{
  const {ui,get,requests} = fixture();
  ui.callTest.start=async()=>{
    ui.stopTestRequested=true;
    ui.callTest.dialStarted=true;
    await ui.callTest.finish(false);
  };
  await ui.runTest('outgoing');
  assert.equal(get('testState').textContent,'待核对');
  assert.match(get('testReport').textContent,/挂断尚未确认/);
  assert.deepEqual(requests,['call_status']);
});
