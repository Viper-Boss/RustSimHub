// SPDX-License-Identifier: AGPL-3.0-only
import { action, byId, element, glyph } from './desk-elements.js';

const kinds = [['all','全部'], ['missed','未接'], ['in','呼入'], ['out','呼出']];
const fold = value => typeof value === 'string' ? value.normalize('NFKC').trim().toLowerCase() : '';
const digits = value => value.replace(/[\s()-]/g,'');

// The call clock uses Unix seconds. Only label an observed event, never the
// browser refresh time, the sequence number or an inferred start of ringing.
export function callDate(row) {
  const valid = seconds => Number.isSafeInteger(seconds) && seconds > 0 && seconds < 253402300800;
  const end = row.ended && valid(row.ended_at);
  if (!end && !valid(row.connected_at)) return '';
  const at = new Date(1000 * (end ? row.ended_at : row.connected_at));
  const two = n => String(n).padStart(2,'0');
  return (end ? '结束 ' : '接通 ') + at.getFullYear() + '/' + two(at.getMonth()+1) + '/' +
    two(at.getDate()) + ' ' + two(at.getHours()) + ':' + two(at.getMinutes());
}

export function bindCallLibrary(view) {
  const root = byId('callLibrary');
  const bar = element('div','call-filters');
  const search = element('label','search-box call-search');
  const input = element('input');
  input.type = 'search';
  input.autocomplete = 'off';
  input.autocapitalize = 'none';
  input.enterKeyHint = 'search';
  input.spellcheck = false;
  input.maxLength = 64;
  input.placeholder = '搜索号码或联系人';
  input.setAttribute('aria-label','在已加载通话中搜索号码或联系人');
  input.setAttribute('aria-controls','callHistory');
  search.append(glyph('search'),input);

  const group = element('div','call-types');
  group.setAttribute('role','group');
  group.setAttribute('aria-label','通话类型');
  let kind = 'all', term = '';
  const buttons = kinds.map(([key,label]) => {
    const button = action(label,()=>{ kind = key; redraw(); },null,'call-type');
    button.dataset.callKind = key;
    button.setAttribute('aria-controls','callHistory');
    const count = element('span','call-count');
    button.append(count);
    group.append(button);
    return {key,button,count};
  });
  const footer = element('div','call-filter-summary');
  const status = element('span');
  status.setAttribute('role','status');
  status.setAttribute('aria-atomic','true');
  const clear = action('重置',()=>{ reset(); redraw(); input.focus(); },null,'call-filter-reset');
  clear.setAttribute('aria-label','重置通话筛选');
  const scope = element('p','call-filter-scope','多选会重置筛选。清除范围为全部已结束记录。');
  bar.append(search,group);
  footer.append(status,clear);
  root.replaceChildren(bar,footer,scope);
  // Keep the last committed search through IME candidates and background
  // refreshes. Browsers may fire the final input before or after compositionend.
  function commit() {
    if (input.disabled) { input.value = ''; return; }
    if (term === input.value) return;
    term = input.value;
    redraw();
  }
  input.addEventListener('input',event=>{ if (!event.isComposing) commit(); });
  input.addEventListener('compositionend',commit);

  function redraw() {
    view.renderCalls();
    byId('callHistory').scrollTop = 0;
  }
  function reset() {
    term = input.value = '';
    kind = 'all';
    root.hidden = true;
    status.textContent = '';
    for (const {count} of buttons) count.textContent = '';
  }
  function filter(rows) {
    // RecordActions selects every loaded ended call. Never hide part of its
    // scope, even during a polling refresh, or while a result needs review.
    const records = view.records;
    const selected = records?.selected?.call?.size || 0;
    const selecting = !!(records?.modes?.call || selected);
    const review = !!records?.needsReview?.('call');
    const locked = selecting || review;
    if (locked) { term = input.value = ''; kind = 'all'; }
    input.disabled = locked;
    const query = fold(term), numberPart = digits(query);
    const filtered = kind !== 'all' || !!query;
    root.hidden = !rows.length && !filtered && !locked;
    clear.hidden = scope.hidden = !filtered;
    const counts = {all:0,missed:0,in:0,out:0};
    const visible = rows.filter(row => {
      const number = row.number;
      if (query && !(numberPart && digits(fold(number)).includes(numberPart)) &&
          !fold(view.book?.find(number)?.name || '').includes(query)) return false;
      counts.all++;
      if (row.kind === 'in' || row.kind === 'out') counts[row.kind]++;
      if (row.missed === true) counts.missed++;
      return kind === 'all' || (kind === 'missed' ? row.missed === true : row.kind === kind);
    });
    for (const {key,button,count} of buttons) {
      button.disabled = locked;
      button.setAttribute('aria-pressed',String(key === kind));
      count.textContent = String(counts[key]);
    }
    const more = Number.isSafeInteger(view.callsTotal) && view.callsTotal > rows.length;
    const loaded = '已加载 ' + rows.length + (more ? ' / ' + view.callsTotal : '') + ' 条';
    const summary = review ? '请先刷新核对，筛选已暂停' :
      selecting ? '已选 ' + selected + ' 条，选择期间无法筛选' :
      !filtered ? loaded : loaded + (visible.length ? ' · 匹配 ' + visible.length + ' 条' : ' · 暂无匹配');
    if (status.textContent !== summary) status.textContent = summary;
    return visible;
  }
  reset();
  return {filter,reset};
}
