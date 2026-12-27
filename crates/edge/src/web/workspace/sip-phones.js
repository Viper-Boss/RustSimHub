// SPDX-License-Identifier: AGPL-3.0-only
// Keep the management view separate from the one-time password response.
const labelOk = s => typeof s === 'string' && s === s.trim() &&
  /^[\p{L}\p{N} _-]{0,12}$/u.test(s);
const sameLines = (a,b) => !!a && !!b && a.length === b.length && a.every((line,i) =>
  ['extension','label','ring','outbound'].every(k => line[k] === b[i][k]));
const addressOk = value => typeof value === 'string' && value.split('.').length === 4 &&
  value.split('.').every(part => /^(0|[1-9][0-9]{0,2})$/.test(part) && Number(part) < 256);

export function checkedSipStatus(value) {
  const {count,registered,address,policy} = value ?? {};
  if (!Number.isInteger(count) || count < 0 || count > 3 ||
      !Number.isInteger(registered) || registered < 0 || registered >= (1 << count) ||
      !(address === null || addressOk(address)) || (registered && !address)) throw Error();
  const result = {count,registered,address,policy:null};
  if (value.account_edits !== undefined && typeof value.account_edits !== 'boolean') throw Error();
  if (value.account_edits) {
    if (count && !policy) throw Error();
    result.account_edits = true;
  }
  if (policy == null) return result; // Classic firmware still supports account management.
  if (!count || typeof policy.revision !== 'string' || !/^[0-9a-f]{32}$/.test(policy.revision) ||
      !Array.isArray(policy.lines) || policy.lines.length !== count) throw Error();
  const lines = policy.lines.map((line,i) => {
    if (line?.extension !== 201+i || !labelOk(line.label) ||
        typeof line.ring !== 'boolean' || typeof line.outbound !== 'boolean') throw Error();
    return {extension:line.extension, label:line.label, ring:line.ring, outbound:line.outbound};
  });
  result.policy = {revision:policy.revision,lines};
  return result;
}

function secretText(reply, count) {
  if (reply?.count !== count || !Array.isArray(reply.passwords) || reply.passwords.length !== count ||
      !reply.passwords.every(p=>typeof p === 'string' && /^[a-f0-9]{24}$/.test(p))) throw Error();
  return reply.passwords.map((p,i)=>String(201+i)+'  '+p).join('\n');
}

export function issuedText(reply, count, ids) {
  if (reply?.outcome !== 'saved' || reply.count !== count ||
      (count ? typeof reply.revision !== 'string' || !/^[0-9a-f]{32}$/.test(reply.revision) : reply.revision !== null) ||
      !Array.isArray(reply.issued) || reply.issued.length !== ids.length) throw Error();
  return reply.issued.map((row,i) => {
    if (row?.extension !== ids[i] || typeof row.password !== 'string' || !/^[0-9a-f]{24}$/.test(row.password)) throw Error();
    return ids[i]+'  '+row.password;
  }).join('\n');
}

export function bindSipPhones({ $, auth, signedIn, busy }) {
  const el = name => $('sip-'+name);
  const state = el('state'), create = el('create'), off = el('off'), count = el('count');
  const refresh = el('read'), list = el('lines'), save = el('save'), maintenance = el('maintenance');
  const target=el('target'), rotate=el('reset'), note=el('count-note');
  let secretRevision;
  let epoch = 0, snapshot = null, pending = false, dirty = false, draft = [], timeout;
  function tell(text, tone='') {
    state.textContent = text;
    state.dataset.tone = tone;
  }
  function hide() {
    clearTimeout(timeout);
    secretRevision=undefined;
    el('secrets').textContent = '';
    el('keys').hidden = true;
  }
  function reveal(text, revision) {
    hide();
    if (!text) return;
    secretRevision=revision;
    el('secrets').textContent=text;
    const box=el('keys');
    box.hidden=false;
    timeout=setTimeout(hide,120000);
    box.focus?.({preventScroll:true});
    box.scrollIntoView?.({block:'center',behavior:'instant'});
  }
  function controls() {
    const valid = draft.every(line=>labelOk(line.label));
    dirty = !!snapshot?.policy && !sameLines(snapshot.policy.lines,draft);
    refresh.disabled = !signedIn() || pending || dirty;
    count.disabled = create.disabled = off.disabled = pending || !snapshot || dirty;
    const modern=!!snapshot?.account_edits && snapshot.count>0;
    el('rotate').hidden=note.hidden=!modern;
    target.disabled=!modern || pending || dirty;
    rotate.disabled=target.disabled || !target.value;
    if (modern) {
      const n=Number(count.value), old=snapshot.count;
      const extra=n-old;
      create.disabled ||= extra===0;
      create.textContent=extra>0?'添加分机':extra<0?'移除分机':'调整数量';
      note.textContent=extra>0 ? '新增 '+ids(old,n).join('、')+'，原分机的密码不变。'
        : extra<0 ? '将移除 '+ids(n,old).join('、')+'，保留其余分机的密码和设置。'
        : '新增时按分机号顺序分配，减少时从末尾移除。';
    }
    save.disabled = pending || !dirty || !valid;
    el('cancel').disabled = pending;
    el('actions').hidden = !dirty;
    for (const input of list.querySelectorAll('input')) input.disabled = pending;
    if (!snapshot?.policy) return;
    const rings = draft.filter(l=>l.ring).length, calls = draft.filter(l=>l.outbound).length;
    el('summary').textContent = rings+' 台响铃 · '+calls+' 台可外拨';
    el('hint').textContent = !valid ? '名称最多 12 字，可用汉字、字母、数字、空格、短横线和下划线。'
      : !rings ? '所有座机都不响铃。来电仍可在其他已授权的客户端接听。'
      : dirty ? '保存后从下一通电话生效，原密码和注册状态保持不变。'
      : '关闭响铃后，该分机不接收来电。外呼权限可单独设置。';
    el('hint').dataset.warn = String(!valid || !rings);
  }
  function clear() {
    hide();
    snapshot = null;
    draft = [];
    list.replaceChildren();
    target.replaceChildren();
    note.textContent='';
    el('routing').hidden = true;
    el('summary').textContent = el('hint').textContent = '';
    el('server').textContent = el('phones').textContent = '—';
    off.hidden = true;
    create.textContent = '开启并生成账号';
    maintenance.open = true;
    maintenance.querySelector('summary').textContent = '设置座机账号';
    count.value = '3';
    controls();
  }
  function reset() {
    epoch++;
    pending = false;
    clear();
    refresh.disabled = true;
    tell('登录后读取状态。');
  }
  function node(tag,css,text) {
    const n = document.createElement(tag);
    if (css) n.className = css;
    if (text !== undefined) n.textContent = text;
    return n;
  }
  function edit() {
    tell('');
    controls();
  }
  function toggle(line,key,title) {
    const label = node('label','sip-switch');
    const input = node('input');
    input.type = 'checkbox';
    input.setAttribute('role','switch');
    input.setAttribute('aria-label',line.extension+' '+title);
    input.dataset.use = key;
    input.checked = line[key];
    input.onchange = () => { line[key] = input.checked; edit(); };
    label.append(node('span','',title),input);
    return label;
  }
  function ids(start,end) {
    return Array.from({length:end-start},(_,i)=>201+i+start);
  }
  function panel(status) {
    if ((secretRevision && secretRevision !== status.policy?.revision) ||
        (snapshot?.policy && snapshot.policy.revision !== status.policy?.revision)) hide();
    snapshot = status;
    const {address,registered,count:n,policy} = status;
    if (!n) hide();
    if (n) count.value = String(n);
    el('server').textContent = !n ? '未开启' : address ? address+':5060' : '等待 Wi-Fi';
    const extensions = ids(0,n);
    const online = index => !!(registered & (1<<index));
    el('phones').textContent = !n ? '未开启' : policy
      ? extensions.filter((_,i)=>online(i)).length+' / '+n+' 已注册'
      : extensions.map((id,i)=>id+(online(i)?' 已注册':' 离线')).join(' · ');
    off.hidden = !n;
    create.textContent = n ? '重新生成全部密码' : '开启并生成账号';
    maintenance.open = !n;
    maintenance.querySelector('summary').textContent = n ? '调整数量、重置密码或关闭座机' : '设置座机账号';
    draft = policy?.lines.map(l=>({...l})) ?? [];
    target.replaceChildren();
    if (status.account_edits && policy) {
      const option=(key,label)=>{const entry=node('option','',label); entry.value=key; return entry;};
      target.append(option('','选择要重置的分机'), ...draft.map(l=>option(String(l.extension),l.extension+(l.label?' · '+l.label:''))));
      if (n>1) target.append(option('all','全部分机'));
    }
    el('routing').hidden = !policy;
    list.replaceChildren(...draft.map((line,i)=>{
      const row = node('div','sip-line'), badge = node('div','sip-line-id');
      row.dataset.ext = line.extension;
      row.dataset.online = String(online(i));
      const label = node('input','sip-room');
      label.type = 'text';
      label.maxLength = 24; // One Unicode code point may occupy two UTF-16 units.
      label.placeholder = ['如 客厅','如 书房','如 卧室'][i];
      label.value = line.label;
      label.autocomplete = 'off';
      label.setAttribute('aria-label',line.extension+' 分机名称');
      label.setAttribute('aria-describedby','sip-hint');
      label.oninput = () => {
        line.label = label.value.trim();
        label.setAttribute('aria-invalid',String(!labelOk(line.label)));
        edit();
      };
      badge.append(node('b','',line.extension),node('span','',online(i)?'已注册':'离线'));
      row.append(badge,label,toggle(line,'ring','响铃'),toggle(line,'outbound','外呼'));
      return row;
    }));
    controls();
  }
  const live = stamp => stamp === epoch && signedIn();
  const read = async () => checkedSipStatus(await auth({op:'sip_status'}));
  const denied = e => ['denied','reauth_required','forbidden'].includes(e?.coreCode) || [401,403].includes(e?.httpStatus);
  function finish(stamp) {
    if (stamp !== epoch) return;
    pending = false;
    if (!signedIn()) reset();
    else controls();
  }
  function unreadAfterIssue() {
    snapshot = null;
    draft = [];
    list.replaceChildren();
    target.replaceChildren();
    el('routing').hidden = true;
    el('phones').textContent = el('server').textContent = '—';
    tell('密码已生成，请先保存密码。注册状态暂未读到，请稍后刷新。','warn');
  }
  async function editAccounts(resetTarget='', requested=Number(count.value)) {
    if (!signedIn() || pending || dirty || !snapshot?.account_edits) return;
    if (busy()) { tell('请先结束通话。','warn'); return; }
    const old=snapshot.count, revision=snapshot.policy?.revision ?? '';
    const resetAll=resetTarget==='all', resetOne=!!resetTarget && !resetAll;
    const n=resetTarget ? old : requested;
    if (resetTarget && (!old || (resetOne && !ids(0,old).map(String).includes(resetTarget)))) return;
    if (![0,1,2,3].includes(n) || (!resetTarget && n===old)) return;
    const change=resetAll ? {action:'reset_all'} : resetOne ? {action:'reset_password',extension:Number(resetTarget)}
      : {action:'set_count',count:n};
    const expected=resetAll ? ids(0,n) : resetOne ? [Number(resetTarget)] : n>old ? ids(old,n) : [];
    const question=resetAll ? '更换全部分机密码？每台座机都需要重新配置。'
      : resetOne ? '重置 '+resetTarget+' 的密码？原密码将立即失效，其他分机不变。'
      : !n ? '关闭家庭座机？将清除全部座机账号和分机设置。'
      : n<old ? '移除分机 '+ids(n,old).join('、')+'？对应的密码和设置将被清除。'
      : '新增分机 '+expected.join('、')+'？新分机默认响铃并允许使用 SIM 卡拨打外线，通话按套餐计费。';
    if (!window.confirm(question)) return;
    hide();
    const stamp=epoch;
    pending=true;
    controls();
    tell('正在更新座机账号…');
    let outcome, savedRevision, issued=false;
    try {
      try {
        const r=await auth({op:'sip_edit_accounts',revision,change});
        if (!live(stamp)) return;
        if (r?.outcome==='stale') outcome='stale';
        else {
          const text=issuedText(r,n,expected);
          if (n && r.revision===revision) throw Error();
          savedRevision=r.revision;
          outcome='saved';
          issued=!!text;
          snapshot=null;
          reveal(text,savedRevision);
        }
      } catch (e) {
        if (denied(e)) throw e;
        if (e?.coreCode==='busy') outcome='busy';
      }
      if (!live(stamp)) return;
      const s=await read();
      if (!live(stamp)) return;
      panel(s);
      if (outcome==='saved' && n===s.count && savedRevision===(s.policy?.revision??null)) {
        tell(!n ? '家庭座机已关闭。' : !issued ? '已移除末尾分机，其余分机设置不变。'
          : !old || resetAll ? '请保存上方各分机的新密码。' : '请保存上方新密码。其他分机的密码不变。','ok');
      } else if (outcome==='busy' && revision===(s.policy?.revision??'')) {
        tell('通话中或设备正忙，账号未更改。请在空闲时操作。','warn');
      } else if (outcome==='stale' || outcome==='saved') {
        hide();
        tell('座机账号已在其他页面更改，请核对当前设置。','warn');
      } else {
        tell('未收到完整回执，已读取当前设置，不会重复提交。'+(expected.length ? '若新密码未显示，可单独重置对应分机。' : ''),'warn');
      }
    } catch (e) {
      if (!live(stamp)) return;
      if (issued && !denied(e)) unreadAfterIssue();
      else {
        clear();
        tell(denied(e) ? '当前会话无权管理座机。' : '账号变更结果待核对，请刷新状态。不会重复提交。','warn');
      }
    } finally { finish(stamp); }
  }
  async function load(change) {
    if (!signedIn() || pending || dirty) return;
    if (change !== undefined) {
      if (!snapshot || ![0,1,2,3].includes(change)) return;
      if (busy()) { tell('请先结束通话。','warn'); return; }
      if (snapshot.count && !window.confirm(change ? '将更换全部分机密码，原话机需要重新配置。继续吗？' : '关闭后所有分机账号和分机设置都会失效。继续吗？')) return;
      hide();
    }
    const stamp = epoch;
    pending = true;
    controls();
    tell(change === undefined ? '正在读取…' : '正在更新座机账号…');
    let changed = false, newRevision;
    try {
      if (change !== undefined) {
        const r = await auth({op:'sip_configure',count:change});
        if (!live(stamp)) return;
        if (r?.count !== change) throw Error();
        if (change) {
          newRevision = r.revision;
          reveal(secretText(r,change),newRevision);
          snapshot = null;
        }
        changed = true;
      }
      const s = await read();
      if (!live(stamp)) return;
      if (change !== undefined && (s.count !== change || (newRevision && s.policy?.revision !== newRevision))) {
        hide();
        panel(s);
        tell('座机配置已在其他页面更改，已读取当前设置。','warn');
        return;
      }
      panel(s);
      tell(!s.count ? '家庭座机已关闭。' : !s.address ? '正在等待 Wi-Fi 上的座机服务，请稍后刷新。'
        : !s.policy ? '当前固件仅支持账号管理。' : !s.registered ? '还没有分机注册，请在座机上填写账号。' : '');
    } catch (error) {
      if (!live(stamp)) return;
      if (denied(error)) {
        clear();
        tell('当前会话无法管理座机，请验证所有者身份。','warn');
      } else if (changed && change) {
        // A successful account creation is the sole opportunity to see the
        // new credentials. Never replay it because the follow-up read failed.
        unreadAfterIssue();
      } else {
        clear();
        tell(change === undefined ? '暂时读不到座机状态，请刷新。' : '账号变更结果待核对，请刷新状态。不会重复提交。','warn');
      }
    } finally { finish(stamp); }
  }
  async function saveLines() {
    if (!signedIn() || pending || !dirty || save.disabled || !snapshot?.policy) return;
    if (busy()) { tell('请先结束通话。','warn'); return; }
    const {revision,lines} = snapshot.policy;
    if (draft.some((line,i)=>line.outbound && !lines[i].outbound) &&
        !window.confirm('将允许所选分机拨打外线，通话使用棒子的 SIM 卡并按套餐计费。继续吗？')) return;
    const stamp = epoch, wanted = draft.map(l=>({...l}));
    pending = true;
    controls();
    tell('正在保存分机设置…');
    try {
      let outcome;
      try {
        const r = await auth({op:'sip_set_lines',revision,lines:wanted});
        outcome = r?.outcome;
      } catch (e) {
        if (denied(e)) throw e;
        if (e?.coreCode === 'busy') outcome = 'busy';
      }
      if (!live(stamp)) return;
      const s = await read();
      if (!live(stamp)) return;
      if (outcome === 'busy' && s.policy?.revision === revision) {
        tell('通话中或设备正忙，修改尚未生效。请在空闲时保存。','warn');
        return;
      }
      panel(s);
      if (outcome === 'stale') tell('分机设置已在别处修改，已重新读取。请核对后再编辑。','warn');
      else if (sameLines(s.policy?.lines,wanted) && s.policy.revision !== revision) {
        tell(outcome === 'saved' ? '已保存分机设置，座机密码不变。' : '已核对，分机设置已生效。','ok');
      } else tell('未能确认本次修改，已显示设备当前设置。','warn');
    } catch (e) {
      if (!live(stamp)) return;
      clear();
      tell(denied(e) ? '当前会话无权修改分机设置。' : '保存结果待核对，请刷新状态。不会重复提交。','warn');
    } finally { finish(stamp); }
  }
  el('cancel').onclick = () => { if (!pending && snapshot) { panel(snapshot); tell('已取消修改。'); } };
  save.onclick = saveLines;
  el('hide').onclick = hide;
  refresh.onclick = () => load();
  count.onchange=target.onchange=controls;
  rotate.onclick=()=>target.value && editAccounts(target.value);
  create.onclick = () => snapshot?.account_edits ? editAccounts() : load(Number(count.value));
  off.onclick = () => {
    if (!snapshot?.account_edits) return load(0);
    return editAccounts('',0);
  };
  reset();
  return {read:()=>load(),reset};
}
