// SPDX-License-Identifier: AGPL-3.0-only
// The approved management channel supplies the device pin, realm and grant.
// A saved reference is only a hint. The device authenticates each session.
import {mount} from './app.js';
import {pin,requestId} from './contracts.js';
import init,{RecoverySessionClient} from '../wasm/rustsimhub_recovery_session.js';
import {createRecoveryBackend} from './production-backend.js';
import {getOrCreateBinding,readBinding,rememberGrant} from './security/recovery-binding.js';

const $=id=>document.getElementById(id);
const message=(text,ok=false)=>{
  $('binding-state').textContent=text;
  $('binding-state').dataset.ok=String(ok);
};
function supportIssue(){
  if(!globalThis.isSecureContext)return '需要可信的 HTTPS 页面。请检查管理入口和设备证书。';
  if(typeof navigator.bluetooth?.requestDevice!=='function')
    return '此浏览器未提供网页蓝牙。请检查蓝牙权限，或改用 Windows Chrome、Edge 或 Android Chrome。';
  if(!globalThis.indexedDB||!globalThis.crypto?.subtle||!globalThis.WebAssembly)
    return '需要本机存储、WebCrypto 和 WebAssembly 支持，无法安全加载恢复身份。';
}

async function start(){
  const issue=supportIssue();
  if(issue){$('state').textContent=issue;return;}
  await init({module_or_path:new URL('../wasm/rustsimhub_recovery_session_bg.wasm',import.meta.url)});
  const device=$('pin'),realm=$('binding-realm'),key=$('binding-key'),save=$('binding-save');
  const grant=$('binding-grant'),generation=$('binding-generation'),output=$('binding-public');
  let binding=null,version=0,reading=false,locked=false,controller;
  const matches=()=>binding?.device_pin===device.value&&binding.realm===realm.value;
  const ready=()=>!reading&&matches()&&binding.grant?.active===true;
  const backend=createRecoveryBackend({
    wasm:{RecoverySessionClient},
    onDisconnect:()=>{
      if(!controller?.connected)return;
      $('ssid').value=$('password').value='';
      void controller.disconnect().catch(()=>{$('state').textContent='连接已断开，请重新核对原请求。';});
    },
    realmForDevice:async expected=>{
      if(!ready()||binding.device_pin!==expected)throw Error('not_preapproved');
      const selected=binding,current=await readBinding(expected,selected.realm);
      if(!current?.grant?.active||current.revision!==selected.revision||
         current.public_key!==selected.public_key||binding!==selected||!ready())
        throw Error('not_preapproved');
      return selected.realm;
    },
  });
  function buttons(){
    key.disabled=reading||!pin(device.value)||!requestId(realm.value);
    save.disabled=reading||!matches()||!requestId(grant.value)||!/^[1-9][0-9]{0,18}$/.test(generation.value);
    $('selection').disabled=!ready();
  }
  function show(record){
    binding=record;
    output.value=record?.public_key||'';
    if(record?.grant?.active){
      message('已找到本机回执。请选择对应的蓝牙设备，连接时会再次核验公钥与授权。',true);
    }else{
      message(record?'请在原管理入口批准此恢复公钥，填入返回的授权编号和代次。':
        '此浏览器尚未登记。请先通过原管理入口登记，或使用已登记的浏览器。');
    }
  }
  async function refresh(create=false){
    if(locked)return;
    const turn=++version,expected=device.value,area=realm.value;
    binding=null;
    output.value=grant.value=generation.value='';
    reading=pin(expected)&&requestId(area);
    buttons();
    if(!reading){
      message(expected||area?'请核对设备公钥和登记区域标识，两个值必须来自同一设备。':'');
      return;
    }
    message('正在读取本浏览器的恢复身份…');
    try{
      const record=await (create?getOrCreateBinding:readBinding)(expected,area);
      if(turn===version)show(record);
    }catch{
      if(turn===version)message('身份不可用。请检查本机存储权限与 Ed25519 支持，保留原登记记录。');
    }finally{
      if(turn===version){reading=false;buttons();}
    }
  }
  key.onclick=()=>refresh(true);
  device.oninput=realm.oninput=()=>refresh();
  grant.oninput=generation.oninput=buttons;
  save.onclick=async()=>{
    if(locked||reading||!matches())return;
    const turn=++version,selected=binding;
    reading=true;buttons();
    try{
      const saved=await rememberGrant(selected.device_pin,selected.realm,selected.revision,{
        device_pin:selected.device_pin,realm:selected.realm,public_key:selected.public_key,
        grant:{id:grant.value,generation:generation.value,active:true}
      });
      if(turn===version){
        grant.value=generation.value='';
        show(saved);
        $('registration').open=false;
      }
    }catch{
      if(turn===version)message('未保存。请核对原授权回执，若其他标签页已更新，请重新读取公钥。');
    }finally{
      if(turn===version){reading=false;buttons();}
    }
  };
  controller=mount({client:backend,onState:view=>{
    locked=view.busy||view.connected;
    device.disabled=$('binding').disabled=locked;
    if(view.message==='not_preapproved'){
      binding=null;output.value='';buttons();
      message('登记信息已变化，请重新读取本浏览器的恢复公钥。');
    }
  }});
  await refresh();
}
start().catch(()=>{
  $('binding').disabled=$('selection').disabled=true;
  $('state').textContent='恢复页面未准备好。请检查浏览器权限与资源完整性，未连接设备。';
});
