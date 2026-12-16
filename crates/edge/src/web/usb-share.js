// SPDX-License-Identifier: AGPL-3.0-only
const knownDns = dns => dns === 'cloudflare' || dns === 'quad9';
const sameSettings = (a,b) => a.enabled === b.enabled && a.dns === b.dns;

function validStatus(reply) {
 // Older helpers report both links but predate IPv6 sharing.
 return typeof reply?.enabled === 'boolean' && knownDns(reply.dns) &&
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
  refresh.disabled=!signedIn()||!!job;
  toggle.disabled=refresh.disabled||!status;
  dns.disabled=toggle.disabled||guarded;
  stop.hidden=!guarded||!enabled;
  stop.disabled=toggle.disabled;
  dns.value=job?.change?.dns ?? status?.dns ?? '';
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
   status=reply;
   if (!reply.apply_unconfirmed) unconfirmed=null;
  } catch (error) {
   message=failureText(error,!!change);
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
  status=null;
  const active=job={change};
  draw(change?'正在应用 USB 供网设置…':'正在读取 USB 供网状态…');
  active.done=run(active);
  return active.done;
 }
 const read=()=>request();
 refresh.onclick=read;
 toggle.onclick=()=>status && request({enabled:status.apply_unconfirmed?status.enabled:!status.enabled,dns:status.dns});
 stop.onclick=()=>status?.apply_unconfirmed && status.enabled && request({enabled:false,dns:status.dns});
 dns.onchange=()=>{
  if (!status||status.apply_unconfirmed) return;
  if (!knownDns(dns.value)||dns.value===status.dns) { dns.value=status.dns;return; }
  return request({enabled:status.enabled,dns:dns.value});
 };
 return { read, reset, suspend };
}
