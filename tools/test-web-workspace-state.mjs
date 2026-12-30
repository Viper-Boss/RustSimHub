// SPDX-License-Identifier: AGPL-3.0-only
// Exercise production methods with isolated DOM nodes, no HTTP or device access.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';

const consoleCode=await readFile(new URL('../crates/edge/src/web/console.js', import.meta.url));
const {firmwareVersion,PROCESS_NOTES,PROCESS_STATES,callView,cpuPercent,displayOwnNumber,hasCpuCounters,networkView,signalLabel,usedPercent}=await import('data:text/javascript;base64,'+consoleCode.toString('base64'));
const networkCode=await readFile(new URL('../crates/edge/src/web/network.js', import.meta.url));
const {servingFrequencies}=await import('data:text/javascript;base64,'+networkCode.toString('base64'));
const source = await readFile(new URL('../crates/edge/src/web/workspace/integration.js', import.meta.url), 'utf8');
const controller = new vm.Script(source.replace(/^import .*;$/gm, '').replace(/^export /gm, '') + '\nDeviceIntegration;', {filename:'integration.js'});
{
  const scrolls=[];
  const {ui,get}=fixture(null,Date,{window:{scrollY:210,innerHeight:780,scrollTo:pos=>scrolls.push(pos.top)}});
  Object.assign(ui,{activePage:'phone',line:{status:'ready',line:1},callTest:{running:false},
    phone:{observeCallStatus(){}},updateTestButtons(){},renderCallMeta(){}});
  get('#page-phone .phone-layout').dataset.activeCall='true';
  get('.topbar').getBoundingClientRect=()=>({bottom:215});
  get('#page-phone .page-heading').getBoundingClientRect=()=>({height:60,top:60,bottom:120});
  const idle={available:true,active_calls:0,live_calls:[]};
  ui.renderCallStatus(idle);
  ui.renderCallStatus(idle);
  assert.deepEqual(scrolls,[43], 'uncover the call outcome once, without moving on subsequent polls');
}

{
  const scrolls=[];
  const {ui,get}=fixture(null,Date,{window:{scrollY:0,innerHeight:780,visualViewport:{height:355,offsetTop:0},scrollTo:pos=>scrolls.push(pos.top)}});
  const incoming={id:'fixture',line:1,direction:1,modem_state:3,availability:'observed',state:'ringing_in'};
  const phase=[3,'ringing_in','有来电',1];
  Object.assign(ui,{activePage:'phone',line:{status:'ready',line:1},lastCallPhaseCode:3,phone:{calls:[incoming]}});
  const meta=get('phoneCallMeta');
  ui.renderCallMeta([incoming],phase);
  assert.equal(meta.dataset.incoming,'true');
  ui.renderCallMeta([incoming,{...incoming,id:'other'}],phase);
  assert.equal(meta.dataset.incoming,'false','multi-call rows keep identification');
  ui.phone.calls=[{...incoming,line:2}];
  ui.renderCallMeta([incoming],phase);
  assert.equal(meta.dataset.incoming,'false','a previous SIM must not hide the incoming row');
  get('.topbar').getBoundingClientRect=()=>({bottom:60});
  get('.mobile-nav').getBoundingClientRect=()=>({height:60,top:720});
  meta.getBoundingClientRect=()=>({height:120,top:300,bottom:420});
  const answer=get('#phone-live .phone-call button');
  answer.getClientRects=()=>[{}];
  answer.getBoundingClientRect=()=>({height:46,top:440,bottom:486});
  ui.revealCallControls();
  assert.deepEqual(scrolls,[228],'account for keyboard reducing the visual viewport');
  assert.equal(ui.pendingCallReveal,false);
  answer.getClientRects=()=>[];
  ui.revealCallControls(false,false);
  assert.equal(ui.pendingCallReveal,false,'do not follow later polls when control belongs to another client');
}
const turn = () => new Promise(resolve => setImmediate(resolve));
function deferred() {
  let resolve, reject;
  const promise = new Promise((ok,fail) => { resolve=ok; reject=fail; });
  return {promise,resolve,reject};
}

function fixture(hold, Clock=Date, globals={}) {
  const elements = new Map(), table = {}, calls = [], gate = deferred();
  const noop = () => {};
  const node = () => ({
    id:'page-overview', value:'', textContent:'', children:[], dataset:{},
    classList:{add:noop,toggle:noop}, style:{setProperty:noop}, setAttribute:noop, removeAttribute(k){delete this[k];}, closest:() => table,
    querySelector:selector=>get(selector), querySelectorAll:()=>[],
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children=items; }
  });
  function get(id) {
    if (!elements.has(id)) {
      const element = node();
      if (/^(perf|settings)(Cpu|Memory|Storage|Data)$/.test(id)) {
        element.querySelector = selector => get(id+' '+selector);
      }
      elements.set(id,element);
    }
    return elements.get(id);
  }
  const document = {getElementById:get, querySelector:get, createElement:node, documentElement:node()};
  document.querySelectorAll = () => [];
  const DeviceIntegration = controller.runInNewContext({document, Date:Clock, clearTimeout, setTimeout, performance, firmwareVersion, PROCESS_NOTES, PROCESS_STATES, callView, cpuPercent, displayOwnNumber, hasCpuCounters, networkView, signalLabel, usedPercent, servingFrequencies, location:{hostname:'modem.example'}, ...globals});
  const resettable = {reset:noop};
  const phase = name => { calls.push(name); return name === hold ? gate.promise : null; };
  const ui = Object.assign(Object.create(DeviceIntegration.prototype), {
    olderPages:{sms:[],call:[]},
    viewEpoch:0, real:true, activePage:'overview',
    api:{pin:'fixture',loadOperation:key => key === 'active-call' ? Promise.resolve(null) : phase('operation')},
    nknPanel:resettable, firmware:resettable, autoUpdate:resettable, clientsPanel:resettable, bluetoothPanel:resettable,
    deviceBadge:{reset:noop,read:noop,setModel:noop},
    forwardPanel:resettable, forwardHistory:resettable, refreshNknTopbar:noop,
    getMessages:() => [], getCalls:() => [], getWifiNetworks:() => [],
    renderAccount:noop, renderMessages:noop, renderCalls:noop, renderWifi:noop,
    prepareRealModeView:noop, emit:noop, onAuthenticated:noop, renderPendingOperation:noop, closeModal:noop,
    networkPolicy:{restore:() => phase('policy')}, refreshAll:() => phase('refresh'),
    phone:{start:() => phase('phone')}, startPolling:() => phase('poll')
  });
  return {ui, get, table, calls, gate};
}

{
  const {ui,get}=fixture(null,Date,{window:{confirm:()=>true}});
  for (const id of ['sim-pin-input','sim-pin-new','sim-pin-repeat','sim-number','sim-pin-submit']) {
    get(id).parentElement={};get(id).focus=()=>{};
  }
  ui.refreshStatus=()=>{};
  const writes=[];
  let status={state:'unlocked',protection:false,retries:3,ticket:'mock',auto:'off'};
  ui.api.auth=async cmd=>{if(cmd.op==='sim_pin_status')return status;writes.push(cmd);return {ok:true};};
  ui.line={line:1,status:'ready',own_number_editable:true};
  await ui.readSimPin();
  assert.equal(get('sim-pin-auto-toggle').disabled,true);
  ui.openSimAction('number');
  get('sim-number').value='+1 202 555 0101';
  await ui.submitSimPin();
  assert.equal(writes[0].number,'+12025550101');
  assert.equal(writes[0].line,1);
  ui.openSimAction('on');
  get('sim-pin-input').value='0123';
  await ui.submitSimPin();
  assert.equal(writes[1].op,'set_sim_pin_protection');
  assert.equal(writes[1].enabled,true);
  status={...status,state:'puk',puk_retries:9};
  await ui.readSimPin();
  get('sim-pin-input').value='00000001';
  get('sim-pin-new').value='1234';
  get('sim-pin-repeat').value='5555';
  await ui.submitSimPin();
  assert.equal(writes.length,2);
  get('sim-pin-repeat').value='1234';
  await Promise.all([ui.submitSimPin(),ui.submitSimPin()]);
  assert.equal(writes.length,3);
  assert.equal(writes[2].op,'unblock_sim_pin');
  assert.equal(get('sim-pin-input').value,'');
  ui.clearSimPin();
  assert.equal(get('sim-pin-form').hidden,true);
}

{
  const records=new Map(), commands=[];
  const sessionStorage={getItem:key=>records.get(key)??null,setItem:(key,value)=>records.set(key,value),removeItem:key=>records.delete(key)};
  const {ui,get}=fixture(null,Date,{sessionStorage,crypto:globalThis.crypto,TextEncoder});
  Object.assign(ui,{activePage:'network',openModal:()=>{},callTest:{running:false},savedWifiStorageKey:()=>'saved-test'});
  let health={saved_wifi_trial_api:true,wifi_provisioning_api:false};
  ui.api.auth=async command=>{
    commands.push(command.op);
    if(command.op==='forwarding_status')return {available:false};
    if(command.op==='health')return health;
    if(command.op==='prepaid_status')return {sim_ready:true,sim_tag:'11223344',enabled:false,status:'disabled',targets:[]};
    if(command.op==='wifi_begin')throw Object.assign(Error('denied'),{coreCode:'denied'});
    assert.equal(command.op,'wifi_connect_status');
    assert.equal(command.idempotency_key,JSON.parse(records.get('rsh-station-wifi')).key);
    return {trial_id:'a'.repeat(64),state:'rolled_back',expires_in_seconds:0};
  };
  const enter=()=>{
    ui.openWifi('Test');
    get('wifiPassphrase').value='synthetic';
  };
  for(const value of [false,undefined,'true']){
    health.wifi_provisioning_api=value;
    await ui.readSavedWifiCapability();enter();
    assert.equal(get('wifiBegin').disabled,true);
    assert.equal(get('wifiPassphrase').disabled,true);
    assert.match(get('wifiTrialState').textContent,value===false?/未启用/:/尚未确认/);
    await ui.beginWifi();
    assert.equal(records.size,0);
  }
  const previous=deferred();
  health=previous.promise;
  const stale=ui.readSavedWifiCapability();
  health={wifi_provisioning_api:false};
  await ui.readSavedWifiCapability();
  previous.resolve({wifi_provisioning_api:true});await stale;
  assert.equal(get('wifiBegin').disabled,true);
  assert.ok(commands.every(op=>op==='health'));
  health={wifi_provisioning_api:true,saved_wifi_trial_api:false};
  await ui.readSavedWifiCapability();enter();
  assert.equal(get('wifiBegin').disabled,false);
  assert.equal(get('wifiPassphrase').disabled,false);
  await assert.rejects(ui.beginWifi(),/denied/);
  assert.ok(records.has('rsh-station-wifi'),'ambiguous rejection preserves the original receipt');
  get('wifiPassphrase').value='synthetic';
  let closed;
  ui.closeModal=id=>{closed=id;};
  await ui.afterLogin();
  assert.equal(closed,'wifiModal');
  assert.equal(ui.wifiProvisioning,null);
  assert.equal(get('wifiPassphrase').value,'');
  assert.equal(get('wifiBegin').disabled,true);
  assert.ok(records.has('rsh-station-wifi'),'new session retains the original receipt');
  health={wifi_provisioning_api:false};
  await ui.readSavedWifiCapability();ui.openWifi();
  assert.equal(get('wifiTrialQuery').disabled,false);
  assert.equal(get('wifiBegin').disabled,true);
  await ui.wifiAction('wifi_status');
  assert.equal(records.size,0);
  assert.equal(get('wifiBegin').disabled,true);
  assert.deepEqual(commands.filter(op=>op!=='health'&&op!=='prepaid_status'),['wifi_begin','forwarding_status','wifi_connect_status']);
}
console.log('PASS Wi-Fi trial capability, stale health, independent saved-network API and outstanding receipt recovery');

{
  const records = new Map(), commands = [], timers = new Map();
  const sessionStorage = {getItem:key=>records.get(key)??null,setItem:(key,value)=>records.set(key,value),removeItem:key=>records.delete(key)};
  let now = 0, timerId = 0;
  const {ui,get} = fixture(null,Date,{
    sessionStorage,crypto:globalThis.crypto,TextEncoder,performance:{now:()=>now},
    setTimeout(fn) {const id=++timerId;timers.set(id,fn);return id;},
    clearTimeout(id) {timers.delete(id);}
  });
  const advance = ms => {
    now += ms;
    const pending = [...timers.values()];
    timers.clear();
    for (const tick of pending) tick();
  };
  Object.assign(ui,{activePage:'network',openModal:()=>{},callTest:{running:false},wifiProvisioning:true});
  const ready = {trial_id:'a'.repeat(64),state:'ready',expires_in_seconds:5};
  let respond = ({op}) => {assert.equal(op,'wifi_begin');return ready;};
  ui.api.auth=async command=>{commands.push(command);return respond(command);};
  ui.openWifi('Test');
  get('wifiPassphrase').value='synthetic';
  await ui.beginWifi();
  const receipt = records.get('rsh-station-wifi');
  assert.match(get('wifiTrialState').textContent,/剩余 5 秒/);
  advance(2000);
  assert.match(get('wifiTrialState').textContent,/剩余 3 秒/);
  assert.equal(get('wifiConfirm').hidden,false);
  assert.equal(get('wifiCancelTrial').hidden,false);

  respond=({op,trial_id})=>{
    assert.equal(op,'wifi_confirm');
    assert.equal(trial_id,ready.trial_id);
    throw Error('response lost');
  };
  await assert.rejects(ui.wifiAction('wifi_confirm'),/response lost/);
  assert.equal(get('wifiConfirm').hidden,true);
  assert.equal(get('wifiCancelTrial').hidden,true);
  assert.equal(get('wifiTrialQuery').disabled,false);
  assert.equal(records.get('rsh-station-wifi'),receipt);
  assert.match(get('wifiTrialState').textContent,/查询原进度/);
  await ui.wifiAction('wifi_confirm');
  await ui.wifiAction('wifi_cancel');
  assert.deepEqual(commands.map(c=>c.op),['wifi_begin','wifi_confirm']);

  respond=({op,idempotency_key})=>{
    assert.equal(op,'wifi_connect_status');
    assert.equal(idempotency_key,JSON.parse(receipt).key);
    return {...ready,trial_id:'b'.repeat(64)};
  };
  await assert.rejects(ui.wifiAction('wifi_status'),/回执不匹配/);
  assert.equal(get('wifiConfirm').hidden,true);
  assert.equal(records.get('rsh-station-wifi'),receipt);
  respond=()=>ready;
  await ui.wifiAction('wifi_status');
  assert.equal(get('wifiConfirm').hidden,false);
  advance(5000);
  assert.equal(get('wifiConfirm').hidden,true);
  assert.equal(get('wifiCancelTrial').hidden,true);
  assert.match(get('wifiTrialState').textContent,/已到期.*查询原进度/);
  assert.equal(records.get('rsh-station-wifi'),receipt);
  const count = commands.length;
  await ui.wifiAction('wifi_confirm');
  assert.equal(commands.length,count);

  // The write gate independently checks the deadline if the browser throttles timers.
  await ui.wifiAction('wifi_status');
  now += 5001;
  await ui.wifiAction('wifi_cancel');
  assert.equal(commands.at(-1).op,'wifi_connect_status');
  assert.equal(get('wifiCancelTrial').hidden,true);
  respond=()=>({...ready,state:'saved',expires_in_seconds:0});
  await ui.wifiAction('wifi_status');
  assert.equal(get('wifiTrialState').textContent,'已保存');
  assert.equal(records.size,0);
  assert.equal(timers.size,0);
}
console.log('PASS Wi-Fi lost control replies require querying the original receipt, and expiry disables writes');

{
  const {ui,get}=fixture();
  const actions=[];
  Object.assign(ui,{activePage:'phone',listNotice:{},callTest:{running:false},smsManager:{uncertain:true},
    records:{execute:async(kind,all)=>{actions.push([kind,all]);return '完成';}}});
  await assert.rejects(ui.runRecordAction('sms',false),/核对/);
  await assert.rejects(ui.runRecordAction('trash',true),/核对/);
  await ui.runRecordAction('call',false);await ui.runRecordAction('call',true);
  assert.deepEqual(actions,[['call',false],['call',true]]);
  assert.equal(get('callRecordsState').textContent,'完成');
}
console.log('PASS pending SMS review blocks SMS writes without blocking call records');

const phases = ['operation','policy','refresh'];
for (const hold of phases) {
  const {ui,calls,gate} = fixture(hold);
  ui.onPage = () => calls.push('route');
  const login = ui.afterLogin();
  await turn();
  assert.equal(calls.at(-1),hold);
  ui.real = false;
  ui.viewEpoch++;
  gate.resolve({type:'sms'});
  await login;
  assert.deepEqual(calls, phases.slice(0,phases.indexOf(hold)+1));
  assert.equal(ui.pendingOperation ?? null,null);
}
{
  const {ui,calls,gate} = fixture('refresh');
  ui.onPage = () => calls.push('route');
  const old = ui.afterLogin();
  await turn();
  ui.viewEpoch++; // a new session is active while the previous response arrives
  gate.reject(Error('stale'));
  await old;
  assert.deepEqual(calls,phases);
  await assert.rejects(ui.afterLogin(),/stale/); // errors in the active session remain visible
}
{
  const {ui,calls} = fixture();
  ui.onPage = () => calls.push('route');
  await ui.afterLogin();
  assert.deepEqual(calls,[...phases,'phone','poll','route']);
}
console.log('PASS workspace login ignores stale receipts, policy and refresh completions without restarting polling');

{
  const {ui,get}=fixture();
  const reading = {
    available:true, devices:[{kind:'cellular',state:'100 (connected)',apn:'internet'}],
    rx_bytes_per_second:1250000,tx_bytes_per_second:0
  };
  ui.line={status:'ready',own_number:'+12025550123',
    radio:{operator:'CHN-UNICOM',signal_percent:81,access_technologies:['lte']}};
  ui.renderDeviceLine(ui.line);
  ui.renderDeviceAddress('[2001:db8::1]');
  ui.renderDeviceNetwork(reading);
  assert.equal(get('topbarAddressLabel').textContent,'设备 IP');
  assert.equal(get('topbarAddress').textContent,'[2001:db8::1]');
  assert.equal(get('topbarLineNumber').textContent,'+12025550123');
  for (const own_number of ['13800000000','8613800000000','+8613800000000']) {
    ui.renderDeviceLine({...ui.line,own_number});
    assert.equal(get('topbarLineNumber').textContent,'+86 138 0000 0000');
  }
  for (const [digits,expected] of [
    ['8613800000000','+86 138 0000 0000'],
    ['85250001234','+852 5000 1234'],
    ['351910000123','+351 910 000 123']
  ]) {
    for (const prefix of ['', '+', '00']) {
      const own_number=prefix+digits;
      const line=Object.freeze({...ui.line,own_number});
      ui.renderDeviceLine(line);
      assert.equal(get('topbarLineNumber').textContent,expected);
      ui.renderDeviceLine({...line,status:'locked'});
      assert.equal(get('topbarLineNumber').textContent,'号码未提供');
    }
  }
  for (const own_number of ['10010','+85212345','910000123','50001234','+12025550123']) {
    ui.renderDeviceLine({...ui.line,own_number});
    assert.equal(get('topbarLineNumber').textContent,own_number);
  }
  for (const [band,label] of [[3,'4G FDD-LTE'],[41,'4G TD-LTE'],[null,'4G LTE'],[32,'4G LTE']]) {
    const format = new vm.Script(source.replace(/^import .*;$/gm,'').replace(/^export /gm,'') + '\nnetworkTechnology;').runInNewContext();
    assert.equal(format({access_technologies:['lte'],serving_cell:{channel_derived:{band}}}),label);
    assert.equal(format({access_technologies:['lte'],serving_cell:{available:false,channel_derived:{band}}}),'4G LTE');
  }
  assert.equal(get('topbarOperator').textContent,'中国联通');

  for (const [operator,operator_code,expected] of [
    ['CHN-CT','46011','中国电信'],
    ['CHN-CMCC','46000','中国移动'],
    ['Vodafone PT','26801','沃达丰'],
    ['Club','45400','Club']
  ]) {
    const cellular = {...ui.line.radio,operator,operator_code};
    ui.line = {...ui.line,radio:cellular};
    ui.renderDeviceNetwork({...reading,cellular});
    ui.renderCellular({...reading,cellular});
    assert.equal(get('topbarOperator').textContent,expected);
    assert.equal(get('.signal-meta>div:nth-child(2) strong').textContent,expected);
    assert.equal(get('simOperator').textContent,expected);
  }
  assert.equal(get('topbarDataLabel').textContent,'4G 数据');
  assert.equal(get('deviceTopbar').dataset.dataState,'on');
  assert.equal(get('topbarDataRx').textContent,'10.00 Mbps');
  assert.equal(get('topbarDataTx').textContent,'0 bps');
  assert.equal(get('topbarDataRates').hidden,false);

  const ims={...reading,devices:[{...reading.devices[0],apn:'IMS'}]};
  ui.renderDeviceNetwork(ims);
  assert.equal(get('topbarDataState').textContent,'数据关闭');
  assert.equal(get('topbarDataRates').hidden,true);
  ui.renderDeviceNetwork({...reading,devices:[...ims.devices,{kind:'cellular',state:'100 (connected)'}]});
  assert.equal(get('deviceTopbar').dataset.dataState,'unknown');
  assert.equal(get('topbarDataRx').textContent,'—');

  const cellular={kind:'cellular',state:30,managed:true};
  ui.renderDeviceNetwork(null,{schema:1,cellular_enabled:true,devices:[cellular]});
  assert.equal(get('topbarDataState').textContent,'数据关闭');
  ui.renderDeviceNetwork(null,{schema:1,cellular_enabled:true,devices:[{...cellular,state:100}]});
  assert.equal(get('deviceTopbar').dataset.dataState,'unknown');
  ui.renderDeviceNetwork(null,{schema:1,cellular_enabled:false,devices:[]});
  assert.equal(get('topbarDataState').textContent,'数据关闭');
  ui.renderDeviceNetwork({available:false,policy:{enabled:false}});
  assert.equal(get('deviceTopbar').dataset.dataState,'unknown');

  ui.line={status:'absent',own_number:'+12025550123'};
  ui.renderDeviceLine(ui.line);
  ui.renderDeviceNetwork({...reading,devices:[],cellular:{operator:'CHN-UNICOM',signal_percent:81}});
  assert.equal(get('topbarLineNumber').textContent,'号码未提供');
  assert.equal(get('topbarOperator').textContent,'未知');
  ui.renderDeviceAddress('modem.example',{connected:true,ipv4:'192.0.2.10'});
  assert.equal(get('topbarAddressLabel').textContent,'设备 IP');
  assert.equal(get('topbarAddress').textContent,'192.0.2.10');
  assert.match(get('topbarAddress').title,/modem\.example/);
  ui.renderDeviceAddress('10.55.0.1',{connected:true,ipv4:'192.0.2.10'});
  assert.equal(get('topbarAddress').textContent,'10.55.0.1');
  for (const wifi of [{connected:true,ipv4:'999.0.2.10'},{connected:false,ipv4:'192.0.2.10'},null]) {
    ui.renderDeviceAddress('modem.example',wifi);
    assert.equal(get('topbarAddressLabel').textContent,'访问地址');
    assert.equal(get('topbarAddress').textContent,'modem.example');
  }
}
console.log('PASS header IP, own-number and modem observations; ordinary data excludes IMS and distinguishes unavailable');


{
  for (const slow of ['line_status','network_diagnostics']) {
    const {ui,gate}=fixture(null);
    const published=[];
    ui.statusGeneration=0;
    ui.renderLine=ui.renderSystem=ui.renderNetwork=ui.renderDeviceNetwork=()=>{};
    ui.renderCallStatus=value=>{ui.callRevision=(ui.callRevision||0)+1;published.push(value);};
    ui.api.auth=async ({op}) => op===slow ? gate.promise : {op,schema:1,available:true};
    const reading=ui.refreshStatus();
    await turn();
    assert.equal(published.length,slow==='line_status'?0:1);
    ui.renderCallStatus({op:'newer'});
    gate.resolve({available:true});
    await reading;
    assert.equal(published.at(-1).op,'newer','slow '+slow+' must not revert phone state');
  }
  const {ui}=fixture(null);
  delete ui.refreshAll;
  ui.refreshStatus=ui.refreshLists=()=>{};
  ui.activePage='forwarding';
  let reads=0;
  ui.forwardPanel={view:{},refresh:()=>{reads++;}};
  await ui.refreshAll();
  assert.equal(reads,1);
}
console.log('PASS slow refresh cannot override phone state or discard a forwarding draft');

{
  const timers = new Map();
  let time = 0, reads = 0;
  const {ui,get,gate}=fixture(null,Date,{setTimeout:(cb,ms)=>{timers.set(++time,{cb,ms});return time;},clearTimeout:id=>timers.delete(id)});
  const good={available:true,configuration_api:true,service_management_api:true,service_action:'completed',
    process_state_verified:true,enabled:true,state:'running',delivery_api:true,generation:2,queued:0,in_flight:0,unknown:0,failed:0};
  ui.forwardPanel.view={enabled:false};
  ui.api.token='fixture';
  let response=good;
  ui.api.auth=async ({op})=>{reads++;assert.equal(op,'forwarding_status');return response;};
  const state=()=>get('overviewForwardState').textContent;
  const detail=()=>get('overviewForwardDetail').textContent;
  const healthy=()=>get('overviewForward').dataset.state==='online';
  await ui.readForwardingHealth();
  assert.equal(reads,1);
  assert.equal(healthy(),true);
  assert.equal(state(),'运行中');
  assert.match(detail(),/队列为空/);
  assert.doesNotMatch(detail(),/送达/);
  assert.equal(get('healthForwarding').textContent,state());
  assert.equal(timers.size,1);
  await ui.readForwardingHealth(true);
  assert.equal(reads,1,'background reads are throttled');
  const expiry=[...timers.values()][0];
  assert.ok(expiry.ms<=30000);
  expiry.cb();
  assert.equal(healthy(),false);
  assert.equal(state(),'待刷新');
  assert.equal(reads,1);
  for(const partial of [{available:false},{delivery_api:false},{service_action:'failed'},{process_state_verified:false},
    {enabled:null},{state:'awaiting_service'},{generation:-1},{quick_test_active:true},{service_management_api:false}]){
    response={...good,...partial};
    await ui.readForwardingHealth();
    assert.equal(healthy(),false,JSON.stringify(partial));
    assert.doesNotMatch(state(),/运行中|已关闭/);
  }
  response={...good,failed:2,unknown:1};
  await ui.readForwardingHealth();
  assert.equal(state(),'待核对');
  assert.match(detail(),/失败 2.*结果不明 1/);
  response={...good,queued:2,in_flight:1};
  await ui.readForwardingHealth();
  assert.match(detail(),/待发 2.*递送中 1/);
  const alerts=[];
  ui.toast=msg=>alerts.push(msg);
  response={...good,queued:1,oldest_pending_seconds:299};
  await ui.readForwardingHealth();
  assert.equal(healthy(),true);
  response={...response,oldest_pending_seconds:300,last_confirmed_at:1781481600};
  await ui.readForwardingHealth();
  await ui.readForwardingHealth();
  assert.equal(state(),'转发积压');
  assert.match(detail(),/5 分钟/);
  assert.match(get('overviewForwardReceipt').textContent,/通道确认/);
  assert.equal(alerts.length,1);
  response=good;
  await ui.readForwardingHealth();
  assert.equal(get('overviewForwardReceipt').hidden,true);
  response={...good,queued:null};
  await ui.readForwardingHealth();
  assert.doesNotMatch(detail(),/队列为空/);
  response={...good,enabled:false,delivery_api:false,state:'disabled'};
  await ui.readForwardingHealth();
  assert.equal(state(),'已关闭');
  response=gate.promise;
  const delayed=ui.readForwardingHealth();
  ui.resetForwardingHealth();
  response={available:false};
  await ui.readForwardingHealth();
  gate.resolve(good);
  await delayed;
  assert.equal(state(),'读取失败');
  assert.equal(healthy(),false);
  response=good;
  ui.fwNextRead=0;
  await ui.readForwardingHealth(true);
  assert.equal(state(),'运行中');
  const previous=reads;
  ui.phone.managing=true;
  await ui.readForwardingHealth();
  assert.equal(reads,previous);
  ui.phone.managing=false;
  ui.api.auth=()=>{throw Error('private diagnostic');};
  await ui.readForwardingHealth();
  assert.equal(state(),'读取失败');
  assert.doesNotMatch(detail(),/private/);
  const flushRetry=async pending=>{
    await new Promise(resolve=>setImmediate(resolve));
    const retry=[...timers].find(([,item])=>item.ms===750);
    assert.ok(retry);
    timers.delete(retry[0]); retry[1].cb();
    await pending;
  };
  let tries=0;
  ui.api.auth=async ({op})=>{
    assert.equal(op,'forwarding_status');
    if (++tries===1) throw Object.assign(Error(),{coreCode:'busy'});
    return good;
  };
  await flushRetry(ui.readForwardingHealth());
  assert.equal(tries,2); assert.equal(state(),'运行中');
  ui.api.auth=async ()=>{tries++;throw Object.assign(Error(),{status:503});};
  await flushRetry(ui.readForwardingHealth());
  assert.equal(tries,4); assert.equal(state(),'暂未更新'); assert.ok(!healthy());
  const interrupted=ui.readForwardingHealth();
  await new Promise(resolve=>setImmediate(resolve));
  ui.resetForwardingHealth();
  await flushRetry(interrupted);
  assert.equal(tries,5); assert.equal(state(),'待刷新');
  ui.api.auth=async ()=>{tries++;throw Object.assign(Error(),{coreCode:'denied'});};
  await ui.readForwardingHealth();
  assert.equal(tries,6); assert.match(detail(),/权限/);
  ui.api.auth=async ()=>{tries++;throw Object.assign(Error(),{status:429});};
  await ui.readForwardingHealth();
  assert.equal(tries,7); assert.equal(state(),'暂未更新');
  assert.ok(![...timers.values()].some(t=>t.ms===750),'a rate limit must not schedule a retry');
}
console.log('PASS manual forwarding check distinguishes verified service, unknown receipts and expiry');

{
  const {ui,get}=fixture(null);
  Object.assign(ui,{statusGeneration:0,renderSystem(){},renderDeviceNetwork(){},renderCallStatus(){},
    renderLine(line){this.line=line;},renderNetwork(sample){this.registration=sample.registration;}});
  for(const [registration,control_api,label] of [
    ['home',true,'可控制'],['roaming',undefined,'待确认'],['roaming-sms-only',true,'仅短信'],
    ['searching',true,'待确认'],['denied',true,'待确认'],['home',false,'仅只读']]){
    ui.api.auth=async ({op})=>({system_status:{schema:1},line_status:{status:'ready',line:1},
      network_diagnostics:{available:true,registration},call_status:{available:true,control_api}})[op];
    await ui.refreshStatus();
    assert.equal(get('healthCall').textContent,label);
  }
}
console.log('PASS registered, SMS-only, denied and missing call control evidence are distinguished');

// Simulate an otherwise successful refresh whose network diagnostics lag behind.
const start = Date.UTC(2026,1,1,6,0,10);
let now = start;
class TestClock extends Date {
  constructor(...args) { super(...(args.length ? args : [now])); }
  static now() { return now; }
}
const time = at => new Date(at).toLocaleTimeString('zh-CN',{hour12:false});
{
  const {ui,get,gate} = fixture(null,TestClock);
  ui.statusGeneration = 0;
  const events = [];
  ui.emit = message => events.push(message);
  ui.renderLine = ui.renderCallStatus = ui.renderNetwork = ui.drawHardwareTrend = () => {};
  let fail = false;
  ui.api.auth = async ({op}) => {
    if (op==='system_status') {
      if (fail) throw Error('offline');
      return {schema:1,uptime_seconds:60,model:'fixture',kernel:'fixture-kernel',firmware_version:'0.1.0',firmware_epoch:171,
        cpu_busy_ticks:100,cpu_total_ticks:400,temperature_c:39,data_storage_total_bytes:4000,data_storage_free_bytes:3000,
        storage_total_bytes:4000,storage_free_bytes:4000,wifi:{connected:true,ipv4:'192.0.2.10'}};
    }
    if (op==='network_diagnostics') return gate.promise;
    return {};
  };
  const reading = ui.refreshStatus();
  await turn();
  assert.equal(get('settingsTemperature').textContent,'39 °C','hardware is published during a stalled network read');
  assert.equal(get('topbarAddress').textContent,'192.0.2.10');
  assert.equal(get('syncTime').textContent,'更新中…');
  now += 12000;
  gate.resolve({available:true});
  await reading;
  const boot = get('.hero-footer span:nth-child(2) strong');
  assert.equal(boot.textContent,new Date(start-60000).toLocaleString('zh-CN'));
  for (const id of ['perfTime','settingsSample']) assert.equal(get(id).textContent,'采样于 '+time(start));
  assert.equal(get('hwKernel').textContent,'fixture-kernel');
  assert.equal(get('settingsRelease').textContent,'固件 1.171');
  assert.equal(get('settingsVersion').textContent,'固件 1.171');
  assert.match(get('heroSystem').textContent,/固件 1\.171/);
  assert.doesNotMatch(get('heroSystem').textContent,/0\.1\.0|软件 v/);
  assert.equal(get('hwVersion').textContent,'固件 1.171');
  assert.equal(get('settingsDeviceReading').textContent,'已读取');
  assert.equal(get('settingsTemperature').textContent,'39 °C');
  for(const [name,value] of [['Cpu','采样中'],['Memory','—'],['Storage','0%'],['Data','25%']]){
    assert.equal(get('settings'+name).querySelector('strong').textContent,value);
    assert.equal(get('perf'+name).querySelector('strong').textContent,value);
    assert.equal(get('hw'+name).textContent,value);
  }
  assert.equal(get('hwCpuState').textContent,'暂无读数');
  assert.equal(get('hwMemoryState').textContent,'暂无读数');
  assert.equal(get('hwStorageState').textContent,'0\u00a0B / 4.00\u00a0KB\n可用 4.00\u00a0KB');
  assert.equal(get('hwDataState').textContent,'1.00\u00a0KB / 4.00\u00a0KB\n含系统预留 · 可用 3.00\u00a0KB');
  assert.equal(get('settingsData').querySelector('.performance-usage').textContent,'1.00\u00a0KB / 4.00\u00a0KB');
  fail = true;
  await ui.refreshStatus();
  assert.equal(boot.textContent,'—');
  assert.equal(get('hwUptime').textContent,'—');
  assert.equal(get('perfTime').textContent,'设备读数更新失败');
  for(const id of ['hwModel','hwKernel','hwOs','hwVersion'])assert.equal(get(id).textContent,'—');
  assert.equal(get('settingsRelease').textContent,'固件待读取');
  assert.equal(get('topbarAddress').textContent,'modem.example');
  assert.equal(get('settingsVersion').textContent,'暂未读取到版本。');
  assert.equal(get('settingsDeviceReading').textContent,'读数不可用');
  assert.equal(get('settingsTemperature').textContent,'—');
  const data = get('settingsData');
  assert.equal(data.querySelector('strong').textContent,'—');
  assert.equal(data.querySelector('.performance-usage').hidden,true);
  assert.equal(data.querySelector('.performance-usage').textContent,'');
  assert.equal(data.querySelector('small').textContent,'更新失败');
  assert.equal(get('hwDataState').textContent,'更新失败');
  await ui.refreshStatus();
  assert.deepEqual(events,['状态更新失败：硬件']);
  fail = false;
  await ui.refreshStatus();
  await ui.refreshStatus();
  assert.deepEqual(events,['状态更新失败：硬件','设备状态已恢复更新']);
}
console.log('PASS hardware publishes ahead of slow network reads, failures clear readings, and status events mark changes only');

const processes = pid => ({processes:[{pid,name:'fixture',state:'R',resident_bytes:512}]});
{
  const {ui,get,table} = fixture();
  ui.api.auth = async () => processes(1);
  ui.onPage('processes');
  await turn();
  assert.equal(get('processRows').children.length,1);
  ui.api.auth = async () => { throw Error('offline'); };
  await ui.readProcesses();
  get('processFilter').value = 'fixture';
  ui.renderProcesses();
  assert.equal(get('processState').textContent,'offline');
  assert.equal(get('processRows').children.length,0);
  assert.equal(table.hidden,true);
  assert.equal(get('processRefresh').disabled,false);
  ui.api.auth = async () => processes(2);
  await ui.readProcesses();
  assert.equal(table.hidden,false);
  assert.equal(ui.processes[0].pid,2);
}
{
  now = start;
  const {ui,get,gate} = fixture(null,TestClock);
  delete ui.refreshAll; // Exercise the real top bar action without unrelated requests.
  ui.refreshStatus = ui.refreshLists = async () => {};
  let reads = 0;
  ui.api.auth = ({op}) => {
    assert.equal(op,'process_list');
    return ++reads===1 ? processes(1) : gate.promise;
  };
  await ui.refreshAll();
  assert.equal(reads,0);
  ui.onPage('processes');
  await turn();
  assert.equal(ui.processes[0].pid,1);
  now += 6000;
  const first = ui.refreshAll();
  await ui.refreshAll();
  assert.equal(reads,2);
  gate.resolve({...processes(2),truncated:true});
  await first;
  assert.equal(ui.processes[0].pid,2);
  const sample = '采样于 '+time(now);
  assert.ok(get('processState').textContent.endsWith(sample));
  now += 10000;
  get('processFilter').value = 'absent';
  ui.renderProcesses();
  assert.ok(get('processState').textContent.includes('已返回的 1 个进程中无匹配 · 设备列表已截断'));
  assert.ok(get('processState').textContent.endsWith(sample));
  get('processFilter').value = '';
  ui.renderProcesses();
  assert.equal(get('processRows').children.length,1);
  assert.equal(get('processState').textContent,'显示 1 个进程 · 设备列表已截断 · '+sample);
}
console.log('PASS top bar refreshes visible processes once and preserves truncation and sample time across searches');
for (const failed of [false,true]) {
  const {ui,get,table} = fixture(), old = deferred(), latest = deferred();
  let reads = 0;
  ui.api.auth = ({op}) => {
    assert.equal(op,'process_list');
    return (++reads === 1 ? old : latest).promise;
  };
  ui.onPage('processes');
  await ui.readProcesses();
  assert.equal(reads,1);
  ui.onPage('overview');
  ui.onPage('processes');
  assert.equal(reads,2);
  if (failed) old.reject(Error('stale'));
  else old.resolve(processes(3));
  await turn();
  assert.equal(table.hidden,true);
  assert.equal(get('processRefresh').disabled,true);
  assert.match(get('processState').textContent,/正在读取/);
  latest.resolve(processes(4));
  await turn();
  assert.equal(ui.processes[0].pid,4);
  assert.equal(get('processRefresh').disabled,false);
  ui.onPage('overview');
  assert.equal(get('processRows').children.length,0);
}
console.log('PASS workspace process failures clear stale rows and earlier visits cannot overwrite a new read');

const workspaceApp = await readFile(new URL('../crates/edge/src/web/workspace/app.js',import.meta.url),'utf8');
// Run the shipped inbox renderer and controller together without booting unrelated panels.
const inboxView = new vm.Script(workspaceApp.slice(workspaceApp.indexOf('  function messageRow('),
  workspaceApp.indexOf('  function renderCalls(')) + '\n({clearMessage,renderMessages})', {filename:'app.js'});
for (const loading of [false,true]) {
  const {ui,get,gate} = fixture();
  const $ = selector => get(selector.replace(/^#/,''));
  const classes = new Set(['show-detail']);
  $('#messagesWorkspace').classList.remove = name => classes.delete(name);
  $('#messageList').querySelectorAll = $('#recentMessages').querySelectorAll = $('#smsOtpList').querySelectorAll = () => [];
  const row = {id:'selected',from:'Fixture',body:'',preview:'',read:true};
  const messages = [row];
  const view = {$,messages,integration:ui,activeMessageId:row.id,messageFilter:'all',summaryFilter:'sms',
    escapeHtml:String,icon:() => ''};
  Object.assign(ui,inboxView.runInNewContext(view),{
    activePage:'messages', messageDetailGeneration:0, listNotice:{sms:''},
    smsManager:{selected:row.id,select(id){this.selected=id;}},
    getMessages:() => messages,mapMessage:message => message,
    renderRecordActions:() => ui.renderMessages()
  });
  ui.api.auth = () => gate.promise;
  const panel = $('#messageDetail');
  panel.innerHTML = '<button data-message-back>Back</button>';
  const pending = loading ? ui.openMessage(row.id) : null;
  const generation = ui.messageDetailGeneration;
  ui.applyInbox({messages:[row],total:1});
  assert.equal(classes.has('show-detail'),true);
  assert.match(panel.innerHTML,/data-message-back/);
  assert.equal(ui.messageDetailGeneration,generation);
  // A background refresh removes the selected row, with or without other rows left.
  const remaining = loading ? [{...row,id:'other'}] : [];
  ui.applyInbox({messages:remaining,total:remaining.length});
  assert.equal(classes.has('show-detail'),false);
  assert.equal(view.activeMessageId,null);
  assert.equal(ui.smsManager.selected,null);
  assert.equal($('#smsSelectionActions').hidden,true);
  assert.equal(ui.messageDetailGeneration,generation+1);
  assert.match($('#messageList').innerHTML,loading ? /data-message="other"/ : /empty-state/);
  if (pending) {
    gate.resolve({summary:{id:row.id},text:'stale'});
    await pending;
  }
  assert.match(panel.innerHTML,/请选择一条短信/);
}
console.log('PASS inbox refresh exits mobile detail when a selected or loading message disappears');

{
  const {ui,get,gate}=fixture();
  const $=selector=>get(selector.replace(/^#/,''));
  const messages=[], reads=[];
  const id=n=>'00000000-0000-4000-8000-'+String(n).padStart(12,'0');
  const row=n=>({id:id(n),from:'Fixture',preview:'',body:'',read:true});
  const inbox=(version,head=20,db='store')=>({messages:Array.from({length:16},(_,i)=>row(head-i)),
    total:head,visibility_seq:version,cursor:{db_epoch:db,seq:String(head-15)}});
  const otp=(version,n,db='store')=>({messages:[{...row(n),otp_code:'123456'}],
    cursor:{db_epoch:db,seq:String(n)},has_more:true,visibility_seq:version});
  let page=inbox('7'), codes=otp('7',4);
  const view={$,messages,integration:ui,activeMessageId:null,messageFilter:'otp',summaryFilter:'sms',
    escapeHtml:String,icon:()=>'',document:{createElement:()=>get('notice')}};
  get('trashCard').hidden=true;
  get('messagesWorkspace').classList.remove=()=>{};
  for (const name of ['messageList','recentMessages','smsOtpList']) get(name).prepend=()=>{};
  Object.assign(ui,inboxView.runInNewContext(view),{
    activePage:'messages',messageDetailGeneration:0,listGeneration:0,listNotice:{sms:''},smsRead:new Set(),olderPages:{sms:[],call:[]},
    smsManager:{otpFolderApi:true,permissions:async()=>true,select(v){this.selected=v;}},
    getMessages:()=>messages,mapMessage:m=>m,renderRecordActions:()=>ui.renderMessages(),
    applyCalls(){},renderServiceHealth(){}
  });
  ui.api.auth=async c=>{
    if(c.op==='inbox_recent') return page;
    if(c.op==='calls_recent') return {calls:[],total:0};
    assert.equal(c.op,'sms_otp_recent');
    reads.push(c);
    return c.before?gate.promise:codes;
  };
  await ui.refreshLists();
  assert.equal(reads.length,1);
  assert.match(get('smsOtpList').innerHTML,/123456/);
  view.activeMessageId=id(4);
  ui.smsManager.select(id(4));
  get('messageDetail').innerHTML='old detail';
  const pending=ui.readSmsOtp(true);
  await turn();
  const count=reads.length;
  // A delete and restore outside page one keep the total, head and cursor unchanged.
  page=inbox('9');
  codes=otp('9',3);
  await ui.refreshLists();
  await turn();
  assert.equal(view.activeMessageId,null,'removed OTP detail remained visible');
  assert.equal(ui.smsManager.selected,null);
  assert.doesNotMatch(get('messageDetail').innerHTML,/old detail/);
  assert.match(get('smsOtpList').innerHTML,new RegExp(id(3)));
  assert.doesNotMatch(get('messageList').innerHTML,new RegExp(id(4)));
  gate.resolve(otp('7',2));
  await pending;
  assert.equal(reads.length,count+1);
  assert.equal(get('moreOtpMessages').disabled,false);
  await ui.refreshLists();
  assert.equal(reads.length,count+1,'unchanged poll reloaded OTP');
  page=inbox('9',21);
  codes=otp('9',21);
  await ui.refreshLists();
  await turn();
  assert.equal(ui.smsOtp.rows[0].id,id(21));
  page=inbox('9',21,'replaced');
  codes=otp('9',1,'replaced');
  await ui.refreshLists();
  await turn();
  assert.equal(ui.smsOtp.rows[0].id,id(1));
  const late=deferred();
  codes=late.promise;
  const old=ui.readSmsOtp();
  await turn();
  ui.listReadFailed('sms',{httpStatus:403});
  late.resolve(otp('9',1,'replaced'));
  await old;
  assert.equal(ui.smsOtp,null);
  assert.equal(ui.smsOtpJob,null);
  assert.equal(get('moreOtpMessages').hidden,true);
  assert.equal(messages.length,0);
  assert.doesNotMatch(get('smsOtpList').innerHTML,/123456/);
  ui.listNotice.sms='';
  codes=otp('9',1,'replaced');
  await ui.refreshLists();
  await turn();
  assert.equal(ui.smsOtp.rows[0].id,id(1));
  codes=otp('7',2,'replaced');
  await ui.readSmsOtp();
  assert.equal(ui.smsOtp,null,'mismatched inbox and OTP snapshots were mixed');
  codes=otp('9',5,'replaced');
  await ui.refreshLists();
  assert.equal(ui.smsOtp.rows[0].id,id(5),'failed OTP read should recover on next poll');
  const overlap=deferred();
  page=overlap.promise;
  const poll=ui.refreshLists();
  page=inbox('9',22,'replaced');
  codes=otp('9',22,'replaced');
  const manual=ui.refreshLists(false,true);
  const repeated=ui.refreshLists(false,true);
  const before=reads.length;
  overlap.resolve(inbox('9',21,'replaced'));
  await Promise.all([poll,manual,repeated]);
  assert.equal(messages[0].id,id(22),'manual refresh must fetch a newer inbox after an older poll');
  assert.equal(ui.smsOtp.rows[0].id,id(22));
  assert.equal(reads.length,before+1,'manual refresh during poll should read OTP once');
  ui.api.auth=async()=>{throw Object.assign(Error('denied'),{coreCode:'denied'});};
  await ui.readSmsOtp();
  assert.equal(ui.smsOtp,null);
  assert.equal(messages.length,0);
  assert.match(ui.listNotice.sms,/无权读取/);
  assert.equal(get('moreOtpMessages').disabled,false);
  assert.equal(get('moreOtpMessages').hidden,true);
  await ui.readSmsOtp();
  assert.equal(ui.smsOtp,null);
}
console.log('PASS SMS and OTP poll sync, equal totals, late pages, read denial, store replacement and recovery');

// Exercise the same cumulative byte decoder and SVG gap logic as the workspace.
{
  const {TrafficSamples,plot,rate} = new vm.Script(
    source.replace(/^import .*;$/gm, '').replace(/^export /gm, '') + '\n({TrafficSamples,plot,rate});'
  ).runInNewContext();
  const traffic = new TrafficSamples();
  const base = 9007199254740992n;
  const counters = (at,offset,changes={}) => ({
    at_ms:at,ifindex:3,link_generation:0,rx_bytes:String(base+BigInt(offset)),
    tx_bytes:'18446744073709551615',...changes
  });
  const read = (wifi_counters,expected,cellular=false) => {
    traffic.append({available:cellular,wifi_counters,rx_bytes_per_second:1250000,tx_bytes_per_second:625000});
    assert.deepEqual([...traffic.wifi.at(-1)],expected);
    assert.equal(traffic.cellular.at(-1)[0],cellular ? 1250000 : null);
  };
  const gap=[null,null];
  read(counters(0,0),gap);
  read(counters(5000,1),[0.2,0]);
  assert.equal(traffic.source,'wifi');
  read(counters(10000,6),[1,0],true);
  assert.equal(traffic.dual,true);
  traffic.preferred='cellular';
  assert.equal(traffic.source,'cellular');
  read(counters(15000,1),gap); // counter reset
  read(counters(20000,11),[2,0]);
  read(counters(25000,11),[0,0]);
  const path=plot(traffic.wifi.map(row=>row[0]),{width:700,top:10,bottom:158,min:0,max:2});
  assert.equal(path.line.split('M').length,3);
  assert.equal(path.area.split('Z').length,3);
  for (const sample of [
    counters(30000,15,{link_generation:1}),counters(35000,16,{link_generation:1,ifindex:4}),
    counters(0,0,{link_generation:1,ifindex:4}),counters(5000,2),
    counters(5001,4),counters(5001,8),counters(25000,10),null
  ]) read(sample,gap);
  for (const bad of [
    {ifindex:0},{link_generation:-1},{at_ms:NaN},{rx_bytes:'18446744073709551616'},
    {rx_bytes:12},{tx_bytes:'-2'},{rx_bytes:'1.2'},{rx_bytes:''}
  ]) {
    read(counters(0,0),gap);
    read(counters(5000,10,bad),gap);
    assert.equal(traffic.previous,null);
    assert.equal(traffic.dual,false);
  }
  for(let n=0;n<65;n++) read(counters(n*5000,n*5),n?[1,0]:gap);
  assert.equal(traffic.wifi.length,60);
  assert.equal(traffic.cellular.length,60);
  assert.equal(rate(null),'—');
  assert.equal(rate(0),'0 bps');
  assert.equal(rate(0.01),'<1 bps');
  assert.equal(rate(1250),'10.0 kbps');
  assert.equal(rate(1250000),'10.00 Mbps');
}
console.log('PASS independent Wi-Fi and cellular rates, exact counters, reconnects, missing samples and bounded history');

{
  const {ui,get,gate} = fixture();
  const sample = {schema:1,available:true,raw:true,raw_enabled:false,nmea:true,nmea_enabled:false,
    unmanaged:false,unmanaged_enabled:false,refresh_seconds:30};
  let reads=0;
  ui.api.auth=async ({op})=>{
    assert.equal(op,'gnss_status');
    return ++reads===1?gate.promise:sample;
  };
  ui.onPage('gnss');
  await ui.readGnss();
  assert.equal(reads,1);
  assert.equal(get('gnssRefresh').disabled,true);
  ui.onPage('overview');
  ui.onPage('gnss');
  await turn();
  assert.equal(get('gnssRefresh').disabled,false);
  gate.resolve({...sample,raw_enabled:true});
  await turn();
  assert.equal(get('gnssRaw').textContent,'未开启');
  assert.equal(get('gnssInterval').textContent,'30 秒');
  ui.api.auth=async()=>({...sample,unmanaged:true,unmanaged_enabled:true,refresh_seconds:0});
  await ui.readGnss();
  assert.equal(get('gnssExternalRow').hidden,false);
  assert.equal(get('gnssExternal').textContent,'已开启');
  assert.equal(get('gnssInterval').textContent,'每次上报');
  ui.api.auth=async()=>({...sample,raw:false,raw_enabled:true});
  await ui.readGnss();
  assert.equal(get('gnssCard').dataset.state,'unknown');
  assert.equal(get('gnssExternalRow').hidden,true);
  assert.equal(get('gnssInterval').textContent,'—');
}
console.log('PASS GNSS read coalescing, ignored late replies, unmanaged source and contradictory masks');
{
  const {ui,get}=fixture(null,TestClock);
  ui.drawHardwareTrend=()=>{};
  const mib=1048576;
  const sample={build_epoch:191,app_storage_total_bytes:128*mib,app_storage_free_bytes:48*mib};
  for(const [used,label] of [[0,'0%'],[1,'<1%'],[9,'<1%'],[10,'1%'],[990,'99%'],[991,'>99%'],[999,'>99%'],[1000,'100%']]){
    ui.renderSystem({storage_total_bytes:1000,storage_free_bytes:1000-used,
      data_storage_total_bytes:1000,data_storage_used_bytes:used,
      data_storage_free_bytes:1000-used,data_storage_reserved_bytes:0});
    for(const name of ['Storage','Data']){
      assert.equal(get('hw'+name).textContent,label);
      assert.equal(get('perf'+name+' strong').textContent,label);
      assert.equal(get('settings'+name+' strong').textContent,label);
      assert.ok(Math.abs(parseFloat(get('hw'+name+'Bar').style.width)-used/10)<1e-8);
    }
  }
  ui.renderSystem(sample);
  assert.equal(get('settingsRelease').textContent,'固件 1.191');
  assert.equal(get('appSpaceFree').textContent,'48.0 MiB');
  assert.equal(get('appSpaceUsage').style.width,'62.5%');
  assert.equal(get('appSpaceTotal').textContent,'已用和系统预留合计 80.0 MiB / 128.0 MiB');
  assert.equal(get('perfAppFree').textContent,'48.0 MiB');
  assert.equal(get('perfAppBudget').textContent,'扣除 32 MiB 升级预留后剩余 16.0 MiB');
  const exact={...sample,app_storage_used_bytes:64*mib,app_storage_reserved_bytes:16*mib};
  ui.renderSystem(exact);
  assert.equal(get('appSpaceTotal').textContent,'已用 64.0 MiB · 系统预留 16.0 MiB · 共 128.0 MiB');
  for (const prefix of ['appSpace','perfApp']) {
    assert.equal(get(prefix+'Usage').style.width,'50%');
    assert.equal(get(prefix+'Reserved').style.width,'12.5%');
  }
  ui.clearSystemReadings();
  assert.equal(get('perfApp').hidden,true);
  assert.equal(get('settingsRelease').textContent,'固件待读取');
  assert.equal(get('perfTime').textContent,'等待设备采样');
  assert.equal(ui.resources.length,0);
  ui.renderSystem({...exact,app_storage_reserved_bytes:17*mib});
  assert.equal(get('appSpaceReserved').style.width,'0%');
  assert.equal(get('perfAppUsage').style.width,'62.5%');
  assert.match(get('appSpaceTotal').textContent,/合计/);
  assert.equal(get('appSpace').hidden,false);
  for(const free of [32*mib,32*mib-1,29*mib,0]){
    ui.renderSystem({...sample,firmware_epoch:192,app_storage_free_bytes:free});
    assert.equal(get('settingsRelease').textContent,'固件 1.192');
    assert.match(get('appSpaceBudget').textContent,free===32*mib?/已达/:/还差/);
    assert.equal(get('perfAppBudget').textContent,get('appSpaceBudget').textContent);
    if(free===29*mib)assert.match(get('perfAppBudget').textContent,/还差 3.0 MiB/);
  }
  for(const free of [undefined,-1,129*mib,'0',1.2]){
    ui.renderSystem({...sample,app_storage_free_bytes:free});
    assert.equal(get('appSpace').hidden,true);
    assert.equal(get('hwAppSpace').textContent,'—');
  }
  ui.renderSystem(sample);
  ui.renderSystem(null);
  assert.equal(get('appSpace').hidden,true);
  assert.equal(get('appSpaceFree').textContent,'');
  assert.equal(get('perfApp').hidden,true);
  assert.equal(get('perfAppFree').textContent,'');
  assert.equal(get('perfAppBudget').textContent,'');
  assert.equal(get('appSpaceReserved').style.width,'0%');
  assert.equal(get('appSpaceUsage').style.width,'0%');
}
{
  const {ui,get}=fixture(null,TestClock);
  ui.resources=[];
  const temperaturePaths=new Map();
  for (const id of ['hwTempLine','overviewTempLine']) {
    get(id).setAttribute=(name,value)=>{if(name==='d')temperaturePaths.set(id,value);};
  }
  const read=(sec,uptime=sec)=>ui.renderSystem({cpu_busy_ticks:sec*5,cpu_total_ticks:sec*20,
    uptime_seconds:uptime,memory_total_bytes:100,memory_available_bytes:60,temperature_c:sec},start+sec*1000);
  read(1);
  read(6);
  ui.clearSystemReadings();
  assert.equal(get('hwTemp').textContent,'—');
  assert.equal(get('perfMemory strong').textContent,'—');
  assert.equal(get('trendEnd').textContent,'');
  assert.equal(get('trendCpu').textContent,'—');
  assert.equal(get('hwMemoryState').textContent,'等待采样');
  assert.equal(ui.resources.length,0);
  read(1);
  assert.equal(ui.resources.length,1);
  assert.equal(get('trendCursor').disabled,true);
  read(6);
  assert.equal(get('trendCpu').textContent,'25%');
  ui.selectTrend(ui.resources[0]);
  read(11);
  assert.equal(get('trendTemp').textContent,'1 °C');
  assert.equal(get('trendCpu').textContent,'—');
  assert.equal(get('hwTemp').textContent,'11 °C');
  assert.equal(get('trendLive').hidden,false);
  assert.equal(get('trendTime').textContent,'历史 · '+time(start+1000));
  for (let sec=12;sec<=69;sec++) read(sec);
  assert.equal(ui.resources.length,60);
  assert.equal(get('trendTemp').textContent,'69 °C');
  ui.selectTrend(ui.resources[0]);
  ui.setTrendWindow(12);
  assert.equal(ui.trendPoints().length,12);
  assert.equal(get('trendCursor').max,'11');
  assert.equal(get('trendLive').hidden,true);
  assert.equal(get('trendCpuPeak').textContent,'25%');
  assert.equal(get('trendMemoryPeak').textContent,'40%');
  assert.equal(get('trendTempRange').textContent,'58–69 °C');
  ui.selectTrend(ui.trendPoints()[1]);
  ui.setTrendWindow(30);
  assert.equal(get('trendTemp').textContent,'59 °C');
  assert.equal(get('trendTempRange').textContent,'40–69 °C');
  ui.setTrendWindow(999);
  assert.equal(ui.trendPoints().length,30);
  ui.setTrendWindow(60);
  ui.selectTrend(null);
  assert.equal(get('trendLive').hidden,true);
  read(85);
  assert.equal(ui.resources.length,1);
  assert.equal(get('hwCpu').textContent,'采样中');
  read(86);
  ui.renderSystem(null,start+87000);
  assert.equal(get('trendMemory').textContent,'—');
  assert.equal(get('trendTemp').textContent,'—');
  assert.equal(get('hwTempState').textContent,'更新失败 · 历史 85–86 °C');
  assert.ok(temperaturePaths.get('hwTempLine').includes('L'));
  assert.equal(temperaturePaths.get('overviewTempLine'),'');
  ui.renderSystem({uptime_seconds:87},start+87500);
  assert.equal(get('hwTempState').textContent,'暂无读数 · 历史 85–86 °C');
  assert.ok(temperaturePaths.get('hwTempLine').includes('L'));
  read(88,1);
  assert.equal(ui.resources.length,1);
  assert.equal(get('trendCursor').disabled,true);
  assert.equal(get('hwTempState').textContent,'实时采样');
  assert.equal(temperaturePaths.get('hwTempLine'),'');
  read(90,3);
  read(89,4);
  assert.equal(ui.resources.length,1);
  assert.equal(get('trendCpu').textContent,'—');
  ui.renderSystem({temperature_c:9999},start+91000);
  assert.equal(get('hwTemp').textContent,'—');
  assert.equal(get('hwTempState').textContent,'暂无读数');
  assert.equal(ui.resources.at(-1).temp,null);
}
console.log('PASS trend cursor follows the selected reading, expires and clears on gaps, reboot or clock change');
{
  const {ui,get}=fixture(null,TestClock);
  const paths={};
  for(const id of ['hwTrendPath','hwMemoryTrendPath','hwAreaPath','hwTempTrendPath']){
    get(id).setAttribute=(key,value)=>{if(key==='d')paths[id]=value;};
  }
  const axis=get('trendAxis').children=Array.from({length:5},()=>({}));
  const labels=()=>axis.map(tick=>tick.textContent);
  ui.resources=[];
  for(const temp of [-4,-4,null,3,3]){
    ui.drawHardwareTrend(20,35,temp,start+1000*ui.resources.length,true);
  }
  ui.selectTrend(ui.resources[1]);ui.toggleTrendMetric('temp');
  assert.equal(ui.trendSelection,ui.resources[1]);
  assert.equal(get('trendTemp').textContent,'-4 °C');
  assert.equal(paths.hwAreaPath+paths.hwTrendPath+paths.hwMemoryTrendPath,'');
  assert.equal(paths.hwTempTrendPath.split('M').length,3,'no line across missing temperature');
  assert.deepEqual(labels(),['6°C','3°C','0°C','-3°C','-6°C']);
  assert(get('trendCpuDot').hidden&&get('trendMemoryDot').hidden&&!get('trendTempDot').hidden);
  assert(Math.abs(parseFloat(get('trendTempDot').style.top)-80.83)<.01);
  ui.selectTrend(ui.resources[2]);
  assert(get('trendTempDot').hidden);
  assert.match(get('hwTrendState').textContent,/缺失/);
  ui.toggleTrendMetric('cpu');
  assert.deepEqual(labels(),['100%','75%','50%','25%','0%']);
  assert(paths.hwTrendPath&&paths.hwAreaPath&&!paths.hwMemoryTrendPath&&!paths.hwTempTrendPath);
  ui.toggleTrendMetric('memory');
  assert(!paths.hwTrendPath&&!paths.hwAreaPath&&paths.hwMemoryTrendPath&&!paths.hwTempTrendPath);
  ui.toggleTrendMetric('memory');
  assert(paths.hwTrendPath&&paths.hwMemoryTrendPath&&!paths.hwTempTrendPath);
  ui.toggleTrendMetric('temp');ui.setTrendWindow(12);
  for(let i=0;i<12;i++)ui.drawHardwareTrend(30,40,40,start+1000*ui.resources.length,true);
  assert.deepEqual(labels(),['42°C','41°C','40°C','39°C','38°C']);
  assert.equal(get('trendTempDot').style.top,'50%');
  for(let i=0;i<12;i++)ui.drawHardwareTrend(30,40,null,start+1000*ui.resources.length,true);
  assert.equal(labels().join(''),'');
  assert(!paths.hwTempTrendPath&&get('trendTempDot').hidden);
}
console.log('PASS resource chart metric toggles, cursor retention, dynamic temperature scale and missing data');

{
  const intervals = new Set(), timeouts = new Set(), reads = [];
  const {ui} = fixture(null, Date, {
    setInterval(fn) { intervals.add(fn); return fn; },
    clearInterval(fn) { intervals.delete(fn); },
    setTimeout(fn) { timeouts.add(fn); return fn; },
    clearTimeout(fn) { timeouts.delete(fn); }
  });
  delete ui.startPolling;
  ui.refreshStatus = () => { reads.push('status'); return Promise.resolve(); };
  ui.refreshLists = () => { reads.push('lists'); return Promise.resolve(); };
  ui.callTest = {running:true};
  ui.startPolling();
  const tick = async () => {
    const pendingTimeouts = [...timeouts];
    timeouts.clear();
    for (const fn of pendingTimeouts) await fn();
    for (const fn of [...intervals]) fn();
  };
  await tick();
  ui.callTest.running = false;
  ui.phone.working = true;
  await tick();
  ui.phone.working = false;
  ui.phone.managing = true;
  await tick();
  assert.deepEqual(reads, []);
  ui.phone.managing = false;
  await tick();
  assert.deepEqual(reads, ['status','lists']);
  ui.readSnapshot = async ({op}) => { reads.push(op); return {available:true}; };
  ui.renderCallStatus = result => reads.push(result.available ? 'published' : 'missing');
  await tick();
  assert.deepEqual(reads.slice(2), ['call_status','published','lists']);
  ui.activePage = 'phone';
  await tick();
  assert.deepEqual(reads.slice(5), ['lists'], 'the phone controller owns intermediate observations');
  ui.activePage = 'overview';
  // Verify an in-flight refreshStatus returning after stopPolling + startPolling
  // does not leak a second overlapping status timer.
  let releaseStale;
  ui.refreshStatus = () => new Promise(resolve => { releaseStale = resolve; });
  const inFlight = [...timeouts][0];
  timeouts.clear();
  const running = inFlight();
  ui.stopPolling();
  ui.startPolling();
  assert.equal(timeouts.size, 1);
  releaseStale();
  await running;
  assert.equal(timeouts.size, 1, 'stale refreshStatus must not schedule a duplicate timer');
  ui.stopPolling();
  assert.equal(intervals.size, 0);
  assert.equal(timeouts.size, 0);
  console.log('PASS background lists and status yield to active calls and resume on release');
}

{
  let poll;
  const {ui,gate} = fixture(null,Date,{
    setInterval() {}, clearInterval() {},
    setTimeout(fn,ms) { assert.equal(ms,5000); poll=fn; }, clearTimeout() {}
  });
  delete ui.startPolling;
  const ops=[], published=[];
  let delayed=false, throttled=false;
  Object.assign(ui,{statusGeneration:0,callTest:{running:false},renderSystem(){},renderDeviceNetwork(){},
    renderLine(line){this.line=line;},renderNetwork(){},renderCallStatus:s=>published.push(s),
    readForwardingHealth(){}});
  ui.api.auth=async ({op})=>{
    ops.push(op);
    if (op==='network_diagnostics' && throttled) throw Object.assign(Error(),{status:429});
    if (op==='call_status' && delayed) return gate.promise;
    return {system_status:{schema:1},line_status:{status:'ready',line:1},
      network_diagnostics:{available:false},network_status:{},call_status:{available:true}}[op];
  };
  ui.startPolling();
  for (let tick=0;tick<12;tick++) await poll();
  const count=op=>ops.filter(item=>item===op).length;
  assert.equal(count('call_status'),12);
  assert.equal(published.length,12);
  assert.equal(count('system_status'),4);
  assert.equal(count('network_status'),4);
  // Add five list polls and up to four service reads per tab.
  assert.ok(2*(ops.length+5*2+4)<114,'two visible consoles should leave room for actions');
  throttled=true;
  await poll();
  assert.equal(count('network_status'),4,'skip the basic fallback under rate limiting');
  delayed=true;
  const pending=poll();
  await turn();
  ui.callRevision=2;
  gate.resolve({available:true});
  await pending;
  assert.equal(published.length,13,'a newer phone update replaces the delayed observation');
  ui.stopPolling();
}
console.log('PASS dual dashboard read budget, incoming calls, delayed response and throttling');

{
  let tick, history, status=0, lists=0;
  const {ui} = fixture(null,Date,{
    setInterval(fn,ms) { assert.equal(ms,12000); history=fn; }, clearInterval() {},
    setTimeout(fn,ms) { assert.equal(ms,5000); tick=fn; }, clearTimeout() {}
  });
  delete ui.startPolling;
  Object.assign(ui,{activePage:'phone',statusGeneration:1,listGeneration:1,callTest:{running:false},
    refreshStatus:async()=>{status++;},refreshLists:async()=>{lists++;}});
  ui.startPolling();
  for (let i=1;i<=60;i++) {
    if (i%5===0) await tick();
    if (i%12===0) history();
  }
  // DailyPhone makes two observations every four seconds on a ready line.
  assert.equal(status,2); assert.equal(lists,2);
  assert.ok(2*(status*5+lists*2+2*15)<114);
  ui.phone.managing=true;
  await tick(); history();
  assert.equal(status,2); assert.equal(lists,2);
  ui.phone.managing=false;
  await tick(); history();
  assert.equal(status,3); assert.equal(lists,3);
  ui.stopPolling();
}
console.log('PASS two idle dial pads reserve requests and release catches up after calls');


{
  const {ui,get,gate}=fixture(null,Date,{TextEncoder,crypto:globalThis.crypto});
  const sim={sim_ready:true,sim_tag:'11223344',enabled:false,status:'disabled',targets:[]};
  let reads=0,writes=0;
  ui.api.auth=async cmd=>{
    if (cmd.op==='prepaid_status') {
      if (++reads===1) throw Object.assign(Error('busy'),{coreCode:'busy'});
      return sim;
    }
    assert.equal(cmd.op,'prepaid_configure');
    assert.equal(cmd.config.expected_sim_tag,sim.sim_tag);
    writes++;
    return gate.promise;
  };
  await ui.readPrepaid();
  assert.equal(reads,2);
  assert.equal(get('prepaidSave').disabled,false);
  get('prepaidEnabled').checked=true;
  get('prepaidAlias').value='测试卡';
  ui.editPrepaid();
  assert.equal(get('prepaidSettingsReset').disabled,true);
  const read=ui.api.auth;
  ui.api.auth=async()=>{throw Error('offline');};
  await ui.readPrepaid();
  assert.match(get('prepaidSettingsStatus').textContent,/失败/);
  assert.equal(get('prepaidSave').disabled,true);
  ui.api.auth=read;
  await ui.readPrepaid();
  assert.equal(get('prepaidEnabled').checked,true);
  assert.equal(get('prepaidAlias').value,'测试卡');
  const saving=ui.savePrepaid();
  await Promise.all([ui.readPrepaid(),ui.resetPrepaid(),ui.savePrepaid()]);
  assert.equal(reads,3);
  assert.equal(writes,1);
  assert.equal(get('prepaidSave').disabled,true);
  gate.resolve({...sim,enabled:true,status:'ok',alias:'测试卡'});
  await saving;
  assert.equal(get('prepaidSettingsReset').disabled,false);
  get('prepaidAlias').value='旧卡草稿';
  ui.editPrepaid();
  ui.api.auth=async()=>({...sim,sim_tag:'55667788',alias:'新卡'});
  await ui.readPrepaid();
  assert.equal(get('prepaidAlias').value,'新卡');
  assert.equal(get('prepaidEnabled').checked,false);
  assert.equal(get('prepaidSettingsReset').disabled,true);
  assert.equal(writes,1);
  ui.clearPrepaid();
  assert.equal(get('prepaidSave').disabled,true);
  assert.equal(get('prepaidAlias').value,'');
}
console.log('PASS prepaid busy read, same-SIM draft recovery, single save, SIM replacement and logout');

{
  let accept=false;
  const {ui,get}=fixture(null,Date,{TextEncoder,crypto:globalThis.crypto,window:{confirm:()=>accept}});
  const sim={sim_ready:true,sim_tag:'11223344',enabled:true,status:'ok',targets:[],mode:'days',confirm_billing:true,
    pending_activity:{when:'2026-06-21',label:'主动短信发送成功',reference:'123:outbound_sms'}};
  ui.renderPrepaid(sim);
  const writes=[];
  ui.api.auth=async cmd=>{writes.push(cmd);return {...sim,pending_activity:null};};
  assert.equal(get('prepaidBilling').checked,true);
  assert.match(get('prepaidBillingOverview').textContent,/核对/);
  await ui.resetPrepaid();
  assert.equal(writes.length,0);
  accept=true;
  await ui.resetPrepaid();
  assert.equal(writes[0].confirmation,sim.pending_activity.reference);
  assert.equal(get('prepaidBillingPending').hidden,true);
  ui.renderPrepaid(sim);
  ui.api.auth=async cmd=>{writes.push(cmd);throw Error('lost reply');};
  await ui.resetPrepaid();
  await ui.resetPrepaid();
  assert.equal(writes[1].request_id,writes[2].request_id);
  ui.renderPrepaid({...sim,pending_activity:{...sim.pending_activity,reference:'124:outbound_sms'}});
  await ui.resetPrepaid();
  assert.notEqual(writes[2].request_id,writes[3].request_id);
  ui.renderPrepaid({...sim,sim_tag:'55667788',confirm_billing:false,pending_activity:null});
  assert.equal(get('prepaidBilling').checked,false);
  assert.equal(get('prepaidBillingOverview').textContent,'');
  console.log('PASS billing confirmation requires user action and clears across SIMs');
}

{
  let expire;
  const {ui,get}=fixture(null,Date,{setTimeout:f=>{expire=f;return 1;},clearTimeout(){}});
  const ims={sampled_at:100,registration:'registered',voice:'available',bearer:'wwan'};
  const sample={available:true,boot_id:'a',sample_age_seconds:2,sample_unix_seconds:110,
    cellular:{available:true,registration:'home',access_technologies:['lte'],ims}};
  const label=()=>get('voiceReadiness').textContent;
  ui.line={status:'ready'};
  ui.registration='home';
  ui.renderVoiceStatus(sample);
  assert.match(label(),/VoLTE 可用/);
  expire();
  assert.equal(label(),'IMS 状态暂不可读');
  ui.renderVoiceStatus({...sample,sample_age_seconds:15});
  assert.doesNotMatch(label(),/VoLTE 可用/);
  ui.priorLineSample={boot:'a',time:100};
  ui.renderVoiceStatus({...sample,sample_unix_seconds:111});
  assert.equal(label(),'IMS 状态暂不可读');
  ims.sampled_at=101;
  ui.renderVoiceStatus(sample);
  assert.match(label(),/VoLTE 可用/);
  ims.bearer='wlan';
  ui.renderVoiceStatus(sample);
  assert.doesNotMatch(label(),/VoLTE/);
  ui.registration='home-sms-only';
  ui.renderVoiceStatus(sample);
  assert.match(label(),/仅支持短信/);
  ui.line.status='absent';
  ui.renderVoiceStatus(sample);
  assert.equal(label(),'');
  console.log('PASS voice registration is separate from LTE, cellular voice and call control');
}

{
  const {ui,get}=fixture(null,Date,{TextEncoder,crypto:globalThis.crypto});
  const sim={sim_ready:true,sim_tag:'11223344',enabled:true,status:'ok',targets:[]};
  ui.renderPrepaid(sim);
  let writes=0;
  ui.api.auth=async cmd=>{writes++;return sim;};
  for (const [mode,id,limit] of [['days','prepaidDays',3650],['months','prepaidMonths',60]]) {
    get('prepaidMode').value=mode;
    let focused=0;
    get(id).focus=()=>focused++;
    for (const value of ['',0,-1,1.5,limit+1]) {
      get(id).value=String(value);
      await ui.savePrepaid();
      assert.match(get('prepaidSettingsStatus').textContent,/之间的整数/);
      assert.equal(writes,0);
    }
    assert.equal(focused,5);
  }
  ui.renderPrepaid(sim);
  await ui.resetPrepaid();
  assert.match(get('prepaidSettingsStatus').textContent,/未设置推送渠道/);
  ui.api.auth=async()=>({...sim,sim_tag:'55667788'});
  await ui.resetPrepaid();
  assert.match(get('prepaidSettingsStatus').textContent,/待核对/);
  assert.equal(ui.prepaidData.sim_tag,sim.sim_tag);
  console.log('PASS prepaid invalid periods never save, reset requires the same SIM and reports local-only success');
}

{
  const {ui,get}=fixture(null);
  const sim={sim_ready:true,sim_tag:'1234abcd',enabled:true,status:'warning',targets:[],remaining_days:12};
  const notice={kind:'prepaid_activation_reset',at:1781481600,queued:true,delivered:false};
  for (const [state,expected] of [['queued','等待投递'],['in_flight','正在投递'],['confirmed','通道已确认接收'],
    ['failed','投递失败'],['unknown','结果未知'],['cancelled','已取消'],['not_queued','尚未入队'],
    ['unavailable','无法核实'],[undefined,'无法核实'],['constructor','无法核实']]) {
    ui.renderPrepaid({...sim,last_notice:{...notice,state}});
    for (const place of ['Overview','Settings']) {
      assert.equal(get('prepaid'+place+'Receipt').hidden,false);
      assert.ok(get('prepaid'+place+'Result').textContent.includes(expected),state);
      assert.match(get('prepaid'+place+'Event').textContent,/重新计时通知/);
    }
  }
  ui.renderPrepaid({...sim,status:'expired',last_notice:{...notice,kind:'prepaid_activation_daily_reminder',delivered:true}});
  assert.match(get('prepaidOverviewNote').textContent,/截止日/);
  for (const [offset, stamp] of [[480,'06/15 08:00 UTC+08:00'],[-210,'06/14 20:30 UTC-03:30'],
    [0,'06/15 00:00 UTC+00:00'],[999,'06/15 00:00 UTC'],[undefined,'06/15 00:00 UTC']]) {
    ui.renderPrepaid({...sim,remaining_days:1,timezone_offset_minutes:offset,last_notice:notice});
    assert.equal(get('prepaidStatusPill').textContent,'明天到期');
    for (const place of ['Overview','Settings']) {
      assert.ok(get('prepaid'+place+'Event').textContent.endsWith(stamp));
    }
  }
  ui.renderPrepaid({...sim,status:'expired',last_notice:{...notice,kind:'prepaid_activation_daily_reminder',delivered:true}});
  assert.match(get('prepaidOverviewEvent').textContent,/到期提醒/);
  assert.match(get('prepaidOverviewResult').textContent,/已确认/);
  ui.renderPrepaid({...sim,sim_tag:'11223344',forwarding_available:false});
  assert.match(get('prepaidTargetWarning').textContent,/暂时无法读取/);
  assert.equal(get('prepaidSettingsReceipt').hidden,true);
  assert.equal(get('prepaidOverviewResult').textContent,'');
  console.log('PASS prepaid receipt states, legacy fallback, independent expiry warning and SIM isolation');
}

{
  const {ui,get,gate}=fixture(null,Date,{TextEncoder,crypto:globalThis.crypto});
  const sim={sim_ready:true,sim_tag:'11223344',enabled:true,status:'ok',days:180,
    alias:'Fixture SIM',remaining_days:180,effective_deadline:'2026-06-30',targets:[]};
  const noop=()=>{};
  Object.assign(ui,{line:{status:'ready',line:7,sim_tag:sim.sim_tag},traffic:{},
    renderDeviceLine:noop,renderDeviceNetwork:noop,renderCellular:noop,
    renderCellularUsage:noop,renderTraffic:noop,renderNetworkTestLinks:noop});
  ui.renderPrepaid(sim);
  assert.equal(get('prepaidStrip').hidden,false);
  assert.equal(get('prepaidStripAlias').textContent,sim.alias);
  get('prepaidCountdownCard').hidden=false;
  ui.readSnapshot=()=>gate.promise;
  const stale=ui.readPrepaid();
  const next={...sim,sim_tag:'55667788',enabled:false,status:'disabled',alias:'Second SIM'};
  ui.readSnapshot=async()=>next;
  ui.renderLine({status:'ready',line:7,sim_tag:next.sim_tag});
  assert.equal(get('prepaidCountdownCard').hidden,true);
  assert.equal(get('prepaidStrip').hidden,true);
  gate.resolve(sim);
  await stale;
  assert.equal(ui.prepaidData.sim_tag,next.sim_tag);
  assert.equal(get('prepaidStrip').title,'');
  assert.equal(get('prepaidStripDeadline').textContent,'');
  ui.renderPrepaid({...next,enabled:true,status:'expired'});
  assert.equal(get('prepaidStripDays').textContent,'已到期');
  ui.clearPrepaid();
  assert.equal(get('prepaidStrip').hidden,true);
  assert.equal(get('prepaidStripAlias').textContent,'');
  assert.equal(get('prepaidStrip').title,'');
}
console.log('PASS overview countdown retires late reads across SIM changes and clears on logout');

{
  // Issue #310 (1): late call_detail response after remote deletion, clear, close, rapid switch, and pagination
  function makeCallUi() {
    const {ui, get} = fixture(null);
    const noop = () => {};
    const rows = [];
    const calls = [];
    Object.assign(ui, {
      viewEpoch: 1,
      activePage: 'phone',
      callDetailView: 0,
      line: {status: 'ready', line: 1, sim_tag: 'sim-a'},
      callsTotal: 0,
      callsCursor: {db_epoch: 'e1', seq: '0'},
      getCalls: () => rows,
      renderRecordActions: noop,
      syncCallPaging: noop,
      renderCalls: noop,
      toast: noop,
      api: {
        token: 'tok-1',
        auth: async cmd => { calls.push(cmd); return {ok: true}; },
      },
    });
    return {ui, get, rows, calls};
  }

  // 1a. Remote deletion confirms removal while call_detail is in-flight -> closes & ignores late response
  {
    const {ui, get, rows, calls} = makeCallUi();
    const gateDetail = deferred();
    ui.callsTotal = 2;
    rows.push(
      {id: 'c2', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false},
      {id: 'c1', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false},
    );
    ui.api.auth = async cmd => {
      calls.push(cmd);
      if (cmd.op === 'call_detail' && cmd.call_id === 'c1') return gateDetail.promise;
      return {ok: true};
    };
    const opening = ui.openCallDetail('c1');
    await turn();
    assert.equal(get('callDetailCard').hidden, false);
    ui.applyCalls({
      calls: [{id: 'c2', line: 1, direction: 1, state: 'ended'}],
      total: 1,
      cursor: {db_epoch: 'e1', seq: '2'},
    });
    assert.equal(get('callDetailCard').hidden, true, 'confirmed removal closes loading detail immediately');
    assert.equal(get('callDetailOutput').textContent, '');
    gateDetail.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550191'});
    await opening;
    assert.equal(get('callDetailCard').hidden, true, 'late call_detail must not reopen closed card');
    assert.equal(get('callDetailOutput').textContent, '', 'late call_detail must not write old number');
    assert.equal(ui.callNumbers?.has('1:c1') ?? false, false, 'late call_detail must not cache removed record');
    assert.equal(calls.some(c => c.op === 'notification_read' && c.record_id === 'c1'), false, 'must not mark removed call read');
  }

  // 1b. Already-open detail closes on single delete, full clear, and allows viewing remaining valid records
  {
    const {ui, get, rows} = makeCallUi();
    ui.callsTotal = 2;
    rows.push(
      {id: 'c2', line: 1, number: '+12025550112', label: '去电 · 已结束', ended: true, live: false},
      {id: 'c1', line: 1, number: '+12025550111', label: '来电 · 已结束', ended: true, live: false},
    );
    ui.api.auth = async cmd => {
      if (cmd.op === 'call_detail') return {id: cmd.call_id, line: 1, direction: 1, state: 'ended', number: '+12025550111'};
      return {ok: true};
    };
    await ui.openCallDetail('c1');
    assert.equal(get('callDetailCard').hidden, false);
    assert.match(get('callDetailOutput').textContent, /\+12025550111/);
    // Delete single record from another client
    ui.applyCalls({calls: [{id: 'c2', line: 1, direction: 2, state: 'ended', number: '+12025550112'}], total: 1, cursor: {db_epoch: 'e1', seq: '2'}});
    assert.equal(get('callDetailCard').hidden, true);
    assert.equal(ui.callNumbers?.has('1:c1') ?? false, false);
    // Valid remaining record still opens cleanly
    ui.api.auth = async cmd => cmd.op === 'call_detail'
      ? {id: 'c2', line: 1, direction: 2, state: 'ended', number: '+12025550112'}
      : {ok: true};
    await ui.openCallDetail('c2');
    assert.equal(get('callDetailCard').hidden, false);
    assert.match(get('callDetailOutput').textContent, /\+12025550112/);
    // Remote clear removes all records -> closes open detail
    ui.applyCalls({calls: [], total: 0, cursor: {db_epoch: 'e1', seq: '0'}});
    assert.equal(get('callDetailCard').hidden, true);
    assert.equal(get('callDetailOutput').textContent, '');
  }

  // 1c. Distinguish confirmed deletion from unloaded pagination
  {
    const {ui, get, rows} = makeCallUi();
    const mkPage1 = (start, total) => ({
      calls: Array.from({length: 16}, (_, i) => ({id: `c${start - i}`, line: 1, direction: 1, state: 'ended', number: `+120255501${String(i).padStart(2, '0')}`})),
      total,
      cursor: {db_epoch: 'e1', seq: String(start - 15)},
    });
    ui.applyCalls(mkPage1(20, 20));
    ui.appendCalls({
      calls: [4, 3, 2, 1].map(n => ({id: `c${n}`, line: 1, direction: 1, state: 'ended', number: `+120255501${String(n).padStart(2, '0')}`})),
      cursor: {db_epoch: 'e1', seq: '1'},
    });
    ui.api.auth = async cmd => cmd.op === 'call_detail'
      ? {id: cmd.call_id, line: 1, direction: 1, state: 'ended', number: '+12025550103'}
      : {ok: true};
    await ui.openCallDetail('c3');
    assert.equal(get('callDetailCard').hidden, false);
    // New call arrives (c21), applyCalls reloads page 1 (c21..c6, total 21); c3 is simply on unloaded page 2 -> must stay open!
    ui.applyCalls(mkPage1(21, 21));
    assert.equal(get('callDetailCard').hidden, false, 'pagination overflow onto unloaded page 2 must NOT close detail');
    // Append remaining page 2 (c5, c4, c2, c1) WITHOUT c3 when total=20 -> exhausted and missing -> must close!
    ui.callsTotal = 20;
    ui.appendCalls({
      calls: [5, 4, 2, 1].map(n => ({id: `c${n}`, line: 1, direction: 1, state: 'ended', number: '+12025550100'})),
      cursor: null,
    });
    assert.equal(get('callDetailCard').hidden, true, 'exhausted pagination missing detail closes it');

    // Open detail on 16th item c5 (index 15 of 20), then push it to page 2 by new call c21 -> keep open;
    // vs deleting c5 while c4 moves up to index 15 -> confirmed removed -> close!
    ui.applyCalls(mkPage1(20, 20)); // c20..c5
    ui.api.auth = async () => ({id: 'c5', line: 1, direction: 1, state: 'ended', number: '+12025550105'});
    await ui.openCallDetail('c5');
    assert.equal(get('callDetailCard').hidden, false);
    ui.applyCalls(mkPage1(21, 21)); // c21..c6; c6 (prevIndex 14) is at k=15, 15+(15-14)=16 >= 16 -> might be at index 16!
    assert.equal(get('callDetailCard').hidden, false, 'record pushed off bottom of page 1 must stay open');
    // Restore c20..c5, then delete c5 so c20..c6,c4 are on page 1 (total 19)
    ui.applyCalls(mkPage1(20, 20));
    ui.applyCalls({
      calls: [20, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 4].map(n => ({id: `c${n}`, line: 1, direction: 1, state: 'ended', number: '+12025550100'})),
      total: 19,
      cursor: {db_epoch: 'e1', seq: '4'},
    });
    assert.equal(get('callDetailCard').hidden, true, 'older record c4 moving onto page 1 proves c5 was deleted');
  }

  // 1d. Manual close while in-flight & rapid switch between c1 and c2
  {
    const {ui, get, rows, calls} = makeCallUi();
    const g1 = deferred(), g2 = deferred();
    rows.push(
      {id: 'c1', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false},
      {id: 'c2', line: 1, number: '号码未知', label: '去电 · 已结束', ended: true, live: false},
    );
    ui.api.auth = async cmd => {
      calls.push(cmd);
      if (cmd.op === 'call_detail' && cmd.call_id === 'c1') return g1.promise;
      if (cmd.op === 'call_detail' && cmd.call_id === 'c2') return g2.promise;
      return {ok: true};
    };
    const p1 = ui.openCallDetail('c1');
    await turn();
    ui.closeCallDetail();
    g1.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550151'});
    await p1;
    assert.equal(get('callDetailCard').hidden, true);
    assert.equal(ui.callNumbers?.has('1:c1') ?? false, false);
    assert.equal(calls.some(c => c.op === 'notification_read'), false);

    const g1b = deferred();
    ui.api.auth = async cmd => {
      calls.push(cmd);
      if (cmd.op === 'call_detail' && cmd.call_id === 'c1') return g1b.promise;
      if (cmd.op === 'call_detail' && cmd.call_id === 'c2') return g2.promise;
      return {ok: true};
    };
    const slow1 = ui.openCallDetail('c1');
    const fast2 = ui.openCallDetail('c2');
    g2.resolve({id: 'c2', line: 1, direction: 2, state: 'ended', number: '+12025550152'});
    await fast2;
    g1b.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550151'});
    await slow1;
    assert.match(get('callDetailOutput').textContent, /\+12025550152/);
    assert.doesNotMatch(get('callDetailOutput').textContent, /\+12025550151/);
    assert.equal(ui.callNumbers?.has('1:c1') ?? false, false);
    assert.equal(ui.callNumbers?.get('1:c2'), '+12025550152');
    assert.deepEqual(
      calls.filter(c => c.op === 'notification_read').map(c => c.record_id),
      ['c2'],
    );
  }
}
console.log('PASS Issue #310 (1): call detail closes on confirmed deletion, ignores late responses/cache/read-ack, preserves pagination');

{
  // Issue #310 (2): isolate call number hydration across SIM swap, session changes, same-SIM recovery, and 403 backoff
  function makeHydrationUi() {
    const {ui, get} = fixture(null);
    const noop = () => {};
    const rows = [];
    let renderCount = 0;
    Object.assign(ui, {
      viewEpoch: 1,
      activePage: 'phone',
      line: {status: 'ready', line: 1, sim_tag: 'sim-a'},
      callsTotal: 0,
      callsCursor: {db_epoch: 'e1', seq: '0'},
      getCalls: () => rows,
      renderRecordActions: noop,
      syncCallPaging: noop,
      renderCalls: () => { renderCount++; },
      renderDeviceLine: noop,
      resetForwardingHealth: noop,
      closePrepaidStrip: noop,
      renderPrepaidReceipt: noop,
      syncPrepaidButtons: noop,
      renderDeviceNetwork: noop,
      renderCellular: noop,
      resetCellularTraffic: noop,
      renderPendingOperation: noop,
      updateTestButtons: noop,
      toast: noop,
      roaming: {},
      phone: {render: noop, refresh: noop, reset: noop, start: noop},
      archive: {reset: noop},
      records: {reset: noop},
      smsManager: {reset: noop},
      eventSync: {reset: noop},
      networkPolicy: {reset: noop, restore: noop},
      apWifi: {suspend: noop},
      clientsPanel: {reset: noop},
      firmware: {reset: noop},
      autoUpdate: {reset: noop},
      nasPanel: {reset: noop},
      nknPanel: {reset: noop},
      bluetoothPanel: {reset: noop},
      configurationState: {reset: noop},
      callTest: {running: false, stop: noop},
      clearSystemReadings: noop,
      clearPrepaid: noop,
      clearSimPin: noop,
      resetWifiEntry: noop,
      usbShare: {reset: noop},
      smsRead: new Set(), olderPages: {sms:[],call:[]},
      traffic: {},
      renderDeviceAddress: noop,
      stopPolling: noop,
      resetProcesses: noop,
      resetSmsOtp: noop,
      api: {token: 'tok-1', pin: 'fixture', session: {remaining: () => 60000}},
    });
    return {ui, get, rows, getRenderCount: () => renderCount};
  }

  // 2a. SIM swap while old SIM's call_detail is in flight, then old SIM returns 403 or late 200
  {
    const {ui, rows} = makeHydrationUi();
    const oldReq = deferred(), oldSuccess = deferred();
    const queried = [];
    rows.push({id: 'old-1', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    ui.api.auth = async cmd => {
      queried.push(cmd);
      if (cmd.call_id === 'old-1') return oldReq.promise;
      if (cmd.call_id === 'new-1') return {id: 'new-1', line: 2, number: '+12025550192'};
      if (cmd.call_id === 'old-2') return oldSuccess.promise;
      if (cmd.call_id === 'new-2') return {id: 'new-2', line: 3, number: '+12025550193'};
      return {ok: true};
    };
    ui.hydrateCallNumbers();
    await turn();
    assert.deepEqual(queried.map(c => c.call_id), ['old-1']);

    // Swap to SIM 2 and apply new call list; new SIM must hydrate immediately without waiting for SIM 1
    ui.renderLine({status: 'ready', line: 2, sim_tag: 'sim-b'});
    ui.applyCalls({calls: [{id: 'new-1', line: 2, direction: 1, state: 'ended'}], total: 1, cursor: {db_epoch: 'e2', seq: '1'}});
    await turn();
    // Stale 403 from old SIM settles late -> must NOT set callNumberDenied or affect new SIM
    oldReq.reject(Object.assign(Error('denied'), {httpStatus: 403, coreCode: 'denied'}));
    await turn();
    assert.equal(ui.callNumberDenied, false, 'stale 403 from previous SIM must not deny current SIM');
    assert.equal(rows.find(r => r.id === 'new-1')?.number, '+12025550192');

    // Also test stale 200 resolving after SIM swap to line 3 -> must NOT pollute line 3 cache or rows
    rows.splice(0, rows.length, {id: 'old-2', line: 2, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    ui.hydrateCallNumbers();
    await turn();
    ui.renderLine({status: 'ready', line: 3, sim_tag: 'sim-c'});
    ui.applyCalls({calls: [{id: 'new-2', line: 3, direction: 1, state: 'ended'}], total: 1, cursor: {db_epoch: 'e3', seq: '1'}});
    oldSuccess.resolve({id: 'old-2', line: 2, number: '+12025550188'});
    await turn();
    assert.equal(ui.callNumbers?.has('2:old-2') ?? false, false);
    assert.equal(rows.find(r => r.id === 'new-2')?.number, '+12025550193');
  }

  // 2b. Legitimate 403 stops repeated polling, then recovers via logout+relogin AND via same-SIM reauth/detail
  {
    const {ui, rows} = makeHydrationUi();
    let mode = 'deny';
    const queried = [];
    rows.push({id: 'c1', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    ui.api.auth = async cmd => {
      if (cmd.op !== 'call_detail') return {ok: true};
      queried.push(cmd.call_id);
      if (mode === 'deny') throw Object.assign(Error('denied'), {httpStatus: 403, coreCode: 'denied'});
      return {id: cmd.call_id, line: 1, direction: 1, state: 'ended', number: '+12025550171'};
    };
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(ui.callNumberDenied, true);
    assert.equal(queried.length, 1);
    // Repeated refreshes while denied on same session/SIM must NOT retry call_detail
    ui.applyCalls({calls: [{id: 'c1', line: 1, direction: 1, state: 'ended'}], total: 1, cursor: {db_epoch: 'e1', seq: '1'}});
    ui.applyCalls({calls: [{id: 'c1', line: 1, direction: 1, state: 'ended'}], total: 1, cursor: {db_epoch: 'e1', seq: '1'}});
    await turn();
    assert.equal(queried.length, 1, 'legitimate 403 must prevent continuous retry during polling');

    // Recovery path 1: Same-SIM reauthenticateAccount() after permissions restored
    mode = 'allow';
    ui.api.loginApproved = async () => { ui.api.token = 'tok-2'; };
    await ui.reauthenticateAccount();
    await turn();
    assert.equal(ui.callNumberDenied, false);
    assert.equal(rows[0].number, '+12025550171');
    assert.equal(queried.length, 2);

    // Recovery path 2: Denied again -> logout + re-login clears denied state and rehydrates
    mode = 'deny';
    rows.push({id: 'c2', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(ui.callNumberDenied, true);
    mode = 'allow';
    ui.viewEpoch++;
    ui.api.token = 'tok-3';
    ui.resetCallNumberState({clearCache: true});
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(ui.callNumberDenied, false);
    assert.equal(rows.find(r => r.id === 'c2')?.number, '+12025550171');

    // Recovery path 3: Denied again -> manual openCallDetail() succeeds on same SIM -> clears denied and hydrates remaining
    mode = 'deny';
    rows.push(
      {id: 'c3', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false},
      {id: 'c4', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false},
    );
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(ui.callNumberDenied, true);
    mode = 'allow';
    await ui.openCallDetail('c3');
    await turn();
    assert.equal(ui.callNumberDenied, false);
    assert.equal(rows.find(r => r.id === 'c3')?.number, '+12025550171');
    assert.equal(rows.find(r => r.id === 'c4')?.number, '+12025550171');
  }

  // 2c. Batch limit (16 per batch) and 15s transient backoff preserved; stale transient error isolated
  {
    const {ui, rows} = makeHydrationUi();
    const queried = [];
    for (let i = 1; i <= 20; i++) {
      rows.push({id: `b${i}`, line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    }
    const failTransient = new Set(['b1']);
    ui.api.auth = async cmd => {
      queried.push(cmd.call_id);
      if (failTransient.has(cmd.call_id)) throw Error('busy');
      return {id: cmd.call_id, line: 1, number: '+12025550160'};
    };
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(queried.length, 16, 'batch limit of 16 enforced');
    assert.ok((ui.callNumberRetryAfter.get('1:b1') || 0) > Date.now());
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(queried.slice(16).includes('b1'), false, 'transient failure obeys 15s backoff');
    assert.deepEqual(queried.slice(16), ['b17', 'b18', 'b19', 'b20'], 'remaining batch runs without retrying backed-off row');
  }

  // 2d. Codex review (1): historical rows from prior SIMs still hydrate under current SIM + mismatched line rejected
  {
    const {ui, rows} = makeHydrationUi();
    const staleOldReq = deferred();
    const queried = [];
    rows.push({id: 'pre-swap', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    ui.api.auth = async cmd => {
      if (cmd.op !== 'call_detail') return {ok: true};
      queried.push(cmd.call_id);
      if (cmd.call_id === 'pre-swap') return staleOldReq.promise;
      if (cmd.call_id === 'new-2') return {id: 'new-2', line: 2, direction: 2, state: 'ended', number: '+12025550132'};
      if (cmd.call_id === 'hist-1') return {id: 'hist-1', line: 1, direction: 1, state: 'ended', number: '+12025550131'};
      if (cmd.call_id === 'hist-bad') return {id: 'hist-bad', line: 2, direction: 1, state: 'ended', number: '+12025550199'};
      return {ok: true};
    };
    ui.hydrateCallNumbers();
    await turn();
    assert.deepEqual(queried, ['pre-swap']);

    ui.renderLine({status: 'ready', line: 2, sim_tag: 'sim-b'});
    ui.applyCalls({
      calls: [
        {id: 'new-2', line: 2, direction: 2, state: 'ended'},
        {id: 'hist-1', line: 1, direction: 1, state: 'ended'},
        {id: 'hist-bad', line: 1, direction: 1, state: 'ended'},
      ],
      total: 3,
      cursor: {db_epoch: 'e2', seq: '1'},
    });
    await turn();
    staleOldReq.reject(Object.assign(Error('denied'), {httpStatus: 403, coreCode: 'denied'}));
    await turn();
    assert.equal(ui.callNumberDenied, false);
    assert.equal(rows.find(r => r.id === 'new-2')?.number, '+12025550132');
    assert.equal(rows.find(r => r.id === 'hist-1')?.number, '+12025550131', 'visible historical SIM-1 call still hydrates under SIM-2');
    assert.equal(ui.callNumbers?.get('1:hist-1'), '+12025550131');
    assert.equal(rows.find(r => r.id === 'hist-bad')?.number, '号码未知', 'mismatched reply.line must not hydrate row');
    assert.equal(ui.callNumbers?.has('1:hist-bad') ?? false, false);
  }

  for (const change of ['reauthenticate', 'observe']) {
    const {ui, get, rows} = makeHydrationUi();
    const pending = deferred();
    const acks = [];
    rows.push({id: 'waiting-call', line: 1, number: '+12025550189', ended: true});
    ui.api.auth = async cmd => {
      if (cmd.op === 'call_detail') return pending.promise;
      acks.push(cmd);
      return {ok:true};
    };
    const opening = ui.openCallDetail('waiting-call');
    if (change === 'reauthenticate') {
      ui.api.loginApproved = async () => { ui.api.token = 'renewed-by-owner'; };
      await ui.reauthenticateAccount();
    } else {
      ui.renderLine({status:'observing', line:1});
    }
    assert.equal(get('callDetailCard').hidden, true, change+' closes stale detail');
    pending.resolve({id:'waiting-call', line:1, number:'+12025550190', state:'ended'});
    await opening;
    assert.equal(get('callDetailOutput').textContent, '');
    assert.equal(ui.callNumbers?.has('1:waiting-call') ?? false, false);
    assert.deepEqual(acks, []);
  }

  // 2e. Codex review (2): session auto-renewal during openCallDetail retries cleanly, never hangs on loading, and preserves guards
  {
    // 2e-1: Auto-renewal while first call_detail resolves late -> stale reply ignored, bounded retry succeeds under new token
    const {ui, get, rows} = makeHydrationUi();
    const g1 = deferred(), g2 = deferred();
    const log = [];
    rows.push({id: 'c1', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    let callDetailSeq = 0;
    ui.api.auth = async cmd => {
      log.push({op: cmd.op, id: cmd.call_id ?? cmd.record_id, token: ui.api.token});
      if (cmd.op === 'call_detail') {
        callDetailSeq++;
        return callDetailSeq === 1 ? g1.promise : g2.promise;
      }
      return {ok: true};
    };
    const opening = ui.openCallDetail('c1');
    await turn();
    assert.equal(get('callDetailOutput').textContent, '正在读取通话详情…');
    // Simulate SessionKeeper silent continuation (oldToken provided)
    ui.api.token = 'tok-2';
    ui.onSessionChange?.(true, 'tok-1', 'tok-2');
    g1.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550141'});
    await turn();
    // Must not render stale result yet; bounded retry #2 must be in-flight under tok-2
    assert.equal(callDetailSeq, 2);
    assert.equal(get('callDetailOutput').textContent, '正在读取通话详情…');
    g2.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550142'});
    await opening;
    assert.equal(get('callDetailCard').hidden, false);
    assert.match(get('callDetailOutput').textContent, /\+12025550142/);
    assert.equal(ui.callNumbers?.get('1:c1'), '+12025550142');
    assert.deepEqual(log.filter(x => x.op === 'notification_read'), [{op: 'notification_read', id: 'c1', token: 'tok-2'}]);

    // 2e-2: Auto-renewal while first call_detail rejects 401 -> bounded retry succeeds
    const g1Fail = deferred(), g2Ok = deferred();
    let seq2 = 0;
    ui.api.token = 'tok-2';
    ui.api.auth = async cmd => {
      if (cmd.op === 'call_detail') {
        seq2++;
        return seq2 === 1 ? g1Fail.promise : g2Ok.promise;
      }
      return {ok: true};
    };
    const opening2 = ui.openCallDetail('c1');
    await turn();
    ui.api.token = 'tok-3';
    g1Fail.reject(Object.assign(Error('expired'), {httpStatus: 401}));
    await turn();
    assert.equal(seq2, 2);
    g2Ok.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550143'});
    await opening2;
    assert.match(get('callDetailOutput').textContent, /\+12025550143/);

    // 2e-3: Double token rotation hits retry cap -> shows explicit retryable message (not stuck on loading)
    const r1 = deferred(), r2 = deferred();
    let seq3 = 0;
    const acks3 = [];
    ui.api.token = 'tok-3';
    ui.api.auth = async cmd => {
      if (cmd.op === 'notification_read') acks3.push(cmd);
      if (cmd.op === 'call_detail') {
        seq3++;
        return seq3 === 1 ? r1.promise : r2.promise;
      }
      return {ok: true};
    };
    const opening3 = ui.openCallDetail('c1');
    await turn();
    ui.api.token = 'tok-4';
    r1.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550144'});
    await turn();
    assert.equal(seq3, 2);
    ui.api.token = 'tok-5';
    r2.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550145'});
    await opening3;
    assert.match(get('callDetailOutput').textContent, /会话已更新，请重新打开该通话记录重试/);
    assert.equal(acks3.length, 0);

    // 2e-4: Record deleted during renewal retry -> detail closes, late retry reply ignored
    const d1 = deferred(), d2 = deferred();
    let seq4 = 0;
    const acks4 = [];
    ui.api.token = 'tok-5';
    ui.api.auth = async cmd => {
      if (cmd.op === 'notification_read') acks4.push(cmd);
      if (cmd.op === 'call_detail') {
        seq4++;
        return seq4 === 1 ? d1.promise : d2.promise;
      }
      return {ok: true};
    };
    ui.callsTotal = 1;
    const opening4 = ui.openCallDetail('c1');
    await turn();
    ui.api.token = 'tok-6';
    d1.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550146'});
    await turn();
    assert.equal(seq4, 2);
    ui.applyCalls({calls: [], total: 0, cursor: {db_epoch: 'e1', seq: '0'}});
    assert.equal(get('callDetailCard').hidden, true);
    d2.resolve({id: 'c1', line: 1, direction: 1, state: 'ended', number: '+12025550146'});
    await opening4;
    assert.equal(get('callDetailCard').hidden, true);
    assert.equal(get('callDetailOutput').textContent, '');
    assert.equal(ui.callNumbers?.has('1:c1') ?? false, false);
    assert.equal(acks4.length, 0);

    // 2e-5: Silent token continuation must NOT clear legitimate 403 callNumberDenied
    rows.push({id: 'denied-row', line: 1, number: '号码未知', label: '来电 · 已结束', ended: true, live: false});
    let deniedQueries = 0;
    ui.api.auth = async cmd => {
      if (cmd.op === 'call_detail') {
        deniedQueries++;
        throw Object.assign(Error('denied'), {httpStatus: 403, coreCode: 'denied'});
      }
      return {ok: true};
    };
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(ui.callNumberDenied, true);
    assert.equal(deniedQueries, 1);
    ui.api.token = 'tok-7';
    ui.onSessionChange?.(true, 'tok-6', 'tok-7');
    ui.hydrateCallNumbers();
    await turn();
    assert.equal(ui.callNumberDenied, true);
    assert.equal(deniedQueries, 1);
  }
}
console.log('PASS Issue #310 (2): call number hydration isolated across SIM swaps, historical rows, session renewal, same-SIM recovery, 403 & backoff');

{
  const snapshot = new vm.Script(source.slice(source.indexOf('const applicationVersion ='), source.indexOf('function renderAppSpace(')) + '\nsafeSnapshot;').runInNewContext({firmwareVersion});
  const fake = 'example-private-value';
  const result = snapshot({firmware_epoch:fake, phone:fake, ip:fake, temperature_c:78,
    app_storage_total_bytes:67108864, app_storage_free_bytes:33554432, memory_available_bytes:fake});
  assert.equal(JSON.stringify(result).includes(fake), false);
  assert.equal(result.advice.length, 2);
  const low=snapshot({memory_total_bytes:100,memory_available_bytes:10,data_storage_total_bytes:100,data_storage_free_bytes:9});
  assert.match(low.advice.join(' '),/内存/);
  assert.match(low.advice.join(' '),/数据分区/);
  assert.equal(snapshot(null).rows.every(([,value]) => value === '—'), true);
  assert.equal(snapshot({app_storage_total_bytes:1,app_storage_free_bytes:2}).rows[4][1], '—');
}

{
 const {ui,get}=fixture();
 ui.showActivity({day:20000,received:0,submitted:9,incoming:3,missed:1});
 assert.equal(get('todayReceived').textContent,'0');
 ui.showDelivery({day:20000,confirmed:1,failed:3,unknown:5});
 assert.match(get('todayRate').textContent,/25%.*结果不明 5/);
 ui.showActivity(null);
 assert.equal(get('todayReceived').textContent,'—');
 assert.doesNotMatch(get('todayRate').textContent,/25%/);
 ui.line={line:2,status:'ready'};
 const radio={available:true,observed_boots:2,sample_unix_seconds:90000,cellular:{signal_history:[[12,80],[19,0],[299,61],[300,102],[301,90]]}};
 ui.showSignalHistory(radio);
 assert.match(get('dayRange').textContent,/0–61% · 2/);
 ui.showSignalHistory(null);
 assert.match(get('dayRange').textContent,/暂无/);
 const call={modem_state:7,reason:5,connected_at:100,ended_at:190};
 assert.match(ui.voiceDetails(call).join(' '),/1 分 30 秒.*拒接/);
 assert.doesNotMatch(ui.voiceDetails({...call,connected_at:200}).join(' '),/分 .*秒/);
 assert.match(ui.dialRegion('+351000000000'),/葡萄牙/);
 assert.match(ui.dialRegion('0085200000000'),/香港/);
 const operations=[];
 ui.phone={run:f=>f(),begin:(...args)=>operations.push(args)};
 ui.showRinging({id:'a',line:2});
 const stale=get('floatAnswer').onclick;
 ui.showRinging({id:'b',line:2});
 stale();assert.equal(operations.length,0);
 get('floatDecline').onclick();
 assert.deepEqual(operations,[['reject','b']]);
 const stats=deferred();
 ui.audio={pc:{getStats:()=>stats.promise},generation:1,state:'active'};ui.callConnectedId='a';
 const reading=ui.measureAudio();
 ui.callConnectedId='b';stats.resolve([{type:'inbound-rtp',kind:'audio',packetsLost:1,packetsReceived:3}]);
 await reading;
 assert.equal(get('audioQuality').textContent,'');
 await ui.measureAudio();
 assert.match(get('audioQuality').textContent,/25.0%/);
 assert.doesNotMatch(get('audioQuality').textContent,/近期|出声/);
 ui.phone.soundDelay=()=>'接通到出声 0.4 秒';
 const link=lost=>[{type:'inbound-rtp',kind:'audio',...lost}];let rows=link({packetsLost:0,packetsReceived:900,totalSamplesReceived:1000,concealedSamples:300,silentConcealedSamples:200});
 ui.audio.pc={getStats:async()=>rows};await ui.measureAudio();
 assert.doesNotMatch(get('audioQuality').textContent,/近期/,'Another connection is no baseline');
 rows=link({packetsLost:10,packetsReceived:990,totalSamplesReceived:2000,concealedSamples:600,silentConcealedSamples:250});await ui.measureAudio();
 assert.match(get('audioQuality').textContent,/累计下行丢包 1\.0% · 近期丢包 10\.0% · 近期补音 25\.0% · 接通到出声 0\.4 秒$/);
 rows=link({packetsLost:9,packetsReceived:990});await ui.measureAudio();
 assert.match(get('audioQuality').textContent,/近期丢包 — · 近期补音 —/);
 console.log('PASS daily stats, radio gaps, call timing, incoming replacement and late RTP stats');
}
