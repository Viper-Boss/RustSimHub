// SPDX-License-Identifier: AGPL-3.0-only
import { transientReadError } from './console.js';

const modes = {airsim:'AirSIM 手机蓝牙',nassimhub:'NasSimHub 蓝牙'};
const errors = {
  bluetooth_call_busy:'有通话进行中，挂断后再切换。',
  bluetooth_switch_failed:'切换失败，请刷新状态核对。',
  bluetooth_recovery_required:'蓝牙服务需要维护恢复。',
  bluetooth_nas_not_ready:'请先在维护端配置 N1 蓝牙配对。',
  bluetooth_mode_stale:'设备模式已变化，请刷新状态。',
  bluetooth_mode_unavailable:'蓝牙模式服务暂不可用，请稍后刷新。'
};
const delayDefault = ms => new Promise(resolve => setTimeout(resolve,ms));

export function bindBluetooth({$,auth,nasAuth,signedIn,sessionEpoch,login,confirm:approve=confirm,delay=delayDefault,clock=Date.now,timers=globalThis}) {
  let mode=null,target=null,binding=null,job=null,needsLogin=false,verified=false,message='',bindingMessage='',codeTimer=null;
  const canSwitch = () => signedIn() && verified && !job && !needsLogin && !mode?.pending && mode?.can_switch === true;
  // The NAS controller now also serves USB Ethernet and Wi-Fi. Bluetooth
  // mode readiness controls only the RFCOMM sidecar, never LAN authorization.
  const nasReady = () => signedIn() && !needsLogin && !mode?.pending;
  const canChoose = name => canSwitch() && Object.hasOwn(modes,name) && (name !== 'nassimhub' || mode.nas_configured);
  function clearCode() {
    timers.clearTimeout(codeTimer);
    codeTimer=null;
    bindingMessage='';
  }
  function render() {
    const ready=nasReady(), legacyBinding=$('bt-nas-binding');
    if (legacyBinding) legacyBinding.hidden=!ready;
    for (const name of Object.keys(modes)) {
      const button=$('bt-mode-'+name);
      button.disabled=!canChoose(name);
      button.setAttribute('aria-pressed',String(target===name));
      button.classList?.toggle('selected',target===name);
    }
    $('bt-mode-read').disabled=!signedIn() || !!job;
    $('bt-mode-login').hidden=signedIn() && !needsLogin;
    $('bt-mode-login').disabled=!!job;
    $('bt-mode-login').textContent=signedIn()?'重新验证所有者':'所有者登录';
    $('bt-airsim-state').textContent=!mode?'待查询':mode.effective==='airsim'?'使用中':'未启用';
    $('bt-nas-state').textContent=!mode?'待查询':mode.effective==='nassimhub'?'使用中':mode.nas_configured?'已配置':'未配置 N1';
    const apply=$('bt-mode-apply');
    apply.disabled=!canChoose(target) || (mode?.healthy===true && mode.mode===target);
    apply.textContent=apply.disabled?'切换模式':'切换到 '+modes[target];
    const selectedNas=mode?.mode==='nassimhub', toggle=$('bt-nas-toggle');
    toggle.disabled=!canChoose(selectedNas?'airsim':'nassimhub');
    toggle.textContent=selectedNas?'关闭 NasSimHub 蓝牙':'开启 NasSimHub 蓝牙';
    toggle.setAttribute('aria-pressed',String(selectedNas));
    const inactiveLabel = mode?.service_state === 'missing_dependency' || mode?.bluez_available === false
      ? '缺少系统蓝牙依赖（bluetooth.service / bluetoothd 未安装或不可用）。'
      : mode?.service_state === 'unpaired'
      ? 'AirSIM 手机蓝牙尚未配对。'
      : '蓝牙服务未运行。';
    $('bt-mode-status').textContent=message || (!signedIn()?'请先用所有者身份登录。':!mode?'等待设备状态。':
      mode.pending?'正在切换到 '+modes[mode.pending]+'…':
      (mode.effective?'当前使用 '+modes[mode.effective]+'。':inactiveLabel)+
      (mode.last_error ? errors[mode.last_error] || '上次切换未确认，请刷新状态。' : mode.nas_configured?'':'NasSimHub 需要先配置 N1 配对。'));
    $('bt-nas-binding-read').disabled=!ready || !!job;
    $('bt-nas-binding-code').disabled=!ready || !!job || !binding || binding.pairings.length!==0 || codeTimer!==null;
    const revoke=$('bt-nas-binding-revoke');
    revoke.disabled=!ready || !!job || binding?.pairings.length!==1;
    const standby=$('bt-nas-binding-standby');
    if (standby) {
      standby.hidden=binding?.pairings.length!==1;
      standby.disabled=revoke.disabled || !binding?.enabled;
    }
    if (legacyBinding) revoke.hidden=binding?.pairings.length!==1;
    $('bt-nas-binding-status').textContent=bindingMessage || (!ready?'请先验证所有者身份。':
      binding?.pairings.length?'已绑定一台 NasSimHub。':binding?'尚未绑定。':'请读取绑定状态。');
  }
  function reset() {
    mode=target=binding=job=null;
    verified=needsLogin=false;
    message='';
    clearCode();
    render();
  }
  function acceptMode(value,keepSelection=false) {
    if (!Object.hasOwn(modes,value?.mode) || typeof value.nas_configured !== 'boolean' ||
        (value.pending != null && !Object.hasOwn(modes,value.pending)) ||
        (value.effective != null && !Object.hasOwn(modes,value.effective)) ||
        (value.pending == null && (typeof value.healthy !== 'boolean' || typeof value.can_switch !== 'boolean')))
      throw Error('蓝牙模式响应无效');
    const previous=keepSelection && mode?.mode===value.mode && (target!=='nassimhub'||value.nas_configured) ? target : null;
    mode=value; target=value.pending || previous || value.mode; verified=true; needsLogin=false;
    if (!nasReady()) { binding=null; clearCode(); }
  }
  function explain(error,fallback) {
    const code=error?.coreCode;
    if (code==='denied' || code==='owner_reauthentication_required' || [401,403].includes(error?.httpStatus)) {
      needsLogin=true; verified=false; binding=null; clearCode();
      return '请重新验证所有者身份后读取状态。';
    }
    return errors[code] || fallback;
  }
  async function run(kind,action) {
    if (job || !signedIn()) return;
    const epoch=sessionEpoch(), marker={};
    const current=() => job===marker && epoch===sessionEpoch() && signedIn();
    job=marker;
    render();
    try { await action(current); }
    catch (error) {
      if (!current()) return;
      const detail=explain(error,kind==='read'?'暂时读不到蓝牙状态，请刷新。':
        kind==='mode'?'切换结果待核对，请先刷新状态。':'绑定结果未确认，请先刷新状态。');
      if (kind==='read' || kind==='mode' || needsLogin) {
        mode=target=binding=null;
        verified=false; clearCode(); message=detail;
      } else {
        binding=null; clearCode(); bindingMessage=detail;
      }
    } finally {
      if (job===marker) { job=null; render(); }
    }
  }
  async function readStatus(current) {
    for (const wait of [0,180,550,1100]) {
      if (wait) await delay(wait);
      if (!current()) return null;
      try { return await auth({op:'bluetooth_mode_status'}); }
      catch (error) { if (!transientReadError(error) || wait===1100) throw error; }
    }
  }
  async function pollPending(current, initial) {
    let status = initial;
    for (let attempt = 0; current(); attempt++) {
      acceptMode(status, attempt === 0);
      message = '';
      render();
      if (!status.pending) return;
      if (attempt === 40) { message = '切换仍在进行，请刷新状态确认。'; return; }
      await delay(800);
      if (!current()) return;
      status = await readStatus(current);
      if (!status) return;
    }
  }
  function read() {
    return run('read',async current => {
      message='正在读取设备状态…'; render();
      const state=await readStatus(current);
      if (!current() || !state) return;
      await pollPending(current, state);
    });
  }
  function apply(name=target) {
    if (!canChoose(name) || (mode.healthy && name===mode.mode) || !approve('切换到 '+modes[name]+'？当前蓝牙连接将断开。')) return;
    const expected=mode.mode;
    return run('mode',async current => {
      message='正在提交切换…'; binding=null; clearCode(); render();
      const status=await auth({op:'bluetooth_mode_set',expected,mode:name});
      if (!current()) return;
      await pollPending(current, status);
    });
  }
  async function readBinding(current) {
    const status=await nasAuth('airsim_status');
    if (!current()) return null;
    if (typeof status?.enabled !== 'boolean' || !Array.isArray(status.pairings) ||
        status.pairings.length>1 || status.pairings.some(item=>!/^[a-f0-9]{24}$/.test(item?.id))) throw Error('绑定状态无效');
    binding=status;
    const windowClosed = Object.hasOwn(status, 'window_seconds') && !(status.window_seconds > 0);
    if (status.pairings.length || codeTimer===null || windowClosed) clearCode();
    return status;
  }
  for (const name of Object.keys(modes)) $('bt-mode-'+name).onclick=() => {
    if (canChoose(name)) { target=name; render(); }
  };
  $('bt-mode-read').onclick=read;
  $('bt-mode-apply').onclick=() => apply();
  $('bt-nas-toggle').onclick=() => apply(mode?.mode==='nassimhub'?'airsim':'nassimhub');
  $('bt-mode-login').onclick=async () => {
    if (job) return;
    try { await login(); if (signedIn()) await read(); }
    catch { if (signedIn()) { message='重新验证未完成。'; render(); } }
  };
  $('bt-nas-binding-read').onclick=() => { if (nasReady()) return run('binding',readBinding); };
  $('bt-nas-binding-code').onclick=() => {
    if (!nasReady() || !binding || binding.pairings.length || codeTimer!==null) return;
    return run('binding',async current => {
      const status=await readBinding(current);
      if (!current() || !status || status.pairings.length) return;
      if (!status.enabled) {
        const updated=await nasAuth('airsim_configure',{enabled:true,pcm_rate:8000});
        if (!current()) return;
        if (updated?.enabled !== true || updated.pcm_rate !== 8000) throw Error('设备未确认启用 NasSimHub 绑定');
      }
      await issueCode(current);
    });
  };
  async function issueCode(current) {
      const result=await nasAuth('airsim_open_pairing');
      if (!current() || !nasReady()) return;
      const relSeconds = Number.isSafeInteger(result?.expires_in_seconds) ? result.expires_in_seconds
        : Number.isSafeInteger(result?.window_seconds) ? result.window_seconds : null;
      if (!/^[0-9]{6}$/.test(result?.code) || (relSeconds === null && !Number.isSafeInteger(result?.expires_at)))
        throw Error('配对码结果无效');
      const remaining = relSeconds !== null
        ? (relSeconds > 0 && relSeconds <= 120 ? relSeconds * 1000 : 0)
        : Math.min(120000, result.expires_at * 1000 - clock());
      if (remaining<=0) throw Error('设备返回的配对码已过期');
      bindingMessage='一次性配对码 '+result.code+'。请在目标 NAS 输入，不要转发。';
      codeTimer=timers.setTimeout(() => { clearCode(); bindingMessage='配对码已过期，请刷新绑定状态。'; render(); },remaining);
  }
  const standby=$('bt-nas-binding-standby');
  if (standby) standby.onclick=() => {
    if (!nasReady() || job || binding?.pairings.length!==1 || !binding.enabled) return;
    const id=binding.pairings[0].id;
    if (!approve('确认主 NAS 已停用、没有通话或升级，且备用 NAS 已核验本机身份？原授权会立即失效。若接管失败，需手动重新配对。')) return;
    return run('binding',async current => {
      const status=await readBinding(current);
      if (!current() || !status?.enabled || status.pairings[0]?.id!==id) return;
      const reply=await nasAuth('airsim_revoke',{pairing_id:id});
      if (!current()) return;
      if (reply?.revoked!==true) throw Error('设备未确认解除绑定');
      const after=await readBinding(current);
      if (!current() || !after?.enabled || after.pairings.length) return;
      await issueCode(current);
    });
  };
  $('bt-nas-binding-revoke').onclick=() => {
    if (!nasReady() || binding?.pairings.length!==1) return;
    const selected=binding.pairings[0].id;
    if (!approve('解除当前 NasSimHub 绑定？原连接将失效。')) return;
    return run('binding',async current => {
      const status=await readBinding(current);
      if (!current() || status?.pairings[0]?.id!==selected) return;
      const reply=await nasAuth('airsim_revoke',{pairing_id:selected});
      if (!current()) return;
      if (reply?.revoked!==true) throw Error('设备未确认解除绑定');
      await readBinding(current);
    });
  };
  reset();
  return {read,reset};
}
