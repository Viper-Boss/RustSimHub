// SPDX-License-Identifier: AGPL-3.0-only
// Reuse assembly fixture's actual static route/CSP/Auth, extend only synthetic API data.
import assert from 'node:assert/strict';
import {readFile,writeFile,unlink} from 'node:fs/promises';
import {spawn} from 'node:child_process';
import {fileURLToPath} from 'node:url';
const source=new URL('./test-web-app-assembly.mjs',import.meta.url);
let fixture=await readFile(source,'utf8');
function replace(from,to){assert.equal(fixture.split(from).length,2,'fixture seam changed: '+from);fixture=fixture.replace(from,to);}
replace("files.set('/',new URL('index.html',web));", "files.set('/',new URL('workspace/index.html',web));");
replace("case 'network_status':case 'network_diagnostics':case 'sms_management_status':return {available:false};", `case 'network_status':return {schema:1,control_api:false,hardware_mutations:false,devices:[{kind:'wifi',state:100,local_ipv4:['192.168.1.9']}]};
 case 'sms_management_status':return {available:mode==='sms-management'||mode.startsWith('records')};
 case 'deleted_inbox':{
  const records=consoleData.deleted.sort((a,b)=>a-b).filter(n=>!c.after||n>Number(c.after.seq)).slice(0,c.limit);
  return {messages:records.map(n=>({...sms(n),id:fwId(n)})),cursor:{db_epoch:fwId(1),seq:String(records.at(-1)??c.after?.seq??0)}};
 }
 case 'deleted_sms_detail':return {sender:'模拟发件人',timestamp:'2026-12-11',text:'模拟回收站正文',data:[]};
 case 'delete_sms':case 'restore_sms':{
  const n=Number(c.sms_id.split('-').at(-1));assert.equal(c.sms_id,fwId(n));const deleted=c.op==='delete_sms';
  consoleData.deleted=consoleData.deleted.filter(id=>id!==n);if(deleted)consoleData.deleted.push(n);
  return {sms_id:c.sms_id,deleted};
 }
 case 'set_sms_deleted_batch':{
  assert(mode.startsWith('records'));
  const ids=c.sms_ids.map(id=>Number(id.split('-').at(-1)));
  assert.deepEqual(c.sms_ids,ids.map(fwId));assert.deepEqual(ids,[3]);
  if(mode==='records-mismatch')return {changed:4};
  const deleted=new Set(consoleData.deleted);
  let changed=0;
  for(const id of ids){
   if(deleted.has(id)===c.deleted)continue;
   if(c.deleted)deleted.add(id);else deleted.delete(id);
   changed++;
  }
  consoleData.deleted=[...deleted];consoleData.visibility=String(Number(consoleData.visibility)+1);
  return {changed};
 }
 case 'sms_folder_status':
  assert(mode.startsWith('records'));
  return {version:{db_epoch:fwId(1),seq:consoleData.visibility},head_seq:String(consoleData.head),
    inbox:consoleData.head-consoleData.deleted.length,trash:consoleData.deleted.length};
 case 'apply_sms_folder':{
  assert(mode.startsWith('records'));
  assert.deepEqual(c.version,{db_epoch:fwId(1),seq:consoleData.visibility});
  assert.equal(c.head_seq,String(consoleData.head));
  const changed=c.purge?consoleData.deleted.length:consoleData.head-consoleData.deleted.length;
  if(c.purge){consoleData.head=0;consoleData.deleted=[];}
  else consoleData.deleted=Array.from({length:consoleData.head},(_,i)=>i+1);
  consoleData.visibility=String(Number(consoleData.visibility)+1);return {changed};
 }
 case 'history_sources':return {archived:true,sources:mode==='archive-empty'?[]:[{source:'a'.repeat(64),entities:['sms','calls']},{source:'b'.repeat(64),entities:['contacts']}]};
 case 'history_page':{
  const id=c.source==='a'.repeat(64)?1:2;
  assert.equal(c.source,(id===1?'a':'b').repeat(64));
  assert((id===1?['sms','calls']:['contacts']).includes(c.entity));assert.equal(c.limit,16);
  const start=c.after?Number(c.after.after):0;
  if(c.after)assert.deepEqual(c.after,{archive_epoch:'c'.repeat(64),audience:'d'.repeat(64),entity:c.entity,source:c.source,after:'16'});
  const total=c.entity==='sms'?17:c.entity==='contacts'?1:0;
  const records=Array.from({length:Math.min(16,total-start)},(_,i)=>({id:String(start+i+1),entity:c.entity,archived:true,deleted:i===1,user_state:{favorite:i===0,marked_unread:c.entity==='sms'}}));
  return {archived:true,records,cursor:{archive_epoch:'c'.repeat(64),audience:(mode==='archive-mismatch'&&c.after?'e':'d').repeat(64),source:c.source,entity:c.entity,after:records.at(-1)?.id??String(start)}};
 }
 case 'history_detail':{
  if(mode==='archive-denied')return {error:'denied'};
  if(mode==='archive-slow')await new Promise(resolve=>setTimeout(resolve,800));
  const record={id:c.record_id,entity:c.entity,archived:true,deleted:c.record_id==='2'};
  if(record.deleted)return {...record,deleted_at:'fixture-time',content:'must stay hidden'};
  return c.entity==='contacts'?{...record,display_name:'模拟联系人',phones:[{label:'模拟',original_number:'000000',is_primary:1}]}:{...record,content:'模拟历史正文'+c.record_id};
 }
 case 'process_list':return {processes:[{pid:170,name:'rustsimhub-edge',state:'R',resident_bytes:4096},{pid:171,name:'worker',state:'S',resident_bytes:8192}],truncated:false};
 case 'wifi_scan':case 'wifi_networks':{
  const scan=c.op==='wifi_scan';if(scan&&mode==='network-fallback')return {error:'busy'};
  return {schema:1,source:scan?'station_scan':'networkmanager_cache',scan_requested:scan,hardware_mutations:false,wifi_enabled:true,scan_cache_known:true,truncated:false,omitted:0,
   networks:[{ssid:'Fixture-LAN',frequency_mhz:2412,strength:89,security:'wpa2_personal',connected:true,selectable:true},{ssid:'Fixture-Open',frequency_mhz:2412,strength:50,security:'open',connected:false,selectable:false}]};
 }
 case 'network_diagnostics':{
  if(!mode.startsWith('network-'))return {available:false};
  const applied=mode==='network-applied'&&policyWrite;
  const report=mode==='network-samples';
  const mobile=mode==='network-test-links'?[{interface:'wwan2',kind:'cellular',state:'100 (connected)',ipv4:['10.0.0.5/30'],dns_ipv4:['192.0.2.53']},{interface:'wifi-new',kind:'wifi',state:'30 (disconnected)',ipv4:['192.168.1.7/24'],dns_ipv4:['192.168.1.1']}]:[];
  return {available:true,schema:1,devices:[{interface:'wlan0',kind:'wifi',state:'100 (connected)',ipv4:['192.168.1.9/24'],dns_ipv4:['192.168.1.1']},...mobile],
    rx_bytes_per_second:report?1250000:-1,tx_bytes_per_second:report?625000:null,
    cellular:report?{signal_percent:81,operator:'Fixture Mobile',access_technologies:['lte'],
      serving_cell:{bandwidth_mhz:10,earfcn:1650,channel_derived:{band:3,downlink_mhz:1850,uplink_mhz:1755}}}:null,
    policy:applied?policyWrite:{enabled:false,limit_bytes:5000000000,reset_day:1},
    usage:{uncertain:!applied,period_start:'2026-12-01',period_end:'2027-01-01',total_bytes:1000,rx_bytes:700,tx_bytes:300,remaining_bytes:1000000},
    policy_applied:true,last_request_id:applied?policyWrite.request_id:'old'};
 }
 case 'set_network_policy':
  assert.equal(c.limit_bytes,6500000000);assert.equal(c.reset_day,15);assert.equal(c.acknowledge_meter_gap,true);assert.equal(c.enabled,true);assert.equal(policyWrite,null);
  policyWrite=c;return {request_id:c.request_id,state:'pending',apn_activated:false};
 case 'wifi_begin':assert(c.idempotency_key && c.passphrase === 'fixture-wifi');assert.equal(c.save_when_ready,false);return {trial_id:'d'.repeat(64),state:'ready',expires_in_seconds:60};
 case 'wifi_connect_status':assert(c.idempotency_key);return {trial_id:'d'.repeat(64),state:'ready',expires_in_seconds:59};
 case 'wifi_cancel':assert.equal(c.trial_id,'d'.repeat(64));return {trial_id:c.trial_id,state:'rolled_back',expires_in_seconds:0};
 case 'airsim_open_pairing':
  airsimData.window_seconds=119;
  return {code:'123456',expires_at:Math.floor(Date.now()/1000)+119,pairing_port:8765};
 case 'airsim_close_pairing':
  airsimData.window_seconds=null;
  return airsimData;
 case 'airsim_revoke':{
  const before=airsimData.pairings.length;
  airsimData.pairings=airsimData.pairings.filter(pair=>pair.id!==c.pairing_id);
  return {revoked:airsimData.pairings.length<before};
 }
 case 'update_upload_status':if(mode==='no-update-provider')return {error:'unsupported'};return {available:true,can_submit:true,receipt:updateReceipt,retention:{format:1,current:{epoch:updateReceipt?144:143,manifest_sha256:(updateReceipt?'b':'a').repeat(64)},backups:[]}};
 case 'usb_share_status':return {enabled:true,dns:'cloudflare',usb_connected:true,wifi_ready:true,ipv6_ready:false};
 case 'usb_share_set':return {enabled:c.enabled,dns:c.dns,usb_connected:true,wifi_ready:true,ipv6_ready:false};
 case 'prepare_sms':{
  assert.equal(c.line_epoch,consoleData.line);
  if(mode.startsWith('sms-review')){
   assert.equal(c.recipient,'5550100');
   assert.equal(c.text,'  '+'字'.repeat(1364)+' \\n');
   const id=fwId(80+manualSms.size);
   manualSms.set(id,{id,line:consoleData.line,state:'prepared'});return manualSms.get(id);
  }
  assert.equal(c.recipient,'10010');assert.equal(c.text,'CXYE');return {id:fwId(9),line:consoleData.line,state:'prepared'};
 }
 case 'submit_sms':{
  if(mode.startsWith('sms-review')){
   const op=manualSms.get(c.operation_id);assert.equal(op?.state,'prepared');assert.equal(op.line,consoleData.line);
   op.state=mode==='sms-review-lost'?'unknown':'submitted';
   return mode==='sms-review-lost'?{...op,id:fwId(999)}:op;
  }
  assert.equal(c.operation_id,fwId(9));return {id:c.operation_id,line:consoleData.line,state:'submitted'};
 }
 case 'sms_operation':
  if(manualSms.has(c.operation_id))return manualSms.get(c.operation_id);
  return {id:c.operation_id,line:consoleData.line,state:'submitted'};
 case 'inbox_events':case 'call_events':{
  if(c.op==='inbox_events' && !eventReadOnce){eventReadOnce=true;return {error:'denied'};}
  assert.equal(c.limit,32);
  const seq=c.after?.seq??'0';
  const events=seq==='0'?[{seq:'1',kind:c.op==='inbox_events'?'sms_received':'observed'}]:[];
  return {events,cursor:{db_epoch:fwId(1),seq:'1'}};
 }
 case 'data_roaming_status':return {available:true,enabled:roamingEnabled,version:'v'+roamingWrites,last_request_id:roamingWrites?fwId(roamingWrites):null,applied:roamingWrites>0};
 case 'prepare_data_roaming':assert.equal(roamingEnabled,false);return {version:'v'+roamingWrites,confirmation:'a'.repeat(32)};
 case 'set_data_roaming':assert.notEqual(c.enabled,roamingEnabled);assert.equal(c.confirmation,c.enabled?'a'.repeat(32):null);roamingEnabled=c.enabled;return {state:'pending',request_id:fwId(++roamingWrites)};
 case 'bluetooth_mode_status':{
  if(mode==='bluetooth-unconfigured')return {mode:'airsim',effective:'airsim',healthy:true,nas_configured:false,can_switch:true};
  const selected=blueWanted||'nassimhub';
  return {mode:selected,effective:selected,healthy:true,nas_configured:true,can_switch:true};
 }
 case 'bluetooth_mode_set':
  assert.equal(c.expected,blueWanted||'nassimhub');assert.notEqual(c.expected,c.mode);blueWanted=c.mode;
  return {mode:c.expected,effective:null,pending:c.mode,nas_configured:true};
 case 'nas_bluetooth':
  assert.equal(c.token,undefined);assert.equal(c.request.token,token);
  if(c.request.op==='airsim_status')return {enabled:true,pairings:[]};
  if(c.request.op==='airsim_open_pairing')return {code:'000042',expires_at:Math.floor(Date.now()/1000)+119};
  throw Error('Unexpected NAS Bluetooth fixture operation');
 case 'forwarding_status':return {service_action:mode==='configuration-evidence'?'completed':null,quick_test_api:mode==='quick-test',quick_test_active:false,available:true,configuration_api:true,service_management_api:true,request_receipt_api:true,retained_credentials_api:true,history_api:true,history_revision:2,history_realm:fwId(1),rules_revision:2,generation:1,enabled:false,state:'disabled',process_state_verified:true};
 case 'forwarding_log_page':return {records:[],through:'0',removable:0};
 case 'forwarding_history_prepare':assert.deepEqual(c.range.targets,[fwId(2)]);historyPlan={state:'prepared',expires_in_seconds:300,receipts:[],missing_receipts:false,not_found_is_not_proof:true,preview:{id:c.request_id,confirmation_id:fwId(4),generation:1,line:1,range:c.range,cursor:{db_epoch:fwId(1),seq:'1'},scanned:1,skipped_messages:0,already_queued_or_recorded:0,deliveries:[{id:fwId(5),message_id:fwId(6),target_id:fwId(2),rule_id:fwId(3),share:'notice'}]}};return historyPlan;
 case 'forwarding_history_request':assert.equal(c.request_id,historyPlan.preview.id);return {request_id:c.request_id,known:true,receipt:historyPlan,not_found_is_not_proof:true};
 case 'forwarding_history_cancel':assert.equal(c.confirmation_id,historyPlan.preview.confirmation_id);assert.equal(c.request_id,historyPlan.preview.id);historyPlan.state='cancelled';historyPlan.expires_in_seconds=0;return historyPlan;
 case 'forwarding_quick_test':assert.equal(mode,'quick-test');assert.equal(c.target_id,fwId(2));return {request_id:c.request_id,accepted:true,quick_test:true};
 case 'forwarding_test_request':return {request_id:c.request_id,known:true,not_found_is_not_proof:true,quick_active:false,automatic_stop_verified:true,receipt:{id:c.request_id,target_id:fwId(2),generation:1,synthetic:true,state:'confirmed'}};
 case 'forwarding_rules':return {enabled:false,generation:1,targets:[{id:fwId(2),kind:mode==='quick-test'?'bark':'webhook',credentials_redacted:true}],rules:[{id:fwId(3),targets:[fwId(2)],sender_equals:'Fixture',body_contains:null,line:null,share:'notice'}]};
 case 'setup_ap_status':case 'setup_ap_operation_status':
  return {known:true,available:true,request_key_sha256:'a'.repeat(64),operation_id:fwId(7),state:'ready',credentials_returned:false,cellular_activation:false,station_trial_api:true,station_save_api:true};
 case 'setup_ap_wifi_begin':
  assert.equal(apTrial,null);assert.equal(c.ssid,'Fixture-LAN');assert.equal(c.passphrase,'synthetic-password');apTrial=c.trial_id;
  // Fall through to the same ready receipt returned by a later read.
 case 'setup_ap_wifi_status':
  assert.equal(c.trial_id,apTrial);assert.equal(c.operation_id,fwId(7));
  return {known:true,operation_id:c.operation_id,trial_id:apTrial,state:'ready',authoritative_result:true,ap_return_verified:true,requires_confirmation:true,settings_saved:false,credentials_returned:false,cellular_activation:false};
 case 'setup_ap_wifi_confirm':
  assert.equal(apCommit,null);assert.equal(c.trial_id,apTrial);assert.equal(c.ssid,'Fixture-LAN');assert.equal(c.passphrase,'synthetic-password');apCommit=c.commit_id;
 case 'setup_ap_wifi_commit_status':
  assert.equal(c.commit_id,apCommit);assert.equal(c.operation_id,fwId(7));
  return {known:true,operation_id:c.operation_id,trial_id:apTrial,commit_id:apCommit,state:'saved',settings_saved:true,authoritative_result:true,credentials_returned:false,cellular_activation:false,not_resubmitted:true};
 case 'pending_pairings':
  pairingRead=true;await new Promise(resolve=>setTimeout(resolve,120));pairingRead=false;
  return clientState==='pending'?[{id:'e'.repeat(64),public_key:pairingKey,kind:'client',scopes:1,expires_in_seconds:180}]:[];
 case 'clients':
  if(pairingRead)return {error:'denied'};
  return [{id:'fixture-nas',kind:'nas',public_key:Array(32).fill(1),generation:1,scopes:11,active:true},
   ...(clientState==='pending'?[]:[{id:'fixture-client',kind:'client',public_key:pairingKey,generation:1,scopes:1,active:clientState==='active'}])];
 case 'approve':
  assert.equal(clientState,'pending');assert.equal(c.pairing_id,'e'.repeat(64));assert.deepEqual(c.public_key,pairingKey);assert.deepEqual(c.scopes,['status.read']);assert.equal(c.kind,'client');
  clientState='active';return {id:'fixture-client',public_key:pairingKey,kind:'client',scopes:1,active:true};
 case 'revoke':
  assert.equal(clientState,'active');assert.deepEqual(c.public_key,pairingKey);clientState='revoked';return {ok:true};
 case 'legacy_binding_status':return nasBinding?{known:true,binding:nasBinding,principal_current:true}:{known:false};
 case 'bind_legacy_checked':
  assert.equal(nasBinding,null);assert.deepEqual(c.expected_binding,{state:'absent'});assert.deepEqual(c.scopes,['status.read','sms.read','calls.read']);
  nasBinding={core_id:c.core_id,public_key:c.public_key,generation:c.expected_generation,scopes:11,binding_epoch:'a'.repeat(64)};return nasBinding;
 case 'revoke_legacy_checked':assert.equal(nasBinding.binding_epoch,c.expected_binding_epoch);nasBinding=null;return {ok:true};`);
replace("async function handle(c){", "let blueWanted=null,policyWrite=null,phoneRejected=false,eventReadOnce=false,roamingEnabled=false,roamingWrites=0,updateReceipt=null,historyPlan=null,apTrial=null,apCommit=null,nasBinding=null,pairingRead=false,clientState='pending';const pairingKey=Array(32).fill(2);const fwId=n=>'00000000-0000-4000-8000-'+String(n).padStart(12,'0');async function handle(c){");
replace("if(value.reset){calls=[];", "if(value.reset){blueWanted=null;policyWrite=null;phoneRejected=false;eventReadOnce=false;roamingEnabled=false;roamingWrites=0;apTrial=null;apCommit=null;clientState='pending';updateReceipt=null;calls=[];");
replace("if(path==='/fixture'){", `if(path==='/api/update/v1/preview' || path==='/api/update/v1/submit'){
   assert(req.headers.authorization?.startsWith('Bearer '));
   assert.equal(req.headers['x-rustsimhub-request'],'2');
   assert.equal(raw,'test application');
   const manifest='b'.repeat(64);
   if(path.endsWith('/preview')){json(res,{verified:true,epoch:144,manifest_sha256:manifest,schema_min:1,schema_max:3});return;}
   assert.equal(req.headers['x-rustsimhub-update-manifest'],manifest);
   assert(!updateReceipt);
   const received={state:'received',epoch:144,manifest_sha256:manifest,request_id:req.headers['x-rustsimhub-update-request'],phase:'running'};
   updateReceipt={...received,phase:'confirmed'};
   res.writeHead(202,{'Content-Type':'application/json'});res.end(JSON.stringify(received));return;
  }
  if(path==='/fixture'){`);
replace("case 'health':return {history_read_api:false,wifi_provisioning_api:false};", "case 'health':return {ok:true,history_read_api:mode.startsWith('archive-'),wifi_provisioning_api:false};");
replace("cpu_busy_ticks:null,cpu_total_ticks:null,load_1m:null,memory_total_bytes:null,memory_available_bytes:null,",
 "cpu_busy_ticks:mode==='network-samples'?++monitorTick*25:null,cpu_total_ticks:mode==='network-samples'?monitorTick*100:null,load_1m:null,memory_total_bytes:mode==='network-samples'?4000:null,memory_available_bytes:mode==='network-samples'?3000:null,");
replace("temperature_c:null,uptime_seconds:null};", "temperature_c:39,uptime_seconds:3600,wifi:{interface:'wlan0',connected:true,ipv4:'192.168.1.9'}};");
replace("let calls=[],assets=[],failures=[],challenges=new Map(),sequence=0,mode='ready',held=null;",`let calls=[],assets=[],failures=[],challenges=new Map(),sequence=0,mode='ready',held=null;
let monitorTick=0;const manualSms=new Map();const manualPhone=new Map();const firstSnapshot=new Set();
let consoleData={head:40,deleted:[],visibility:'0',realm:'fixture',line:7,hiddenCalls:[],summaryRead:[]};
let airsimData={enabled:true,pcm_rate:8000,pairings:[],window_seconds:null};
let setupAvailable=false,ownerKey=null;
const sms=n=>({...(mode.startsWith('comms-summary')&&n!==38?{read:consoleData.summaryRead.includes(n)||![39,41].includes(n)}:{}),id:mode==='sms-management'||mode.startsWith('records')?fwId(n):String(n),line:n%2?7:6,binary:n===8,display:{sender:'长中文服务通知'.repeat(6),timestamp:n===40?'2001-01-01T01:02:03Z':n===39?'2026-02-30T00:00:00Z':'2026-11-11 12:00:00',preview:(mode.startsWith('records')&&n===3||mode.startsWith('comms-summary')&&n===39)?'验证码 482610':'通知'+n+'：这是很长的中文合成短信内容。'.repeat(28)}});
function inboxPage(c){const rows=Array.from({length:consoleData.head},(_,i)=>consoleData.head-i).filter(n=>!consoleData.deleted.includes(n));const page=rows.filter(n=>!c.before||n<Number(c.before.seq)).slice(0,c.limit);const visibility=c.before&&mode==='changed-visibility'?String(Number(consoleData.visibility)+1):consoleData.visibility;return {messages:page.map(sms),total:rows.length,visibility_seq:visibility,cursor:{db_epoch:consoleData.realm,seq:String(page.at(-1)||0)}};}`);
replace("case 'configuration_indicator':assert.equal(c.active,false);return {ok:true};","case 'configuration_indicator':assert.equal(typeof c.active,'boolean');assert.match(c.view_id,/^[a-f0-9-]{36}$/);return {ok:true,expires_in_seconds:25};");
replace("case 'line_status':return {status:'ready',line:7};","case 'line_status':return {status:mode==='sim-absent'?'absent':'ready',line:consoleData.line};\n case 'airsim_status':return airsimData;");
replace("if(!['identity','challenge','authenticate'].includes(c.op))", "if(!['identity','challenge','authenticate','setup_challenge','setup_finish','pair_challenge','pair_proof','nas_bluetooth'].includes(c.op))");
replace("case 'identity':return {public_key:device,owner_setup_available:false};",`case 'identity':return {public_key:device,owner_setup_available:setupAvailable};
 case 'pair_challenge':{
  assert.deepEqual(c.scopes,['status.read','sms.read','calls.read']);assert.equal(c.kind,'client');assert.equal(c.token,undefined);
  const id=Buffer.from(webcrypto.getRandomValues(new Uint8Array(32))).toString('hex');
  const transcript=new TextEncoder().encode(JSON.stringify({domain:'RustSimHub.Auth.v1',purpose:'pair',instance,challenge_id:id,device_public_key:device,client_public_key:c.public_key,kind:'client',scopes:11,generation:0}));
  challenges.set(id,{client:c.public_key,transcript,purpose:'pair'});return {id,expires_in_seconds:60,transcript:Array.from(transcript),device_signature:Array.from(new Uint8Array(await subtle.sign('Ed25519',pair.privateKey,transcript)))};
 }
 case 'pair_proof':{
  const proof=challenges.get(c.challenge_id);assert.equal(proof?.purpose,'pair');challenges.delete(c.challenge_id);
  const key=await subtle.importKey('raw',new Uint8Array(proof.client),'Ed25519',false,['verify']);
  assert(await subtle.verify('Ed25519',key,new Uint8Array(c.signature),proof.transcript));
  return {pairing_id:'f'.repeat(64)};
 }
 case 'setup_challenge':{
  assert(setupAvailable&&c.setup_code==='1'.repeat(64));
  assert(Array.isArray(c.public_key)&&c.public_key.length===32);
  assert.deepEqual(Object.keys(c).sort(),['op','public_key','setup_code']);
  const id=Buffer.from(webcrypto.getRandomValues(new Uint8Array(32))).toString('hex');
  const transcript=new TextEncoder().encode(JSON.stringify({domain:'RustSimHub.Auth.v1',purpose:'bootstrap',instance,challenge_id:id,device_public_key:device,client_public_key:c.public_key,kind:'owner',scopes:1023,generation:0}));
  challenges.set(id,{client:c.public_key,transcript});return {id,expires_in_seconds:60,transcript:Array.from(transcript),device_signature:Array.from(new Uint8Array(await subtle.sign('Ed25519',pair.privateKey,transcript)))};
 }
 case 'setup_finish':{
  assert(setupAvailable&&c.setup_code==='1'.repeat(64));
  assert.deepEqual(Object.keys(c).sort(),['challenge_id','op','setup_code','signature']);
  const proof=challenges.get(c.challenge_id);assert(proof);challenges.delete(c.challenge_id);
  const key=await subtle.importKey('raw',new Uint8Array(proof.client),'Ed25519',false,['verify']);
  assert(await subtle.verify('Ed25519',key,new Uint8Array(c.signature),proof.transcript));
  ownerKey=proof.client;setupAvailable=false;
  return {owner_initialized:true};
 }
 `);
replace("const value=JSON.parse(raw);mode=value.mode||'ready';","const value=JSON.parse(raw);mode=value.mode||'ready';if(value.reset){setupAvailable=mode==='setup-required';ownerKey=null;}if(value.consoleData)Object.assign(consoleData,value.consoleData);if(value.airsimData)Object.assign(airsimData,value.airsimData);");
replace("case 'inbox_recent':return {messages:[],cursor:null,total:0};","case 'inbox_recent':return inboxPage(c);\n case 'sms_detail':{if(mode==='sms-management')return {summary:{id:c.sms_id,line:7,duplicate_candidate:c.sms_id===fwId(40)?fwId(39):null},sender:'测试发件人',timestamp:'2026-12-11',text:c.sms_id===fwId(40)?'模拟当前短信':'模拟候选旧短信',data:[]};const data=sms(Number(c.sms_id)).display;return {sender:data.sender,timestamp:data.timestamp,text:data.preview,data:[]};}\n case 'notification_read':{if(mode==='comms-summary-denied'&&c.entity==='sms')return {error:'denied'};if(mode==='comms-summary'&&c.entity==='sms')consoleData.summaryRead.push(Number(c.record_id));return {ok:true};}");
replace("case 'call_status':return {available:true,active_calls:0,live_calls:[]};",`case 'call_status':{
  const live=mode==='phone-incoming'&&!phoneRejected;
  return {available:true,active_calls:live?1:0,live_calls:live?[{id:fwId(20),line:consoleData.line,availability:'observed',direction:1,state:'ringing_in',modem_state:3}]:[]};
 }
 case 'call_history_status':
  assert(mode.startsWith('records'));
  return {through:{db_epoch:fwId(1),seq:'32'},ended:2-consoleData.hiddenCalls.length};
 case 'delete_call_history':
  assert(mode.startsWith('records'));
  assert.deepEqual(c.call_ids,[fwId(30)]);
  assert(!consoleData.hiddenCalls.includes(30));consoleData.hiddenCalls.push(30);
  return {changed:1};
 case 'clear_call_history':
  assert(mode.startsWith('records'));
  assert.deepEqual(c.through,{db_epoch:fwId(1),seq:'32'});assert.equal(c.expected,1);
  assert.deepEqual(consoleData.hiddenCalls,[30]);consoleData.hiddenCalls.push(31);
  return {changed:1};
 case 'call_detail':
  if(mode.startsWith('records')||mode.startsWith('comms-summary')){
   assert.equal(c.call_id,fwId(30));return {id:c.call_id,number:'0100000000',direction:1,state:'ended'};
  }
  assert.equal(c.call_id,fwId(20));return {id:c.call_id,line:consoleData.line,availability:'observed',number:'0100000000',state:phoneRejected?'ended':'ringing_in',modem_state:phoneRejected?7:3};
 case 'prepare_call':
  if(mode==='phone-review'){
   assert.equal(c.action,'dial');assert.equal(c.call_id,null);assert.equal(c.payload,'5550100');
   const id=fwId(60+manualPhone.size),op={id,call_id:null,line:consoleData.line,state:'prepared'};
   manualPhone.set(id,op);return {operation:op};
  }
  assert.equal(c.call_id,fwId(20));assert.equal(c.action,'hangup');assert.equal(c.line_epoch,consoleData.line);
  return {operation:{id:fwId(21),call_id:c.call_id,line:c.line_epoch,state:'prepared'}};
 case 'submit_call':
  assert.equal(c.operation_id,fwId(21));assert.equal(c.lease,null);assert.equal(c.urgent,true);assert(!phoneRejected);phoneRejected=true;
  return {operation:{id:c.operation_id,call_id:fwId(20),line:consoleData.line,state:'submitted'}};
 case 'cancel_prepared_call':{
  const op=manualPhone.get(c.operation_id);assert.equal(mode,'phone-review');assert.equal(op.state,'prepared');
  op.state='cancelled';return {operation:op};
 }
 case 'call_operation':
  if(manualPhone.has(c.operation_id))return {operation:manualPhone.get(c.operation_id)};
  assert.equal(c.operation_id,fwId(21));assert(phoneRejected);
  return {operation:{id:c.operation_id,call_id:fwId(20),line:consoleData.line,state:'submitted'}};
`);
replace("case 'calls_recent':return {calls:[],cursor:null,total:0};",`case 'calls_recent':{
  if(mode.startsWith('records')||mode.startsWith('comms-summary')){
   const calls=[30,31,32].filter(id=>!consoleData.hiddenCalls.includes(id)).map(id=>({id:fwId(id),direction:1,state:id===32?'active':'ended'}));
   return {calls,total:calls.length,cursor:{db_epoch:fwId(1),seq:'29'}};
  }
  return {calls:[{id:'ended-fixture',direction:1,state:'ended',availability:'reconciling'},{id:'unknown-fixture',direction:99,state:'unknown'}],total:2,cursor:{db_epoch:consoleData.realm,seq:'1'}};
 }`);
replace("const result=await handle(body.command);",`if(body.command.op==='airsim_status'&&mode==='airsim-denied'){res.writeHead(503);res.end();return;}
  if((body.command.op==='inbox_recent'&&mode==='denied')||(body.command.op==='challenge'&&(mode==='deny-login'||ownerKey&&JSON.stringify(body.command.public_key)!==JSON.stringify(ownerKey)))||(body.command.op==='setup_challenge'&&body.command.setup_code!=='1'.repeat(64))){res.writeHead(403);res.end();return;}
  const recovery=mode==='refresh-busy'&&['system_status','line_status','call_status','network_diagnostics','calls_recent','inbox_recent'].includes(body.command.op);
  if(recovery&&!firstSnapshot.has(body.command.op)){
   firstSnapshot.add(body.command.op);calls.push({op:body.command.op,busy:true});
   json(res,{protocol:2,id:body.id,result:{error:'busy'}});return;
  }
  const result=await handle(body.command);`);
replace("if(body.command.op==='nkn_status'&&mode==='held')await new Promise(resolve=>{held=resolve;});","if(body.command.op==='inbox_recent'&&body.command.before&&mode==='held')await new Promise(resolve=>{held=resolve;});");
replace("./fixtures/web3-web/assembly-browser.py","./test-web-console-browser.py");
const temporary=new URL('./test-web-console-fixture-'+process.pid+'.mjs',import.meta.url);
try{await writeFile(temporary,fixture);const child=spawn(process.execPath,[fileURLToPath(temporary)],{stdio:'inherit',env:process.env});assert.equal(await new Promise((resolve,reject)=>{child.on('error',reject);child.on('exit',resolve);}),0);}finally{await unlink(temporary).catch(()=>{});}
