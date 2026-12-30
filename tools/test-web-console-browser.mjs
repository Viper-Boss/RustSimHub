// SPDX-License-Identifier: AGPL-3.0-only
// Reuse assembly fixture's actual static route/CSP/Auth, extend only synthetic API data.
import assert from 'node:assert/strict';
import {readFile,writeFile,unlink} from 'node:fs/promises';
import {spawn} from 'node:child_process';
import {fileURLToPath} from 'node:url';
// Check response schemas and late replies before mounting workspace widgets.
import './test-web-wifi-profiles.mjs';
import './test-web-sip-phones.mjs';
import './test-web-device-health.mjs';
import './test-web-feature-finder.mjs';
import './test-web-device-badge.mjs';
import './test-web-usb-share.mjs';
import './test-web-auto-update.mjs';
await import('./communications-checks.mjs');
await import('./call-library-checks.mjs');
await import('./link-check-checks.mjs');
await import('./compose-tools-checks.mjs');
const source=new URL('./test-web-app-assembly.mjs',import.meta.url);
let fixture=await readFile(source,'utf8');
function replace(from,to){assert.equal(fixture.split(from).length,2,'fixture seam changed: '+from);fixture=fixture.replace(from,to);}
replace("files.set('/',new URL('index.html',web));", "files.set('/',new URL('workspace/index.html',web));");
replace("   json(res,{source:'domestic',counts:[1,2,3]});return;",`   if(mode==='count-retry'){res.writeHead(503);res.end();return;}
   json(res,{source:'domestic',counts:[1,2,3]});return;`);
replace("case 'device_health':return deviceHealth(c.window_minutes);", `case 'device_health':{
   if(mode==='health-denied')return {error:'denied'};
   const info = deviceHealth(c.window_minutes);
   info.system_health = {schema:1,age_seconds:mode==='health-stale'?151:4,boot:'ok',storage:'ok',
      last_shutdown:'normal',shutdown_seconds:13,recovery:'idle',attempts:0,free_mb:387,write_mb:142,
      read_only:false,io_errors:0,pre_eol:1,life_time_a:2,life_time_b:0,blocked_unit:'synthetic private marker',
      radio_boot:{wifi:12,modem:5,last:52,resets:1,reason:'watchdog',recovery:9},
      previous_radio_boot:{wifi:14,modem:6,resets:0}};
   if(mode==='health-mismatch'&&info.trend)info.trend.window_seconds=1;
   return info;
 }`);
replace("case 'nkn_status':return report();", "case 'nkn_status':return mode.startsWith('nkn-admin-')?{error:'denied'}:report();\n case 'capabilities':assert.equal(mode,'nkn-admin-legacy');return {schema:1,nkn_status_api:false};");
const assemblyNetwork = fixture.match(/^ case 'set_network_policy':[^\n]*\n case 'network_diagnostics':\{[\s\S]+?^ \}\n(?= case 'network_status':)/m);
assert.ok(assemblyNetwork, 'base fixture network policy and diagnostics cases');
replace(assemblyNetwork[0], '');
replace("case 'prepaid_status':return {sim_ready:true,sim_tag:'11223344',enabled:false,status:'disabled',targets:[]};",`case 'prepaid_status':
  if(mode==='prepaid-read-failed')return {error:'denied'};
  return {available:true,sim_ready:true,sim_tag:'11223344',enabled:false,status:'disabled',targets:[],
   ...(mode==='network-samples'?consoleData.prepaid?.saved:null)};
 case 'prepaid_configure':{
  assert.equal(mode,'network-samples');assert.ok(consoleData.prepaid);
  const {expected_sim_tag,...config}=c.config;
  assert.equal(expected_sim_tag,'11223344');assert.equal(config.enabled,true);
  assert.equal(config.mode,'days');assert.equal(config.days,180);
  consoleData.prepaid.saved={...config,status:'ok',remaining_days:180,effective_deadline:'2026-06-30',next_reminder_date:'2026-06-15'};
  return {available:true,sim_ready:true,sim_tag:expected_sim_tag,targets:[],...consoleData.prepaid.saved};
 }`);
replace("case 'network_status':case 'sms_management_status':return {available:false};", `case 'network_status':{
  const devices=[{kind:'wifi',state:100,local_ipv4:['192.168.1.9']}];
  if(mode==='topbar-basic-down')devices.push({kind:'cellular',managed:true,state:30,local_ipv4:[]});
  if(mode==='topbar-basic-ambiguous')devices.push({kind:'cellular',managed:true,state:100,local_ipv4:['10.0.0.3']});
  // Make the intermediate "unknown" state observable before the fallback arrives.
  if(mode.startsWith('topbar-basic-'))await new Promise(resolve=>setTimeout(resolve,120));
  return {schema:1,control_api:false,hardware_mutations:false,devices};
 }
 case 'sms_management_status':return {available:mode!=='records-otp-expired'&&(mode==='sms-management'||mode==='mobile-inbox'||mode.startsWith('records')),otp_folder_api:mode.startsWith('records-otp')};
 case 'sms_otp_recent':{
  assert(mode.startsWith('records-otp'));assert.equal(c.limit,16);
  const rows=otpFixtureIds().filter(n=>!c.before||n<Number(c.before.seq));
  if(c.before)assert.equal(c.before.db_epoch,consoleData.realm);
  const shown=rows.slice(0,c.limit);
  return {messages:shown.map(n=>({id:fwId(n),otp_code:String(410000+n),
    display:{sender:'测试通知',timestamp:'2026-12-11 12:00:00',preview:'验证码 '+(410000+n)}})),
    cursor:{db_epoch:consoleData.realm,seq:String(shown.at(-1)??c.before?.seq??0)},has_more:rows.length>shown.length,visibility_seq:consoleData.visibility};
 }
 case 'sms_otp_status':
  assert.equal(mode,'records-otp');
  return {version:{db_epoch:fwId(1),seq:consoleData.visibility},head_seq:String(consoleData.head),otp_inbox:otpFixtureIds().length};
 case 'apply_sms_otp_folder':{
  assert.equal(mode,'records-otp');assert.deepEqual(c.version,{db_epoch:fwId(1),seq:consoleData.visibility});
  assert.equal(c.head_seq,String(consoleData.head));
  const rows=otpFixtureIds();assert.equal(c.expected,rows.length);
  consoleData.deleted.push(...rows);consoleData.visibility=String(Number(consoleData.visibility)+1);
  return {changed:rows.length};
 }
 case 'deleted_inbox':{
  const records=consoleData.deleted.sort((a,b)=>a-b).filter(n=>!c.after||n>Number(c.after.seq)).slice(0,c.limit);
  return {messages:records.map(n=>({...sms(n),id:fwId(n)})),cursor:{db_epoch:fwId(1),seq:String(records.at(-1)??c.after?.seq??0)}};
 }
 case 'deleted_sms_detail':return {sender:'模拟发件人',timestamp:'2026-12-11',text:mode==='mobile-inbox'?longBody:'模拟回收站正文',data:[]};
 case 'delete_sms':case 'restore_sms':{
  const n=Number(c.sms_id.split('-').at(-1));assert.equal(c.sms_id,fwId(n));const deleted=c.op==='delete_sms';
  consoleData.deleted=consoleData.deleted.filter(id=>id!==n);if(deleted)consoleData.deleted.push(n);
  if(consoleData.loseSmsReceipt)return {sms_id:fwId(99),deleted};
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
  if(mode==='archive-busy'&&c.after)return {error:'busy'};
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
 case 'wifi_profiles':case 'set_wifi_preference':{
  assert(mode.startsWith('profiles-'));
  const write=c.op==='set_wifi_preference';
  if(mode==='profiles-denied')return {error:'denied'};
  const profiles=consoleData.book??=[
    {profile_id:'a'.repeat(64),revision:'b'.repeat(64),ssid:'Studio · 2.4G',active:true,hidden:false,auto_connect:true,priority:50,retries:0},
    {profile_id:'c'.repeat(64),revision:'d'.repeat(64),ssid:'Home Office',active:false,hidden:true,auto_connect:true,priority:10,retries:2},
    {profile_id:'e'.repeat(64),revision:null,ssid:'Lab Guest',active:false,hidden:false,auto_connect:false,priority:0,retries:-1}
  ];
  if(mode==='profiles-unsafe')return {schema:1,outcome:'read',profiles:[{...profiles[0],ssid:'<img src=x>测试 & 工作室'}]};
  if(mode==='profiles-invalid')return {schema:1,outcome:'read',profiles:[profiles[0],profiles[0]]};
  if(!write)return {schema:1,outcome:'read',profiles};
  assert.deepEqual(Object.keys(c).sort(),['op','preference','profile_id','revision','token']);
  assert.equal(c.profile_id,profiles[0].profile_id);
  assert.equal(c.revision,profiles[0].revision);
  if(mode==='profiles-stale')return {schema:1,outcome:'stale',profiles};
  assert.equal(c.preference,'preferred');
  Object.assign(profiles[0],{revision:'f'.repeat(64),retries:2,priority:100});
  if(mode==='profiles-lost')return {error:'busy'};
  return {schema:1,outcome:'saved',profiles};
 }
 case 'wifi_scan':case 'wifi_networks':{
  const scan=c.op==='wifi_scan';
  if(mode==='wifi-catalogue-failed')return {error:'busy'};
  if(scan&&['network-fallback','wifi-before-ap'].includes(mode))return {error:'busy'};
  if(mode==='wifi-before-ap')return {schema:1,source:'before_setup_ap_scan',scan_requested:false,hardware_mutations:false,wifi_enabled:true,scan_cache_known:true,truncated:false,omitted:0,snapshot_age_seconds:123,
   networks:[{ssid:'Fixture-Before-AP',frequency_mhz:2412,strength:70,security:'wpa2_personal',connected:false,selectable:true}]};
  return {schema:1,source:scan?'station_scan':'networkmanager_cache',scan_requested:scan,hardware_mutations:false,wifi_enabled:true,scan_cache_known:true,truncated:false,omitted:0,
   networks:[{ssid:'Fixture-LAN',frequency_mhz:2412,strength:89,security:'wpa2_personal',connected:true,selectable:true},{ssid:'Fixture-Open',frequency_mhz:2412,strength:50,security:'open',connected:false,selectable:false}]};
 }
 case 'gnss_status':{
  assert.deepEqual(Object.keys(c).sort(),['op','token']);
  if(mode==='gnss-denied')return {error:'denied'};
  if(mode==='gnss-unsupported')return {error:'unsupported'};
  if(mode==='gnss-missing')return {schema:1,available:false};
  const cellOnly=mode==='gnss-cell';
  const enabled=mode==='gnss-enabled';
  return {schema:1,available:true,raw:!cellOnly,nmea:!cellOnly,unmanaged:false,raw_enabled:enabled,
    nmea_enabled:mode==='gnss-invalid'?'true':false,unmanaged_enabled:false,refresh_seconds:enabled?0:30};
 }
 case 'prepare_mobile_data':
  assert.equal(mode,'topbar-control');assert.equal(c.version,mobileData.version);
  assert.equal(mobileData.enabled,false);
  return {confirmation:'b'.repeat(64)};
 case 'set_mobile_data':{
  assert.equal(mode,'topbar-control');assert.equal(c.version,mobileData.version);
  assert.equal(c.enabled,!mobileData.enabled);
  assert.equal(c.confirmation,c.enabled?'b'.repeat(64):null);
  mobileData={enabled:c.enabled,version:(c.enabled?'c':'d').repeat(64),
    request_id:c.enabled?'00000000-0000-4000-8000-000000000001':'00000000-0000-4000-8000-000000000002'};
  return {request_id:mobileData.request_id,state:'pending'};
 }
 case 'network_diagnostics':{
  if(['topbar-roam-off','topbar-roam-profile','topbar-home-no-profile'].includes(mode))return {schema:1,available:true,
    devices:[{kind:'cellular',state:'30 (disconnected)'}],cellular:{registration:mode==='topbar-home-no-profile'?'home':'roaming'},
    mobile_data:mode==='topbar-roam-profile'?{available:true,enabled:false,version:'c'.repeat(64)}:
      {available:false,reason:'需要唯一、停用自动连接且能确认状态的普通蜂窝数据配置'}};
  if(['topbar-active','topbar-local','topbar-cn-prefix','topbar-cn-plus','topbar-hk','topbar-pt','topbar-control'].includes(mode)){
   const control=mode==='topbar-control';
   const band=mode==='topbar-local'?3:mode==='topbar-cn-prefix'?41:null;
   return {schema:1,available:true,
    devices:!control||mobileData.enabled?[{kind:'cellular',state:'100 (connected)',apn:'internet'}]:[],
    cellular:{operator:'CHN-UNICOM',access_technologies:['lte'],
      ...(band!==null?{serving_cell:{channel_derived:{band}}}:{}),
      ...(mode==='topbar-cn-plus'?{configured_bands:['eutran-3','eutran-41']}:{})},
    ...(control?{mobile_data:{available:true,enabled:mobileData.enabled,version:mobileData.version,
       ...(mobileData.request_id?{request_id:mobileData.request_id,state:'applied'}:{})}}:{}),
    rx_bytes_per_second:1250000,tx_bytes_per_second:625000};
  }
  if(mode==='topbar-ims')return {schema:1,available:true,
    devices:[{kind:'cellular',state:'100 (connected)',apn:'ims'}],
    rx_bytes_per_second:1250000,tx_bytes_per_second:625000};
  let wifi_counters;
  if(mode==='network-passive'||mode==='network-dual'){
    const t=++wifiTick;
    wifi_counters={ifindex:3,link_generation:7,at_ms:t*5000,
      rx_bytes:String(9007199254740993n+BigInt(t*5000)),tx_bytes:String(t*125)};
    if(mode==='network-passive')return {schema:1,available:false,wifi_counters};
  }
  if(process.env.RSH_DAILY_CONSOLE_ONLY==='1')return {available:true,schema:1,sms_storage:{used_slots:46,total_slots:50},devices:[],sample_unix_seconds:Math.floor(Date.now()/1000)};
  if(!mode.startsWith('network-'))return {available:false};
  const applied=mode==='network-applied'&&policyWrite;
  const report=mode==='network-samples'||mode==='network-dual';
  if(mode==='network-bad-signal'||mode==='network-zero-signal')return {available:true,schema:1,devices:[],
    cellular:{available:true,signal_recent:true,signal_percent:mode==='network-zero-signal'?0:139,access_technologies:[],configured_bands:[]}};
  if(mode==='network-disconnected')return {available:true,schema:1,devices:[{interface:'wlan0',kind:'wifi',state:'30 (disconnected)',ipv4:[]}],policy:{enabled:true,limit_bytes:500000000,reset_day:1},usage:{total_bytes:200000000}};
  const mobile=mode==='network-test-links'?[{interface:'wwan2',kind:'cellular',state:'100 (connected)',ipv4:['10.0.0.5/30'],dns_ipv4:['192.0.2.53']},{interface:'wifi-new',kind:'wifi',state:'30 (disconnected)',ipv4:['192.168.1.7/24'],dns_ipv4:['192.168.1.1']}]:[];
  return {available:true,schema:1,devices:[{interface:'wlan0',kind:'wifi',state:'100 (connected)',ipv4:['192.168.1.9/24'],dns_ipv4:['192.168.1.1']},...mobile],
    wifi_counters,rx_bytes_per_second:report?1250000:-1,tx_bytes_per_second:report?625000:null,
    cellular:report?{signal_recent:true,signal_percent:81,operator:'Fixture Mobile',access_technologies:['lte'],
      serving_cell:{bandwidth_mhz:10,earfcn:1650,channel_derived:{band:3,downlink_mhz:1850,uplink_mhz:1755}}}:null,
    policy:applied?policyWrite:{enabled:false,limit_bytes:5000000000,reset_day:1},
    usage:{uncertain:!applied,period_start:'2026-12-01',period_end:'2027-01-01',total_bytes:1000,rx_bytes:700,tx_bytes:300,remaining_bytes:1000000},
    policy_applied:true,last_request_id:applied?policyWrite.request_id:'old'};
 }
 case 'set_network_policy':
  assert.equal(c.limit_bytes,6500000000);assert.equal(c.reset_day,15);assert.equal(c.acknowledge_meter_gap,true);assert.equal(c.enabled,true);assert.equal(policyWrite,null);
  if(mode==='network-policy-reauth')return {error:'owner_reauthentication_required'};
  if(mode==='network-policy-denied')return {error:'denied'};
  policyWrite=c;return {request_id:c.request_id,state:'pending',apn_activated:false};
 case 'wifi_begin':assert.notEqual(mode,'wifi-readonly');assert(c.idempotency_key && c.passphrase === 'fixture-wifi');assert.equal(c.save_when_ready,false);return {trial_id:'d'.repeat(64),state:'ready',expires_in_seconds:60};
 case 'wifi_connect_status':assert(c.idempotency_key);return {trial_id:'d'.repeat(64),state:'ready',expires_in_seconds:59};
 case 'wifi_cancel':assert.equal(c.trial_id,'d'.repeat(64));return {trial_id:c.trial_id,state:'rolled_back',expires_in_seconds:0};
 case 'airsim_open_pairing':
  airsimData.window_seconds=119;
  return {code:'123456',expires_at:60,expires_in_seconds:119,pairing_port:8765};
 case 'airsim_close_pairing':
  airsimData.window_seconds=null;
  return airsimData;
 case 'airsim_revoke':{
  const before=airsimData.pairings.length;
  airsimData.pairings=airsimData.pairings.filter(pair=>pair.id!==c.pairing_id);
  return {revoked:airsimData.pairings.length<before};
 }
 case 'update_upload_status':{
  // Synthetic versions: the next upgrade rotates out the older backup.
  const updateRetention=next=>{
   const firmware=[['b',144],['a',143],['c',142],['d',141]].map(([digit,epoch])=>({epoch,manifest_sha256:digit.repeat(64)}));
   const [current,...backups]=firmware.slice(next?0:1,next?3:4);
   const slot=(version,bytes=9*1024*1024)=>({version,bytes});
   return {retention:{format:1,current,backups},cleanup:{format:1,current,rotates_out:slot(backups[1]),reclaimable:[],
     unlisted:[slot({epoch:138,manifest_sha256:'e'.repeat(64)})],omitted:0}};
  };
  if(mode==='no-update-provider')return {error:'unsupported'};
  const reserve=16*1024*1024;
  const current=updateReceipt&&mode!=='update-receipt-gap';
  return {available:true,can_submit:true,receipt:mode==='update-receipt-gap'?null:updateReceipt,
    upload_space:{available_bytes:mode==='update-low-space'?reserve-1024:reserve+24*1024*1024,reserve_bytes:reserve},
    ...updateRetention(current)};
 }
 case 'device_badge_status':
 case 'set_device_badge': {
  if(mode==='badge-denied')return {error:'denied'};
  const status=()=>({revision:consoleData.badgeRevision||'0'.repeat(32),badge:consoleData.badge||{name:'',color:'auto'}});
  if(c.op==='device_badge_status')return {outcome:'current',...status()};
  if(mode==='badge-conflict'){
    consoleData.badgeRevision='c'.repeat(32);
    consoleData.badge={name:'书房二号',color:'sky'};
  }
  if(status().revision!==c.revision)return {outcome:'stale',...status()};
  consoleData.badgeRevision=status().revision[0]==='1'?'2'.repeat(32):'1'.repeat(32);
  consoleData.badge=c.badge;
  if(mode==='badge-lost')return {error:'busy'};
  return {outcome:'saved',...status()};
 }
 case 'sip_status': {
  if(mode==='sip-denied')return {error:'denied'};
  const count=consoleData.sipCount||0, mask=(1<<count)-1;
  const policy=!count||mode==='sip-legacy'?null:{revision:consoleData.sipRevision,lines:consoleData.sipLines};
  return {count,registered:5&mask,address:count?'192.168.1.49':null,policy,account_edits:mode.startsWith('sip-edit')};
 }
 case 'sip_edit_accounts': {
  assert.ok(mode.startsWith('sip-edit'));
  const old=consoleData.sipCount||0;
  assert.equal(c.revision,old?consoleData.sipRevision:'');
  if (mode==='sip-edit-stale') return {outcome:'stale'};
  if (mode==='sip-edit-busy') return {error:'busy'};
  const edit=c.change;
  const count=edit.action==='set_count'?edit.count:old;
  assert.ok(Number.isInteger(count) && count>=0 && count<=3);
  const lines=Array.from({length:count},(_,i)=>consoleData.sipLines?.[i]||{extension:201+i,label:'',ring:true,outbound:true});
  const issued=lines.filter((line,i)=>i>=old||edit.action==='reset_all'||line.extension===edit.extension)
    .map(l=>({extension:l.extension,password:String(l.extension-200).repeat(24)}));
  consoleData.sipLines=lines;
  consoleData.sipCount=count;
  consoleData.sipRevision=count?(c.revision[0]==='d'?'e':'d').repeat(32):null;
  if (mode==='sip-edit-lost') return {error:'busy'};
  return {outcome:'saved',revision:consoleData.sipRevision,issued,count};
 }
 case 'sip_configure':
  assert.ok([0,1,2,3].includes(c.count));
  consoleData.sipCount=c.count;
  consoleData.sipRevision='a'.repeat(32);
  consoleData.sipLines=Array.from({length:c.count},(_,i)=>({extension:201+i,label:'',ring:true,outbound:true}));
  return {count:c.count,passwords:Array.from({length:c.count},(_,i)=>String(i+1).repeat(24))};
 case 'sip_set_lines':
  assert.equal(c.revision,consoleData.sipRevision);
  assert.deepEqual(c.lines.map(l=>l.extension),[201,202,203]);
  assert.ok(c.lines.every(l=>Object.keys(l).sort().join(',')==='extension,label,outbound,ring'));
  if(mode==='sip-busy')return {error:'busy'};
  if(mode==='sip-denied')return {error:'denied'};
  consoleData.sipRevision=consoleData.sipRevision[0]==='a'?'b'.repeat(32):'a'.repeat(32);
  if(mode==='sip-stale')return {outcome:'stale'};
  consoleData.sipLines=c.lines;
  return mode==='sip-lost'?{error:'busy'}:{outcome:'saved'};
 case 'usb_share_status':
  if(mode==='usb-status-failed')return {error:'denied'};
  return {enabled:mode!=='usb-change-mismatch',dns:'cloudflare',dns_profiles:mode!=='usb-legacy',usb_connected:mode!=='usb-unplugged',wifi_ready:true,ipv6_ready:mode==='usb-dual',apply_unconfirmed:mode==='usb-guarded'};
 case 'usb_share_set':
  if(mode==='usb-conflict')return {error:'settings_changed'};
  return {enabled:mode==='usb-change-mismatch'?!c.enabled:c.enabled,dns:c.dns,dns_profiles:mode!=='usb-legacy',usb_connected:true,wifi_ready:true,ipv6_ready:mode==='usb-dual'};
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
  if(c.op==='inbox_events' && (mode==='events-denied'||!eventReadOnce)){eventReadOnce=true;return {error:'denied'};}
  assert.equal(c.limit,32);
  const seq=c.after?.seq??'0';
  const events=seq==='0'?(c.op==='inbox_events'?
    [{seq:'1',kind:'sms_received'},{seq:'2',kind:'line_changed'},{seq:'3',kind:'line_status'}]:
    [{seq:'1',kind:'observed'}]):[];
  return {events,cursor:{db_epoch:fwId(1),seq:events.at(-1)?.seq??seq}};
 }
 case 'data_roaming_status':return {available:true,enabled:roamingEnabled,version:'a'.repeat(64),last_request_id:roamingWrites?fwId(roamingWrites):null,applied:roamingWrites>0};
 case 'sim_records':{
  assert.equal(c.line,consoleData.line);
  if(c.request.action==='list')return {storage:2,total:32,next:null,rows:[
    {index:1,number:'12345',text:c.contacts?'合成联系人':'<img src=x>合成卡内短信',revision:'a'.repeat(64)}]};
  assert.equal(c.request.revision,'a'.repeat(64));
  assert.equal(c.request.index,1);
  if(c.request.action==='edit')assert.equal(c.request.text,'合成修改');
  else assert.equal(c.request.action,'delete');
  return {ok:true};
 }
 case 'sim_pin_status':{
  if(mode!=='sim-card')return {state:'unlocked',protection:false,auto:'off',retries:3,ticket:'fixture',can_save:false};
  const {pin,puk,unknown,...shown}=consoleData.sim;return {...shown,ticket:'view-'+ ++consoleData.simView,can_save:shown.state==='unlocked'&&shown.protection};
 }
 case 'unlock_sim_pin':case 'change_sim_pin':case 'unblock_sim_pin':case 'set_sim_pin_protection':case 'set_sim_pin_auto':{
  const card=consoleData.sim;assert.equal(mode,'sim-card');
  if(c.ticket!=='view-'+consoleData.simView)return {error:'sim_state_changed'};
  consoleData.simView++;
  if(c.op==='set_sim_pin_auto'){card.auto=c.pin?'on':'off';return {ok:true};}
  if(card.unknown){card.unknown=false;return {error:'unlock_unconfirmed'};}
  if(c.op==='unblock_sim_pin'){
   if(c.puk!==card.puk){card.puk_retries--;return {error:'code_refused'};}
   Object.assign(card,{pin:c.new_pin,state:'unlocked',retries:3,puk_retries:10});return {ok:true};
  }
  if(c.pin!==card.pin){if(--card.retries===0)card.state='puk';return {error:'code_refused'};}
  card.retries=3;card.state='unlocked';
  if(c.op==='change_sim_pin')card.pin=c.new_pin;
  if(c.op==='set_sim_pin_protection')card.protection=c.enabled;
  return {ok:true};
 }
 case 'prepare_data_roaming':assert.equal(roamingEnabled,false);return {version:'a'.repeat(64),confirmation:'a'.repeat(32)};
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
 case 'forwarding_status':
  if(mode==='topbar-hk'||mode==='topbar-pt')return {available:true,configuration_api:true,service_management_api:true,service_action:'completed',
    process_state_verified:true,generation:2,enabled:true,state:'running',delivery_api:true,queued:0,in_flight:0,failed:mode==='topbar-hk'?0:2,unknown:0};
  if(mode==='forward-denied')return {error:'denied'};
  if(mode==='forward-combined')return {available:true,configuration_api:true,service_management_api:true,request_receipt_api:true,retained_credentials_api:true,missed_call_supported:true,rules_revision:2,generation:7,enabled:true,state:'running',process_state_verified:true,queued:0,in_flight:0,failed:0,unknown:0};
  return {service_action:mode==='configuration-evidence'?'completed':null,quick_test_api:mode==='quick-test',quick_test_active:false,available:true,configuration_api:true,service_management_api:mode!=='forward-config',request_receipt_api:true,retained_credentials_api:true,history_api:true,history_revision:2,history_realm:fwId(1),rules_revision:2,generation:1,enabled:false,state:'disabled',process_state_verified:true};
 case 'forwarding_log_page':return {records:[],through:'0',removable:0};
 case 'forwarding_history_prepare':assert.deepEqual(c.range.targets,[fwId(2)]);historyPlan={state:'prepared',expires_in_seconds:300,receipts:[],missing_receipts:false,not_found_is_not_proof:true,preview:{id:c.request_id,confirmation_id:fwId(4),generation:1,line:1,range:c.range,cursor:{db_epoch:fwId(1),seq:'1'},scanned:1,skipped_messages:0,already_queued_or_recorded:0,deliveries:[{id:fwId(5),message_id:fwId(6),target_id:fwId(2),rule_id:fwId(3),share:'notice'}]}};return historyPlan;
 case 'forwarding_history_request':assert.equal(c.request_id,historyPlan.preview.id);return {request_id:c.request_id,known:true,receipt:historyPlan,not_found_is_not_proof:true};
 case 'forwarding_history_cancel':assert.equal(c.confirmation_id,historyPlan.preview.confirmation_id);assert.equal(c.request_id,historyPlan.preview.id);historyPlan.state='cancelled';historyPlan.expires_in_seconds=0;return historyPlan;
 case 'forwarding_quick_test':assert.equal(mode,'quick-test');assert.equal(c.target_id,fwId(2));return {request_id:c.request_id,accepted:true,quick_test:true};
 case 'forwarding_test_request':return {request_id:c.request_id,known:true,not_found_is_not_proof:true,quick_active:false,automatic_stop_verified:true,receipt:{id:c.request_id,target_id:fwId(2),generation:1,synthetic:true,state:'confirmed'}};
 case 'forwarding_rules':
  if(mode==='forward-combined')return {enabled:true,generation:7,targets:[{id:fwId(2),kind:'dingtalk',credentials_redacted:true}],
    rules:['full_text','missed_call','answered_call','rejected_call','outgoing_call'].map((share,i)=>({id:fwId(i+3),targets:[fwId(2)],sender_equals:null,body_contains:null,line:null,share}))};
  return {enabled:false,generation:1,targets:[{id:fwId(2),kind:mode==='quick-test'?'bark':'webhook',credentials_redacted:true}],rules:[{id:fwId(3),targets:[fwId(2)],sender_equals:'Fixture',body_contains:null,line:null,share:'notice'}]};
 case 'setup_ap_status':case 'setup_ap_operation_status':
  return {known:true,available:true,request_key_sha256:'a'.repeat(64),operation_id:fwId(7),state:'ready',credentials_returned:false,cellular_activation:false,station_trial_api:true,station_save_api:true,
   scan:{supported:true,available:true,remaining:8,max_per_parent:8,refusal:null},expires_in_seconds:240};
 case 'setup_ap_scan_begin':case 'setup_ap_scan_status':
  assert.equal(c.operation_id,fwId(7));
  return {known:true,operation_id:c.operation_id,scan_id:c.scan_id,state:'ready',authoritative_result:true,ap_return_verified:true,historical:false,execution_started:true,refusal:null,cancel_requested:false,settings_saved:false,credentials_returned:false,cellular_activation:false,
   scan:{supported:true,available:false,remaining:7,max_per_parent:8,refusal:'cooldown',cooldown_remaining_ms:1500},parent_expires_in_seconds:230,
   snapshot:{requested_uptime_ms:100,last_scan_uptime_ms:101,completed_uptime_ms:102,omitted:0,truncated:false,networks:[{ssid:'Fixture-LAN',strength:71,frequency_mhz:2412,security:'wpa2_personal'},{ssid:'Open <b>cafe</b>',strength:40,frequency_mhz:2437,security:'open'}]}};
 case 'wifi_trial':
  assert.match(c.idempotency_key,/^[0-9a-f-]{36}$/);
  return {schema:1,wifi_only:true,activation_requested:true,rollback_verified:mode!=='wifi-unknown',cellular_activation:false,hardware_mutations:true};
 case 'setup_ap_wifi_cancel':
  assert.equal(c.trial_id,apTrial);assert.equal(c.operation_id,fwId(7));assert.equal(apCommit,null);
  discardedTrial=apTrial;apTrial=null;
  return {known:true,operation_id:c.operation_id,trial_id:c.trial_id,state:'cancelled',historical:false,cancel_requested:true,authoritative_result:true,ap_return_verified:true,requires_confirmation:false,settings_saved:false,credentials_returned:false,cellular_activation:false};
 case 'setup_ap_wifi_begin':
  assert.equal(apTrial,null);assert.equal(c.ssid,'Fixture-LAN');
  if(c.passphrase==='wrong-password')failedTrial=c.trial_id;
  else {assert.equal(c.passphrase,'synthetic-password');apTrial=c.trial_id;}
  // Fall through to the same ready receipt returned by a later read.
 case 'setup_ap_wifi_status':
  if(c.trial_id===failedTrial)return {known:true,operation_id:c.operation_id,trial_id:c.trial_id,state:'failed',failure_reason:'wrong_password',historical:false,cancel_requested:false,authoritative_result:true,ap_return_verified:true,requires_confirmation:false,settings_saved:false,credentials_returned:false,cellular_activation:false};
  if(c.trial_id===discardedTrial)return {known:true,operation_id:c.operation_id,trial_id:c.trial_id,state:'cancelled',historical:false,cancel_requested:true,authoritative_result:true,ap_return_verified:true,requires_confirmation:false,settings_saved:false,credentials_returned:false,cellular_activation:false};
  assert.equal(c.trial_id,apTrial);assert.equal(c.operation_id,fwId(7));
  return {known:true,operation_id:c.operation_id,trial_id:apTrial,state:'ready',authoritative_result:true,ap_return_verified:true,requires_confirmation:true,settings_saved:false,credentials_returned:false,cellular_activation:false};
 case 'setup_ap_wifi_confirm':
  assert.equal(apCommit,null);assert.equal(c.trial_id,apTrial);assert.equal(c.ssid,'Fixture-LAN');assert.equal(c.passphrase,'synthetic-password');apCommit=c.commit_id;
 case 'setup_ap_wifi_commit_status':
  assert.equal(c.commit_id,apCommit);assert.equal(c.operation_id,fwId(7));
  return {known:true,operation_id:c.operation_id,trial_id:apTrial,commit_id:apCommit,state:'saved',settings_saved:true,authoritative_result:true,credentials_returned:false,cellular_activation:false,not_resubmitted:true};
 case 'pending_pairings':
  if(mode==='clients-denied')return {error:'denied'};
  pairingRead=true;await new Promise(resolve=>setTimeout(resolve,120));pairingRead=false;
  return clientState==='pending'?[{id:'e'.repeat(64),public_key:pairingKey,kind:'client',scopes:1,expires_in_seconds:180}]:[];
 case 'grant_history':
  assert.equal(c.source,'a'.repeat(64));assert.deepEqual(c.entities,['sms']);
  assert.equal(c.expected_generation,1);assert.deepEqual(c.public_key,Array(32).fill(c.legacy_user===null?1:2));
  assert([null,'sample-owner'].includes(c.legacy_user));
  if(mode==='archive-denied')return {error:'denied'};
  return {ok:true,explicit_history_delegation:true,generation:mode==='archive-wrong-generation'?2:1};
 case 'revoke_history':
  assert.equal(c.source,'a'.repeat(64));assert.deepEqual(c.public_key,Array(32).fill(1));
  return {ok:true};
 case 'clients':
  if(mode.startsWith('archive-'))return [
   {id:'nas',kind:'nas',public_key:Array(32).fill(1),generation:mode==='archive-changed'?2:1,scopes:11,active:true},
   {id:'client',kind:'client',public_key:Array(32).fill(2),generation:1,scopes:3,active:true},
   {id:'owner',kind:'owner',public_key:Array(32).fill(3),generation:1,scopes:1023,active:true},
   {id:'inactive',kind:'client',public_key:Array(32).fill(4),generation:1,scopes:3,active:false}];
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
replace("async function handle(c){", "let discardedTrial=null,failedTrial=null,blueWanted=null,policyWrite=null,phoneRejected=false,eventReadOnce=false,roamingEnabled=false,roamingWrites=0,updateReceipt=null,historyPlan=null,apTrial=null,apCommit=null,nasBinding=null,pairingRead=false,clientState='pending';const pairingKey=Array(32).fill(2);const fwId=n=>'00000000-0000-4000-8000-'+String(n).padStart(12,'0');async function handle(c){");
replace("if(value.reset){calls=[];", "if(value.reset){blueWanted=null;policyWrite=null;phoneRejected=false;eventReadOnce=false;roamingEnabled=false;roamingWrites=0;apTrial=null;apCommit=null;clientState='pending';updateReceipt=null;calls=[];");
replace("if(path==='/fixture'){", `if(path==='/api/update/v1/preview' || path==='/api/update/v1/submit'){
   assert(req.headers.authorization?.startsWith('Bearer '));
   assert.equal(req.headers['x-rustsimhub-request'],'2');
   assert.equal(raw,'test application');
   const manifest='b'.repeat(64);
   if(path.endsWith('/preview')){json(res,{verified:true,epoch:144,manifest_sha256:manifest,schema_min:1,schema_max:3});return;}
   assert.equal(req.headers['x-rustsimhub-update-manifest'],manifest);
   assert(!updateReceipt);
   const received={state:'received',epoch:144,manifest_sha256:manifest,request_id:req.headers['x-rustsimhub-update-request']};
   updateReceipt={...received,phase:'confirmed'};
   res.writeHead(202,{'Content-Type':'application/json'});res.end(JSON.stringify(received));return;
  }
  if(path==='/fixture'){`);
replace("case 'health':return {history_read_api:false,wifi_provisioning_api:false};", "case 'health':return {ok:true,history_read_api:mode.startsWith('archive-'),messaging_api:mode!=='sms-readonly',nkn_status_api:mode==='nkn-admin-legacy'?undefined:mode!=='nkn-admin-off',wifi_provisioning_api:mode!=='wifi-readonly',saved_wifi_trial_api:true,wifi_preferences_api:mode.startsWith('profiles-')};");
replace("cpu_busy_ticks:null,cpu_total_ticks:null,load_1m:null,memory_total_bytes:null,memory_available_bytes:null,",
 "cpu_busy_ticks:mode==='network-samples'?++monitorTick*25:null,cpu_total_ticks:mode==='network-samples'?monitorTick*100:null,load_1m:mode==='network-samples'?0.34:null,memory_total_bytes:mode==='network-samples'?400000000:null,memory_available_bytes:mode==='network-samples'?300000000:null,");
replace("case 'system_status':return", "case 'system_status':if(mode==='hardware-failed')return {error:'denied'};return");
replace("firmware_version:'0.1.0',model:", "firmware_version:'0.1.0',...(mode==='network-samples'?{firmware_epoch:176,app_storage_total_bytes:800*1048576,app_storage_free_bytes:49*1048576,app_storage_used_bytes:699*1048576,app_storage_reserved_bytes:52*1048576}:{}),model:");
replace("model:null,kernel:null,os:null,cpu_cores:null", "model:'UFI003 4G Modem Stick',kernel:'6.12',os:'Debian GNU/Linux 13',cpu_cores:4");
replace("storage_total_bytes:null,storage_free_bytes:null,", "storage_total_bytes:mode==='network-samples'?1200000000:null,storage_free_bytes:mode==='network-samples'?450000000:null,data_storage_total_bytes:mode==='network-samples'?4000000000:null,data_storage_free_bytes:mode==='network-samples'?3000000000:null,");
replace("temperature_c:null,uptime_seconds:null};", "temperature_c:39,uptime_seconds:3600,wifi:{interface:'wlan0',connected:true,ipv4:'192.168.1.9'}};");
replace("let calls=[],assets=[],failures=[],challenges=new Map(),sequence=0,mode='ready',held=null;",`let calls=[],assets=[],failures=[],challenges=new Map(),sequence=0,mode='ready',held=null;
let monitorTick=0,wifiTick=0;const manualSms=new Map();const manualPhone=new Map();const firstSnapshot=new Set();
let consoleData={head:40,deleted:[],visibility:'0',realm:'fixture',line:7,hiddenCalls:[],summaryRead:[],simView:0,sim:null};
let airsimData={enabled:true,pcm_rate:8000,pairings:[],window_seconds:null};
let setupAvailable=false,ownerKey=null;
let mobileData={enabled:false,version:'a'.repeat(64)};
const longBody='长中文通知，核对正文与换行。'.repeat(24)+'\\n'+'A'.repeat(120)+'正文结束';
const mobileLease=()=>({call_id:fwId(20),line:consoleData.line,boot:'b'.repeat(64),generation:1,expires_in_seconds:30});
const sms=n=>({...(mode==='records-unread'?{read:false}:{}),...(mode==='sync-read'?{read:consoleData.summaryRead.includes(n)}:{}),...(mode.startsWith('comms-summary')&&n!==38?{read:consoleData.summaryRead.includes(n)||![39,41].includes(n)}:{}),id:mode==='sms-management'||mode==='mobile-inbox'||mode.startsWith('records')?fwId(n):String(n),line:n%2?7:6,binary:n===8,display:{sender:'长中文服务通知'.repeat(6),timestamp:n===40?'2001-01-01T01:02:03Z':n===39?'2026-02-30T00:00:00Z':'2026-11-11 12:00:00',preview:(mode.startsWith('records')&&n===3||mode.startsWith('comms-summary')&&n===39)?'验证码 482610':'通知'+n+'：这是很长的中文合成短信内容。'.repeat(28)}});
function otpFixtureIds(){return Array.from({length:18},(_,index)=>36-index*2).filter(id=>!consoleData.deleted.includes(id));}
function inboxPage(c){if(consoleData.denyInbox)return {error:'denied'};const rows=Array.from({length:consoleData.head},(_,i)=>consoleData.head-i).filter(n=>!consoleData.deleted.includes(n));const page=rows.filter(n=>!c.before||n<Number(c.before.seq)).slice(0,c.limit);const visibility=c.before&&mode==='changed-visibility'?String(Number(consoleData.visibility)+1):consoleData.visibility;return {messages:page.map(sms),total:rows.length,visibility_seq:visibility,cursor:{db_epoch:consoleData.realm,seq:String(page.at(-1)||0)}};}`);
replace("case 'configuration_indicator':assert.equal(c.active,false);return {ok:true};","case 'configuration_indicator':assert.equal(typeof c.active,'boolean');assert.match(c.view_id,/^[a-f0-9-]{36}$/);return {ok:true,expires_in_seconds:25};");
replace("case 'line_status':return {status:'ready',line:7};",`case 'line_status':{
  if(mode==='topbar-denied')return {error:'denied'};
  const observed=mode.startsWith('topbar-');
  const numbers={'topbar-local':'13100001234','topbar-cn-prefix':'8613100001234','topbar-cn-plus':'+8613100001234','topbar-hk':'85250001234','topbar-pt':'351910000123'};
  return {sim_records:true,status:mode==='sim-absent'?'absent':'ready',line:consoleData.line,...(observed?{
    own_number:numbers[mode]||'+12025550123',radio:{registration:['topbar-hk','topbar-pt','topbar-roam-off','topbar-roam-profile'].includes(mode)?'roaming':'home',operator:'CHN-UNICOM',signal_percent:81,access_technologies:['lte']}
  }:{})};
 }
 case 'airsim_status':return mode==='airsim-denied'?{error:'denied'}:airsimData;`);
replace("if(!['identity','challenge','authenticate'].includes(c.op))", "if(!['identity','challenge','authenticate','setup_challenge','setup_finish','pair_challenge','pair_proof','nas_bluetooth'].includes(c.op))");
replace("assert(await subtle.verify('Ed25519',key,new Uint8Array(c.signature),proof.transcript));return {token,expires_in_seconds:900};",
  "assert(await subtle.verify('Ed25519',key,new Uint8Array(c.signature),proof.transcript));if(mode==='records-otp-expired')mode='records-otp';return {token,expires_in_seconds:900};");
replace("case 'identity':return {public_key:device,owner_setup_available:false};",`case 'identity':return {public_key:mode==='identity-changed'?device.map(n=>n^1):device,owner_setup_available:setupAvailable};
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
replace("const value=JSON.parse(raw);mode=value.mode||'ready';","const value=JSON.parse(raw);mode=value.mode||'ready';if(value.reset){setupAvailable=mode==='setup-required';ownerKey=null;mobileData={enabled:false,version:'a'.repeat(64)};}if(value.consoleData)Object.assign(consoleData,value.consoleData);if(value.airsimData)Object.assign(airsimData,value.airsimData);");
replace("case 'inbox':return {messages:[],cursor:null};","case 'inbox':return mode==='records-unread'?{messages:[sms(1)],cursor:null}:{messages:[],cursor:null};");
replace("case 'inbox_recent':return {messages:[],cursor:null,total:0};","case 'inbox_recent':return inboxPage(c);\n case 'sms_detail':{if(mode==='mobile-inbox')return {summary:{id:c.sms_id,line:7},sender:'长中文通知'.repeat(8),timestamp:'2026-12-11',text:longBody,data:[]};if(mode.startsWith('records-otp')){const n=Number(c.sms_id.split('-').at(-1));return {summary:{id:c.sms_id,line:7},sender:'测试通知',timestamp:'2026-12-11 12:00:00',text:'验证码 '+(410000+n),data:[]};}if(mode==='sms-management')return {summary:{id:c.sms_id,line:7,duplicate_candidate:c.sms_id===fwId(40)?fwId(39):null},sender:'测试发件人',timestamp:'2026-12-11',text:c.sms_id===fwId(40)?'模拟当前短信':'模拟候选旧短信',data:[]};const data=sms(Number(c.sms_id)).display;return {summary:{id:mode==='wrong-message'?'mismatched':c.sms_id},sender:data.sender,timestamp:data.timestamp,text:data.preview,data:[]};}\n case 'notification_read':{if(mode==='comms-summary-denied'&&c.entity==='sms')return {error:'denied'};if(mode==='comms-summary'&&c.entity==='sms')consoleData.summaryRead.push(Number(c.record_id));return {ok:true};}");
replace("case 'call_status':return {available:true,active_calls:0,live_calls:[]};",`case 'call_status':{
  const live=['phone-incoming','phone-mobile'].includes(mode)&&!phoneRejected;
  const active=mode==='phone-mobile'&&consoleData.connected;
  if(mode==='calls-unavailable')return {available:false};
  return {available:true,control_api:mode!=='calls-readonly',active_calls:live?1:0,live_calls:live?[{id:fwId(20),line:consoleData.line,availability:'observed',direction:1,state:active?'active':'ringing_in',modem_state:active?4:3}]:[]};
 }
 case 'call_history_status':
  assert(mode.startsWith('records'));
  if(consoleData.callOwnerExpired){
   consoleData.callOwnerExpired=false;
   return {error:'owner_reauthentication_required'};
  }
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
  // Match the synthetic history below when the recent calls panel loads details.
  if(c.call_id==='ended-fixture')return {id:c.call_id,direction:1,state:'ended',availability:'reconciling'};
  if(c.call_id==='unknown-fixture')return {id:c.call_id,direction:99,state:'unknown'};
  if(mode.startsWith('records')||mode.startsWith('comms-summary')){
   assert.equal(c.call_id,fwId(30));return {id:c.call_id,number:'0100000000',direction:1,state:'ended'};
  }
  assert.equal(c.call_id,fwId(20));return {id:c.call_id,line:consoleData.line,availability:'observed',number:'0100000000',state:phoneRejected?'ended':mode==='phone-mobile'&&consoleData.connected?'active':'ringing_in',modem_state:phoneRejected?7:mode==='phone-mobile'&&consoleData.connected?4:3};
 case 'prepare_call':
  if(mode==='phone-mobile'&&!consoleData.connected){
   assert.equal(c.call_id,fwId(20));assert.equal(c.action,'accept');assert.equal(c.line_epoch,consoleData.line);
   return {operation:{id:fwId(22),call_id:c.call_id,line:c.line_epoch,state:'prepared'}};
  }
  if(mode==='phone-review'){
   assert.equal(c.action,'dial');assert.equal(c.call_id,null);assert.equal(c.payload,'5550100');
   const id=fwId(60+manualPhone.size),op={id,call_id:null,line:consoleData.line,state:'prepared'};
   manualPhone.set(id,op);return {operation:op};
  }
  assert.equal(c.call_id,fwId(20));assert.equal(c.action,'hangup');assert.equal(c.line_epoch,consoleData.line);
  return {operation:{id:fwId(21),call_id:c.call_id,line:c.line_epoch,state:'prepared'}};
 case 'submit_call':
  if(mode==='phone-mobile'&&!consoleData.connected){
   assert.equal(c.operation_id,fwId(22));assert.equal(c.lease,null);assert.equal(c.urgent,false);
   consoleData.connected=true;
   const operation={id:c.operation_id,call_id:fwId(20),line:consoleData.line,state:'submitted'};
   manualPhone.set(operation.id,operation);
   return {operation,lease:mobileLease()};
  }
  assert.equal(c.operation_id,fwId(21));assert.deepEqual(c.lease,mode==='phone-mobile'?mobileLease():null);assert.equal(c.urgent,true);assert(!phoneRejected);phoneRejected=true;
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
  if(mode.startsWith('paged-calls')){
   const count=mode==='paged-calls-new'?19:18;
   const start=c.before?Number(c.before.seq)-1:count;
   if(c.before)await new Promise(r=>setTimeout(r,180));
   const calls=Array.from({length:Math.min(start,16)},(_,i)=>({id:fwId(start-i),direction:1,state:mode==='paged-calls'&&start-i===count?'active':'ended'}));
   return {calls,total:count,cursor:{db_epoch:fwId(1),seq:String(start-calls.length+1)}};
  }
  if(mode.startsWith('records')||mode.startsWith('comms-summary')){
   const calls=[30,31,32].filter(id=>!consoleData.hiddenCalls.includes(id)).map(id=>({id:fwId(id),direction:1,state:id===32?'active':'ended'}));
   return {calls,total:calls.length,cursor:{db_epoch:fwId(1),seq:'29'}};
  }
  return {calls:[{id:'ended-fixture',direction:1,state:'ended',availability:'reconciling'},{id:'unknown-fixture',direction:99,state:'unknown'}],total:2,cursor:{db_epoch:consoleData.realm,seq:'1'}};
 }`);
replace("const result=await handle(body.command);",`if(body.command.op==='airsim_status'&&mode==='airsim-offline'){res.writeHead(503);res.end();return;}
  if((body.command.op==='inbox_recent'&&mode==='denied')||(body.command.op==='challenge'&&(mode==='deny-login'||ownerKey&&JSON.stringify(body.command.public_key)!==JSON.stringify(ownerKey)))||(body.command.op==='setup_challenge'&&body.command.setup_code!=='1'.repeat(64))){res.writeHead(403);res.end();return;}
  if((mode==='hold-message'&&body.command.op==='sms_detail')||
     (mode==='hardware-network-wait'&&body.command.op==='network_diagnostics'))
     await new Promise(resolve=>{held=resolve;});
  if(['fail-lists','deny-lists'].includes(mode) && ['inbox_recent','calls_recent'].includes(body.command.op)){
   if(mode==='fail-lists'){res.writeHead(503);res.end();return;}
   if(body.command.op==='inbox_recent'){res.writeHead(403);res.end();return;}
   json(res,{protocol:2,id:body.id,result:{error:'denied'}});return;
  }
  const recovery=mode==='refresh-busy'&&['system_status','line_status','call_status','network_diagnostics','calls_recent','inbox_recent'].includes(body.command.op);
  if(recovery&&!firstSnapshot.has(body.command.op)){
   firstSnapshot.add(body.command.op);calls.push({op:body.command.op,busy:true});
   json(res,{protocol:2,id:body.id,result:{error:'busy'}});return;
  }
  const result=await handle(body.command);`);
replace("if(body.command.op==='nkn_status'&&mode==='held')await new Promise(resolve=>{held=resolve;});","if(body.command.op==='inbox_recent'&&body.command.before&&mode==='held')await new Promise(resolve=>{held=resolve;});");
replace("./fixtures/web3-web/assembly-browser.py",process.env.RSH_NKN_ONLY==='1'?'./test-web-nkn-browser.py':process.env.RSH_USAGE_ONLY==='1'?'./test-web-usage-browser.py':'./test-web-console-browser.py');
const temporary=new URL('./test-web-console-fixture-'+process.pid+'.mjs',import.meta.url);
try{await writeFile(temporary,fixture);const child=spawn(process.execPath,[fileURLToPath(temporary)],{stdio:'inherit',env:process.env});assert.equal(await new Promise((resolve,reject)=>{child.on('error',reject);child.on('exit',resolve);}),0);}finally{await unlink(temporary).catch(()=>{});}
