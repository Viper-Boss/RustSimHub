// SPDX-License-Identifier: AGPL-3.0-only
export function bindUsbShare({ $, auth, signedIn, sessionEpoch }) {
 let usbShare=null,usbShareJob=null;
 function drawUsbShare(message=''){
  const enabled=usbShare?.enabled===true;
  const toggle=$('usb-share-toggle');
  toggle.setAttribute('aria-checked',String(enabled));
  toggle.textContent=enabled?'关闭 USB 供网':'开启 USB 供网';
  toggle.disabled=!signedIn()||!usbShare||!!usbShareJob;
  $('usb-share-read').disabled=!signedIn()||!!usbShareJob;
  $('usb-share-dns').disabled=!signedIn()||!usbShare||!!usbShareJob;
  if(usbShare)$('usb-share-dns').value=usbShare.dns;
  $('usb-share-ipv6').textContent=!usbShare?'—':!enabled?'已关闭':
   usbShare.ipv6_ready===true?'可自动获取地址和路由':
   usbShare.ipv6_ready===false?'等待 USB 或 Wi-Fi IPv6':'系统组件待更新';
  $('usb-share-state').textContent=message||(!usbShare?'等待设备状态。':
   !enabled?'供网已关闭，USB 管理连接仍可用。':
   !usbShare.usb_connected?'供网已开启，等待 USB 连接。':
   !usbShare.wifi_ready?'供网已开启，等待 Wi-Fi 联网。':'供网已开启，USB 和 Wi-Fi 均已就绪。');
 }
 function resetUsbShare(){
  usbShare=null;usbShareJob=null;drawUsbShare('登录后读取状态。');
 }
 async function usbShareRequest(change){
  if(!signedIn()||usbShareJob)return;
  const job={},epoch=sessionEpoch(),valid=()=>job===usbShareJob&&epoch===sessionEpoch()&&!!signedIn();
  usbShareJob=job;drawUsbShare(change?'正在应用 USB 供网设置…':'正在读取 USB 供网状态…');
  let message='';
  try{
   const reply=await auth(change?{op:'usb_share_set',...change}:{op:'usb_share_status'});
   if(!valid())return;
   if(typeof reply?.enabled!=='boolean'||!['cloudflare','quad9'].includes(reply.dns))throw Error('USB share receipt');
   usbShare=reply;
  }catch(error){
   if(!valid())return;
   usbShare=null;
   message=error?.coreCode==='owner_reauthentication_required'?'请重新登录管理员账号，再刷新状态。':
    change?'未确认设置结果。请先刷新核对。':'暂时读取不到 USB 供网。请确认系统组件已安装。';
  }finally{
   if(valid()){usbShareJob=null;drawUsbShare(message);}
  }
 }
 function readUsbShare(){return usbShareRequest();}
 $('usb-share-read').onclick=()=>void readUsbShare();
 $('usb-share-toggle').onclick=()=>{if(usbShare)void usbShareRequest({enabled:!usbShare.enabled,dns:$('usb-share-dns').value});};
 $('usb-share-dns').onchange=()=>{if(usbShare)void usbShareRequest({enabled:usbShare.enabled,dns:$('usb-share-dns').value});};
 return { read:readUsbShare, reset:resetUsbShare };
}
