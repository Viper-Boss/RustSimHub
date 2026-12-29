// SPDX-License-Identifier: AGPL-3.0-only
import { action, avatar, byId as $, element, glyph } from './desk-elements.js';
import { contactNumber, filterContacts } from './contact-data.js';
import { smsBodyText, smsDetailText } from '/sms-management.js';
import { smsTime } from '/console.js';

const uuid = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/;
const sequence = value => typeof value === 'string' && /^(?:0|[1-9]\d{0,18})$/.test(value) && BigInt(value) < 9223372036854775807n;
const bounded = (value, size) => typeof value === 'string' && Array.from(value).length <= size;
const MAX_DOM_RESULTS = 160;
const changed = () => Object.assign(Error('短信列表已变化'),{coreCode:'records_changed'});

export function checkedPage(raw, prior, inbox, seen) {
  const {messages,cursor,visibility_seq:visibility,has_more:more} = raw || {};
  if (typeof more !== 'boolean' || !sequence(visibility) || !sequence(cursor?.seq) ||
      typeof cursor.db_epoch !== 'string' || !uuid.test(cursor.db_epoch) ||
      !Array.isArray(messages) || messages.length > 16 ||
      (more || messages.length) && cursor.seq === '0') throw Error('无效的搜索页');
  if (prior && (cursor.db_epoch !== prior.cursor.db_epoch || visibility !== prior.visibility ||
      BigInt(cursor.seq) >= BigInt(prior.cursor.seq)) ||
      inbox && (cursor.db_epoch !== inbox.realm || visibility !== inbox.visibility)) throw changed();
  const ids = new Set();
  for (const item of messages) {
    if (typeof item?.id !== 'string' || !uuid.test(item.id) || ids.has(item.id) || seen.has(item.id) ||
        !Number.isSafeInteger(item.line) || item.line <= 0 || typeof item.binary !== 'boolean' ||
        !bounded(item.display?.sender,64) || !bounded(item.display?.timestamp,48) ||
        !bounded(item.display?.preview,98)) throw Error('无效的搜索结果');
    ids.add(item.id);
  }
  return {messages,cursor,visibility,more};
}

export function validTerm(value) {
  return typeof value === 'string' && !!value.trim() && Array.from(value.trim()).length <= 64 &&
    !/[\u0000-\u001f\u007f-\u009f]/.test(value);
}

function highlight(node, text, term) {
  if (!term) { node.textContent = text; return; }
  // Escape punctuation. Use text nodes even for a message that looks like HTML.
  const pattern = new RegExp(term.replace(/[.*+?^$()|[\]\\{}]/g,'\\$&'),'giu');
  let offset = 0;
  for (const match of text.matchAll(pattern)) {
    node.append(text.slice(offset,match.index), element('mark','',match[0]));
    offset = match.index + match[0].length;
    if (node.childNodes.length >= 80) break;
  }
  node.append(text.slice(offset));
}

export function bindInboxSearch(view, {compose}) {
  const dialog = $('archiveSearch'), input = $('archiveTerm'), submit = $('archiveSubmit');
  const current = $('archiveCurrent'), panes = $('archivePanes'), hits = $('archiveHits');
  const preview = $('archivePreview'), more = $('archiveMore'), status = $('archiveStatus');
  const fields = [...dialog.querySelectorAll('[data-archive-field]')];
  let field = 'any', generation = 0, detailGeneration = 0, selected = null;
  let state = null, session = null, searching = false;
  const active = () => session !== null && view.current(session) && dialog.classList.contains('open');
  const currentLine = () => view.line?.status === 'ready' && Number.isSafeInteger(view.line.line) && view.line.line>0 ? view.line.line : null;
  const inbox = () => view.inboxCursor?.db_epoch && typeof view.inboxVisibility==='string'
    ? {realm:view.inboxCursor.db_epoch,visibility:view.inboxVisibility} : null;

  function busy(value) {
    searching = value;
    submit.disabled = more.disabled = value;
    dialog.setAttribute('aria-busy',String(value));
  }
  function clear(note = '') {
    generation++;
    detailGeneration++;
    selected = state = null;
    busy(false);
    status.textContent = note;
    preview.replaceChildren();
    hits.replaceChildren();
    panes.hidden = more.hidden = true;
    panes.classList.remove('previewing');
  }
  function close() {
    session = null;
    clear();
    input.value = '';
    current.checked = false;
    $('archiveAliases').replaceChildren();
  }
  function invalidate(reason = '收件箱已更新，请重新搜索') {
    if (active()) {
      current.disabled = !currentLine();
      if (current.disabled) current.checked = false;
      clear(reason);
    }
  }
  function aliases() {
    const target = $('archiveAliases');
    target.replaceChildren();
    if (!active() || !input.value.trim() || field === 'body') return;
    for (const row of filterContacts(view.book.rows(),input.value).slice(0,3)) {
      target.append(action(row.name+' · '+row.tel, () => {
        if (view.book.find(row.tel) === row) setExact(row.tel);
      },'book'));
    }
  }
  function setField(value) {
    field = value;
    for (const button of fields) {
      button.setAttribute('aria-pressed',String(button.dataset.archiveField === value));
      if (button.dataset.archiveField === 'sender') {
        button.textContent = value === 'exact_sender' ? '精确号码' : '发件人';
        button.setAttribute('aria-pressed',String(['sender','exact_sender'].includes(value)));
      }
    }
  }
  function edit() {
    if (field === 'exact_sender') setField('sender');
    clear(input.value ? '按回车或点搜索，查找所有已收短信' : '可以搜索长短信中的内容，不含回收站');
    aliases();
  }
  function prompt() {
    const blank = element('div','desk-blank');
    blank.append(glyph('message'), element('strong','','选择一条短信'), element('p','','查看完整内容，不改变已读状态'));
    preview.replaceChildren(blank);
  }
  function back() {
    panes.classList.remove('previewing');
    detailGeneration++;
    selected?.removeAttribute('aria-current');
    selected?.focus({preventScroll:true});
    selected = null;
    prompt();
  }
  function failure(error) {
    const denied = error?.coreCode === 'denied' || [401,403].includes(error?.httpStatus);
    if (denied) { clear('暂无短信读取权限，请检查登录状态。'); return; }
    if (error?.coreCode === 'records_changed') { clear('短信或 SIM 已变化，请重新搜索。'); return; }
    const note = error?.coreCode === 'busy' || error?.httpStatus === 429 ? '设备正忙，请稍后再试。' :
      error?.httpStatus === 400 ? '当前固件未接受搜索请求，请刷新页面或检查版本。' :
      '暂时无法确认搜索结果，请稍后再试。';
    status.textContent = note;
  }
  async function showDetail(item, button) {
    if (!active() || !state || !button.isConnected) return;
    selected?.removeAttribute('aria-current');
    selected = button;
    selected.setAttribute('aria-current','true');
    const ticket = ++detailGeneration;
    const valid = () => active() && ticket === detailGeneration && button === selected;
    const close = action('返回结果',back,'chevron','text-link desk-back');
    const message = element('p','desk-status','正在读取正文…');
    preview.replaceChildren(close,message);
    panes.classList.add('previewing');
    preview.scrollTop = 0;
    preview.focus({preventScroll:true});
    try {
      const detail = await view.api.auth({op:'sms_detail',sms_id:item.id});
      if (!valid()) return;
      if (detail?.summary?.id !== item.id || detail.summary.line !== item.line ||
          detail.summary.binary !== item.binary || typeof detail.sender !== 'string' ||
          Array.from(detail.sender).slice(0,64).join('') !== item.display.sender) throw changed();
      smsDetailText(detail);
      const sender = detail.sender.trim(), name = view.book.find(sender)?.name;
      const meta = element('div','desk-person');
      meta.append(avatar(name || sender || '信'));
      const title = element('div','');
      title.append(element('strong','',name || sender || '未知发件人'));
      if (name) title.append(element('bdi','',sender));
      title.append(element('time','',smsTime(detail.timestamp).full));
      meta.append(title);
      const body = element('div','desk-body');
      highlight(body, smsBodyText(detail), ['body','any'].includes(state.query.field)?state.query.term:'');
      const tools = element('div','desk-chips');
      view.book.shortcuts(tools,sender,'preview');
      if (detail.text) tools.prepend(action('复制正文',()=>{ if (valid()) void view.copyText(detail.text,'短信正文已复制'); },'copy'));
      const number = contactNumber(sender);
      if (number) tools.prepend(action('回复',()=>{ if (valid()) compose(number); },'message','button primary'));
      preview.replaceChildren(close,meta,body,tools);
    } catch (error) {
      if (!valid()) return;
      if (['records_changed','denied'].includes(error?.coreCode) || [401,403].includes(error?.httpStatus)) failure(error);
      else message.textContent = '正文暂不可用，请返回后重新选择。';
    }
  }
  function result(item, term, mode) {
    const data = item.display, sender = data.sender.trim() || '未知发件人';
    const button = element('button','desk-hit');
    button.type = 'button';
    const name = view.book.find(sender)?.name;
    const title = element('strong','');
    const time = smsTime(data.timestamp);
    highlight(title, name ? name+' · '+sender : sender,mode==='body'?'':term);
    const preview = element('span','');
    highlight(preview,data.preview || (item.binary?'二进制短信':'（正文为空）'),['any','body'].includes(mode)?term:'');
    button.append(title,element('time','',time.short),preview);
    button.onclick = () => showDetail(item,button);
    return button;
  }
  function publish(page) {
    const {query} = state;
    if (!selected) prompt();
    const fragment = document.createDocumentFragment();
    for (const item of page.messages) {
      fragment.append(result(item,query.term,query.field));
      state.seen.add(item.id);
    }
    const first = fragment.firstChild;
    hits.append(fragment);
    while (hits.childElementCount > MAX_DOM_RESULTS) {
      if (selected === hits.firstChild) back();
      hits.firstChild.remove();
    }
    state.last = page;
    const total = state.seen.size;
    panes.hidden = !total && !page.more;
    more.hidden = !page.more;
    more.textContent = total ? '查找更早的短信' : '继续查找';
    const range = total > MAX_DOM_RESULTS ? '，保留当前 '+MAX_DOM_RESULTS+' 条' : '';
    const count = total ? '已找到 '+total+' 条'+range : page.more ? '这批短信中暂无匹配' : '没有找到匹配的短信';
    status.textContent = (query.current_line ? '当前 SIM' : '全部历史')+' · '+count+(page.more?'，还有更早的记录':'');
    if (first && state.advance) first.focus();
    if (!total && page.more) prompt();
  }
  async function run(advance) {
    if (!active() || searching) return;
    if (!advance) {
      clear();
      if (!validTerm(input.value)) {
        status.textContent = '请输入 1–64 个字符，请勿使用换行或控制字符。';
        input.focus();
        return;
      }
      if (current.checked && !currentLine()) { invalidate('当前 SIM 不可用，请重新选择范围。'); return; }
      state = {query:{field,term:input.value.trim(),current_line:current.checked?currentLine():null},seen:new Set(),last:null};
    }
    if (!state || advance && !state.last?.more) return;
    const ticket = generation;
    const valid = () => active() && ticket === generation;
    state.advance = advance;
    busy(true);
    status.textContent = '正在搜索设备收件箱…';
    try {
      // Sparse windows can contain no hits. Yield to the user after at most
      // four RPCs and never retry a failed page or query on a timer.
      let last = state.last;
      for (let n=0; n<4; n++) {
        const query = {...state.query,before:last?.cursor??null,visibility_seq:last?.visibility??null};
        const raw = await view.api.auth({op:'sms_search',query});
        if (!valid()) return;
        if (query.current_line && currentLine()!==query.current_line) throw changed();
        last = checkedPage(raw,last,inbox(),state.seen);
        if (last.messages.length || !last.more) break;
      }
      publish(last);
    } catch (error) { if (valid()) failure(error); }
    finally { if (valid()) busy(false); }
  }
  function setExact(tel) {
    clear();
    input.value = tel;
    setField('exact_sender');
    $('archiveAliases').replaceChildren();
    void run(false);
  }
  function open(term, exact = false, submitNow = false) {
    if (!view.real) { view.openLogin(); return false; }
    if (document.hidden || active()) return false;
    session = view.viewEpoch;
    current.disabled = !currentLine();
    current.checked = false;
    input.value = term || '';
    setField('any');
    view.openModal('archiveSearch');
    if (exact) setExact(term);
    else { edit(); if (submitNow) void run(false); }
    return true;
  }
  $('archiveOpen').onclick = () => open($('messageSearch').value,false,!!$('messageSearch').value.trim());
  $('messageSearch').addEventListener('keydown',event=>{
    if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); $('archiveOpen').click(); }
  });
  $('archiveSearchForm').onsubmit = event => { event.preventDefault(); void run(false); };
  fields.forEach(button=>button.onclick=()=>{ setField(button.dataset.archiveField); edit(); input.focus(); });
  more.onclick = () => run(true);
  input.oninput = edit;
  current.onchange = () => clear('搜索范围已更改，请点搜索。');
  dialog.addEventListener('dismiss',close);
  function reset() { view.closeModal('archiveSearch'); close(); }
  window.addEventListener('pagehide',reset);
  return {open, invalidate, reset, aliases};
}
