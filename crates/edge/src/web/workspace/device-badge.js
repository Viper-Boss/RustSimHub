// SPDX-License-Identifier: AGPL-3.0-only
// A badge is meaningful only within this authenticated device session.
// Never store it by IP, or put it in browser titles, diagnostics or toasts.
const colors = ['teal','sky','amber','coral','violet','slate'];
const validName = text => typeof text === 'string' && text === text.trim() &&
  /^[0-9A-Za-z _\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f\u3400-\u4dbf\u4e00-\u9fff-]{1,16}$/u.test(text) &&
  /[^ _-]/.test(text);
const equal = (a,b) => a?.name === b?.name && a?.color === b?.color;

export function checkedBadge(value, write = false) {
  const {badge,revision,outcome} = value || {};
  if (typeof revision !== 'string' || !/^[a-f0-9]{32}$/.test(revision) ||
      (write ? !['stale','saved','unchanged'].includes(outcome) : outcome !== 'current') ||
      !badge || (badge.name === '' ? badge.color !== 'auto' :
        !validName(badge.name) || !colors.includes(badge.color))) throw Error();
  return {revision, outcome, name:badge.name, color:badge.color};
}

export function bindDeviceBadge({$, auth, signedIn}) {
  const field = $('badgeName'), buttons = [...$('badgeColors').querySelectorAll('button')];
  const labels = ['heroBadge','phoneBadge','smsBadge'].map(id => $(id));
  let current = null, model = 'RustSimHub 设备', color = colors[0];
  let epoch = 0, pending = false, conflict = false, locked = false, note = '';

  function paint() {
    const name = current?.name || '';
    $('workspaceModel').textContent = name || model;
    for (const label of labels) {
      label.textContent = name;
      label.hidden = !name;
    }
    for (const mark of [...labels,$('workspaceMark')]) {
      if (name) mark.dataset.badge = current.color;
      else delete mark.dataset.badge;
    }
  }

  function draft() {
    return field.value ? {name:field.value,color} : {name:'',color:'auto'};
  }

  function render() {
    const next = draft();
    const changed = !!current && !equal(current,next);
    const invalid = !!next.name && !validName(next.name);
    const disabled = pending || !current || locked;
    $('badgeNamePreview').textContent = invalid ? '检查设备名称' : next.name || model;
    $('badgePreview').dataset.badge = color;
    $('badgeCaption').textContent = changed ? '标识预览' : !current ? '设备型号' : '当前标识';
    $('badgeLength').textContent = field.value.length + ' / 16';
    field.setAttribute('aria-invalid',String(invalid));
    field.disabled = disabled;
    for (const button of buttons) {
      button.disabled = disabled;
      button.setAttribute('aria-pressed',String(button.dataset.badge === color));
    }
    $('badgeRead').disabled = pending;
    $('badgeClear').hidden = !field.value;
    $('badgeClear').disabled = disabled;
    $('badgeUndo').hidden = !(changed || conflict);
    $('badgeUndo').disabled = disabled;
    $('badgeUndo').textContent = conflict ? '采用设备值' : '撤销编辑';
    $('badgeSave').disabled = disabled || invalid || conflict || !changed;
    $('badgeSave').textContent = changed && !next.name ? '确认恢复型号' : '保存标识';
    const hint = invalid ? '使用 1 至 16 个汉字、字母或数字，允许中间空格、短横线和下划线。' :
      changed ? (next.name ? '保存后，其他浏览器刷新即可看到。' : '确认后移除名称和识别色，恢复显示型号。') :
      current?.name ? '标识已保存在这台设备上。' : '未命名时显示设备型号。';
    $('badgeState').textContent = note || hint;
  }

  function useCurrent() {
    field.value = current?.name || '';
    color = current?.name ? current.color : colors[0];
    conflict = false;
    note = '';
  }
  function reset() {
    epoch++;
    pending = false;
    locked = false;
    model = 'RustSimHub 设备';
    current = null;
    useCurrent();
    note = '登录后读取设备标识。';
    paint();
    render();
  }
  function failed(error, writing) {
    const denied = error?.coreCode === 'denied' || [401,403].includes(error?.status);
    if (denied || !current) {
      current = null;
      useCurrent();
      paint();
    }
    locked = true;
    note = denied ? '仅设备所有者可查看和修改标识。' :
      writing ? '保存结果待确认。请重新读取，不会重复提交。' :
      current ? '显示上次确认的名称。重新读取后可继续修改。' : '未读到标识，暂时显示设备型号。';
  }

  async function refresh(save = false) {
    if (!signedIn() || pending || (save && $('badgeSave').disabled)) return;
    const generation = ++epoch;
    const active = () => generation === epoch && signedIn();
    const wanted = draft(), revision = current?.revision;
    const dirty = current && !equal(current,wanted);
    pending = true;
    note = save ? '正在保存标识…' : '正在读取标识…';
    render();
    try {
      let next, busy = false;
      if (save) {
        try {
          next = checkedBadge(await auth({op:'set_device_badge',revision,badge:wanted}),true);
          if (next.outcome !== 'stale' && !equal(next,wanted)) throw Error();
        } catch (error) {
          if (!active()) return;
          if (error?.coreCode === 'denied' || [401,403].includes(error?.status)) throw error;
          busy = error?.coreCode === 'busy';
          // The rename could have succeeded before the reply was lost. Read once only.
          next = checkedBadge(await auth({op:'device_badge_status'}));
        }
      } else {
        next = checkedBadge(await auth({op:'device_badge_status'}));
      }
      if (!active()) return;
      current = next;
      locked = false;
      if (!dirty || equal(next,wanted)) {
        useCurrent();
        if (save) note = next.name ? '已确认设备标识。' : '已恢复显示设备型号。';
      } else {
        conflict = conflict || next.revision !== revision || next.outcome === 'stale';
        note = conflict ? '其他页面已更新标识。已保留你的输入，请先采用设备值再修改。' :
          busy ? '设备正忙，已保留你的输入。请稍后保存。' :
          save ? '未确认变更，已保留你的输入。' : '已重新读取，保留未保存的输入。';
      }
      paint();
    } catch (error) {
      if (active()) failed(error,save);
    } finally {
      if (active()) { pending = false; render(); }
    }
  }
  const edit = () => { if (!conflict) note = ''; render(); };
  field.addEventListener('input',edit);
  buttons.forEach(button => button.addEventListener('click', () => {
    color = button.dataset.badge;
    edit();
  }));
  $('badgeUndo').addEventListener('click', () => { useCurrent(); render(); });
  $('badgeClear').addEventListener('click', () => { field.value = ''; color = colors[0]; edit(); });
  $('badgeRead').addEventListener('click', () => refresh());
  $('badgeSave').addEventListener('click', () => refresh(true));
  reset();
  return {
    reset, read:() => refresh(),
    setModel(value) {
      if (!signedIn() || !value) return;
      model = value;
      paint();
      if (!field.value) $('badgeNamePreview').textContent = model;
    }
  };
}
