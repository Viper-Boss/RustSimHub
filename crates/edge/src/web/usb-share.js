// SPDX-License-Identifier: AGPL-3.0-only
const preset = dns => dns === 'cloudflare' || dns === 'quad9';
const fields = ['primary','secondary','primary6','secondary6'];
const mode = dns => preset(dns) ? dns : dns?.custom ? 'custom' : '';
function normalize(key, text) {
 if (typeof text !== 'string') return null;
 if (key.endsWith('6')) {
  if (!/^[23][0-9a-f]{3}:[0-9a-f:]{1,34}$/i.test(text)) return null;
  try { return new URL('http://['+text+']/').hostname.slice(1,-1); }
  catch { return null; }
 }
 const parts=text.split('.');
 if (parts.length!==4||parts.some(part=>!/^(?:0|[1-9]\d{0,2})$/.test(part)||+part>255)) return null;
 const [a,b,c,d]=parts.map(Number);
 return !a||a===127||a>=224||(a===169&&b===254)||(a===10&&b===55&&!c&&d<8)?null:text;
}
function inspect(raw) {
 const custom={};
 for (const key of fields) {
  const value=raw[key];
  if (value===null&&key!=='primary') {custom[key]=null;continue;}
  if (value===null) return {key,error:'请填写主 IPv4 地址。'};
  const address=normalize(key,value);
  if (!address) return {key,error:key.endsWith('6')?'请填写可通过 Wi-Fi 转发的 IPv6 地址（以 2 或 3 开头）。':'请填写有效 IPv4 地址，避开 USB 管理网段和本机地址。'};
  if (key==='secondary6'&&!custom.primary6) return {key,error:'请先填写主 IPv6 地址。'};
  if (Object.values(custom).includes(address)) return {key,error:'主、备用 DNS 请使用不同地址。'};
  custom[key]=address;
 }
 return {dns:{custom}};
}
function validDns(dns,profiles) {
 if (preset(dns)) return true;
 if (profiles!==true||mode(dns)!=='custom'||Object.keys(dns).length!==1) return false;
 const raw=dns.custom;
 if (typeof raw!=='object'||Object.keys(raw).length!==4||fields.some(k=>!(k in raw))) return false;
 const clean=inspect(raw).dns;
 return !!clean&&fields.every(k=>clean.custom[k]===raw[k]);
}
const sameDns = (a,b) => a===b || (!!a?.custom&&!!b?.custom&&fields.every(k=>a.custom[k]===b.custom[k]));
const sameSettings = (a,b) => a.enabled === b.enabled && sameDns(a.dns,b.dns);

function validStatus(reply) {
 // Older helpers report both links but predate IPv6 sharing and DNS profiles.
 return typeof reply?.enabled === 'boolean' && validDns(reply.dns,reply.dns_profiles) &&
  (reply.dns_profiles===undefined || typeof reply.dns_profiles==='boolean') &&
  typeof reply.usb_connected === 'boolean' && typeof reply.wifi_ready === 'boolean' &&
  (reply.ipv6_ready === undefined || typeof reply.ipv6_ready === 'boolean') &&
  (reply.apply_unconfirmed === undefined || typeof reply.apply_unconfirmed === 'boolean');
}

function failureText(error,writing) {
 if (error?.coreCode === 'owner_reauthentication_required' || error?.httpStatus === 401)
  return '请重新登录所有者账号，再刷新状态。';
 if (error?.coreCode === 'denied' || error?.httpStatus === 403)
  return '设备拒绝了请求，请确认已使用所有者账号登录。';
 if (error?.coreCode === 'apply_failed') return '设备未能应用 USB 供网设置。';
 if (error?.coreCode === 'busy') return 'USB 供网服务暂时不可用，请稍后刷新。';
 return writing ? '未收到有效的设备回执。' : '暂时读取不到 USB 供网状态，请稍后刷新。';
}

export function bindUsbShare({ $, auth, signedIn, sessionEpoch }) {
 let status=null,job=null,unconfirmed=null,epoch=sessionEpoch();
 const toggle=$('usb-share-toggle'),dns=$('usb-share-dns'),refresh=$('usb-share-read'),stop=$('usb-share-stop');
 const inputs=Object.fromEntries(fields.map(key=>[key,$('usb-dns-'+key)]));
 const editor=$('usb-dns-fields'),save=$('usb-dns-save'),cancel=$('usb-dns-cancel'),hint=$('usb-dns-hint');
 let dirty=false;
 function edit(user=false) {
  const live=!!status&&!job&&signedIn()&&epoch===sessionEpoch();
  const writable=live&&!status.apply_unconfirmed;
  const custom=status?.dns_profiles===true&&dns.value==='custom';
  editor.hidden=!custom;
  let next;
  for (const field of Object.values(inputs)) {
   field.disabled=!writable||!custom;
   field.removeAttribute('aria-invalid');
  }
  if (writable&&custom) {
   next=inspect(Object.fromEntries(fields.map(k=>[k,inputs[k].value.trim()||null])));
  } else if (writable&&preset(dns.value)) next={dns:dns.value};
  dirty=!!next&&(!next.dns||!sameDns(status.dns,next.dns));
  const issue=next?.error;
  if (issue&&user) inputs[next.key].setAttribute('aria-invalid','true');
  $('usb-dns-actions').hidden=!dirty;
  save.disabled=!dirty||!!issue;
  cancel.disabled=!dirty;
  toggle.disabled=!live||dirty;
  refresh.disabled=!signedIn()||!!job||dirty;
  dns.disabled=!writable;
  $('usb-dns-custom').disabled=!writable||!status?.dns_profiles;
  hint.textContent=!writable?'':issue||(dirty?
    (status.enabled?'保存将重启 USB 地址分配服务。请让接入设备重新获取网络配置。':'保存后，下次开启供网时使用这组 DNS。'):
    !status.dns_profiles?'自定义 DNS 需更新 USB 供网组件。':
    custom?'不填 IPv6 时，只下发 IPv4 DNS。':'仅影响 USB 接入设备。可选择自定义 DNS 填写路由器或其他解析地址。');
  hint.setAttribute('data-invalid',String(!!issue&&user));
  return next?.dns;
 }
 function restore() {
  const selected=job?.change?.dns??status?.dns;
  dns.value=mode(selected);
  for (const key of fields) inputs[key].value=selected?.custom?.[key]??'';
  edit();
 }
 function links() {
  const wifi=$('usb-upstream'),usb=$('usb-downstream');
  if (!wifi?.parentElement||!usb) return;
  for(const [tile,id,ok,good,bad] of [[wifi,'usb-wifi-text',status?.wifi_ready,'已就绪','未就绪'],
    [usb,'usb-link-text',status?.usb_connected,'已连接','未连接']]){
   tile.setAttribute('data-up',String(!!ok));
   $(id).textContent=status?(ok?good:bad):'—';
  }
  wifi.parentElement.setAttribute('data-live',String(!!(status?.enabled&&!status.apply_unconfirmed&&status.wifi_ready&&status.usb_connected)));
 }
 function draw(message='') {
  const enabled=status?.enabled===true, guarded=status?.apply_unconfirmed===true;
  if (status&&!guarded) {
   toggle.setAttribute('role','switch');
   toggle.setAttribute('aria-checked',String(enabled));
  } else {
   // An unknown or pending setting must not be announced as off.
   toggle.removeAttribute('role');
   toggle.removeAttribute('aria-checked');
  }
  toggle.textContent=guarded ? (enabled?'重新开启 USB 供网':'重新关闭 USB 供网') :
   status?'USB 供网':'供网状态待确认';
  restore();links();
  stop.hidden=!guarded||!enabled;
  stop.disabled=toggle.disabled;
  $('usb-share-ipv6').textContent=!status||guarded?'—':!enabled?'已关闭':
   status.ipv6_ready===true?'可自动获取地址和路由':
   status.ipv6_ready===false?'等待 USB 或 Wi-Fi IPv6':'系统组件待更新';
  const usbLink=status?.usb_connected?'检测到 USB 连接':'未检测到 USB 连接';
  const stateText=!status?'':guarded?'设备尚未确认已保存的供网设置，请重新应用。':
   !enabled?'供网已关闭，'+usbLink+'。':
   !status.usb_connected?'供网已开启，等待 USB 连接。':
   !status.wifi_ready?'供网已开启，等待 Wi-Fi 联网。':'供网已开启，USB 和 Wi-Fi 均已就绪。';
  const pending=unconfirmed&&!job&&!guarded?'设置结果尚未确认，请刷新核对。':'';
  $('usb-share-state').textContent=message+pending+stateText || (signedIn()?'等待设备状态。':'登录后读取状态。');
 }
 function reset() {
  epoch=sessionEpoch();job=null;status=null;unconfirmed=null;
  draw();
 }
 function suspend() {
  // Discard stale reads on navigation. Never unlock a second write in flight.
  if (job?.change) return;
  job=null;status=null;draw();
 }
 async function run(active) {
  const {change}=active;
  const valid=()=>active===job&&epoch===sessionEpoch()&&signedIn();
  let message='';
  try {
   let reply;
   if (change) {
    unconfirmed=change;
    reply=await auth({op:'usb_share_set',...change});
   } else {
    try { reply=await auth({op:'usb_share_status'}); }
    catch (error) {
     if (!valid()||error?.coreCode!=='busy') throw error;
     await new Promise(resolve=>setTimeout(resolve,250));
     if (!valid()) return;
     reply=await auth({op:'usb_share_status'});
    }
   }
   if (!valid()) return;
   if (reply?.error==='settings_changed') { unconfirmed=null; message='设置已在其他页面改动，请刷新后再编辑。';return; }
   if (!validStatus(reply)) {
    message='设备返回的 USB 供网状态无效。';
    return;
   }
   if (change&&(reply.apply_unconfirmed||!sameSettings(reply,change))) {
    message='设备回执与请求不一致。';
    return;
   }
   if (!change&&unconfirmed&&!reply.apply_unconfirmed)
    message=sameSettings(reply,unconfirmed)?'当前设置与上次请求一致。':'当前设置与上次请求不同。';
   if(change&&active.dnsEdit&&!reply.apply_unconfirmed)
    message=reply.enabled?'DNS 已保存，请让 USB 设备重新获取网络配置。':'DNS 已保存。';
   status=reply;
   if (!reply.apply_unconfirmed) unconfirmed=null;
  } catch (error) {
   if(error?.coreCode==='settings_changed') {unconfirmed=null;message='设置已在其他页面改动，请刷新后再编辑。';}
   else message=failureText(error,!!change);
  } finally {
   if (valid()) { job=null;draw(message); }
  }
 }
 function request(change) {
  if (!signedIn()||epoch!==sessionEpoch()) {
   reset();
   if (!signedIn()||change) return;
  }
  if (job) return job.done;
  const dnsEdit=change&&status&&!sameDns(change.dns,status.dns);
  if(change&&status?.dns_profiles) change={...change,expected:{enabled:status.enabled,dns:status.dns,apply_unconfirmed:!!status.apply_unconfirmed}};
  status=null;
  const active=job={change,dnsEdit};
  draw(change?'正在应用 USB 供网设置…':'正在读取 USB 供网状态…');
  active.done=run(active);
  return active.done;
 }
 const read=()=> {
  if(dirty&&signedIn()&&epoch===sessionEpoch()) return;
  return request();
 };
 refresh.onclick=read;
 toggle.onclick=()=>status&&!dirty&&request({enabled:status.apply_unconfirmed?status.enabled:!status.enabled,dns:status.dns});
 stop.onclick=()=>status?.apply_unconfirmed&&status.enabled&&request({enabled:false,dns:status.dns});
 dns.onchange=()=>{
  if (!status||job||status.apply_unconfirmed) return;
  if (!preset(dns.value)&&!(dns.value==='custom'&&status.dns_profiles)) {restore();return;}
  edit();
 };
 for(const input of Object.values(inputs)) input.oninput=()=>edit(true);
 cancel.onclick=()=>{if(dirty){restore();dns.focus?.();}};
 save.onclick=()=>{
  if (job||!status||!dirty||status.apply_unconfirmed) return;
  const selected=edit(true);
  if(selected&&dirty) return request({enabled:status.enabled,dns:selected});
 };
 return { read, reset, suspend };
}
