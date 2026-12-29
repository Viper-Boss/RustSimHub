// SPDX-License-Identifier: AGPL-3.0-only
import { MAX_CARD_BYTES, MAX_CONTACTS, changeContacts, contactCards, contactNumber,
  contactRecord, filterContacts, parseCards, readContacts } from './contact-data.js';
import { byId as $, action, avatar, element } from './desk-elements.js';

export function bindContacts(view, {dial, compose, search, changed}) {
  let records = [], byNumber = new Map(), version = 0, scene = 0, busy = false;
  let scope = '', starred = false, mode = '', editing = null, batch = null;
  const available = () => {
    if (!view.real || !view.api.pin || !view.api.db) return '';
    const browser = view.browserKey();
    return browser ? 'contacts-v1:'+view.api.pin+':'+browser : '';
  };
  const current = () => !!scope && scope === available();
  const rows = () => current() ? records : [];
  const find = value => current() && byNumber.get(contactNumber(value)) || null;
  const feedback = text => { $('contactFeedback').textContent = text; };
  function hint(button, text) {
    button.title = text;
    button.setAttribute('aria-label', text);
    return button;
  }
  function favorites() {
    const container = $('favoriteContacts');
    const buttons = rows().filter(row=>row.star).map(row => {
      const button = action(row.name, () => {
        if (view.activePage === 'phone' && find(row.tel) === row) dial(row.tel);
      });
      button.prepend(avatar(row.name));
      return hint(button, '填入 '+row.name+' '+row.tel);
    });
    container.replaceChildren(...buttons);
    container.hidden = !buttons.length;
  }
  function loadRows(key, data) {
    const valid = readContacts(data);
    if (!valid) throw Error('联系人数据格式异常，原数据已保留');
    scope = key;
    records = valid;
    byNumber = new Map(records.map(row=>[row.tel, row]));
    favorites();
    changed();
  }
  async function load() {
    const key = available(), job = ++version, epoch = view.viewEpoch;
    if (!key) return false;
    try {
      const data = await view.api.stored(key);
      if (job !== version || key !== available() || !view.current(epoch)) return false;
      loadRows(key, data);
      return true;
    } catch {
      if (job === version && view.current(epoch)) view.toast('无法读取浏览器通讯录，原数据已保留','info');
      return false;
    }
  }
  function lock(value) {
    busy = value;
    for (const id of ['bookDirectory','contactEditor','bookPreview']) $(id).inert = value;
    $('contactsModal').setAttribute('aria-busy',String(value));
  }
  function clearForm() {
    $('contactName').value = $('contactTel').value = $('bookFile').value = '';
    $('contactStar').checked = false;
    $('bookPreviewList').replaceChildren();
    $('bookPreviewTitle').textContent = '';
    editing = batch = null;
  }
  function dismissed() {
    scene++;
    mode = '';
    clearForm();
    $('contactFilter').value = '';
    $('contactRows').replaceChildren();
    $('contactEditor').hidden = $('bookPreview').hidden = true;
    $('editContact').setAttribute('aria-expanded','false');
    feedback('');
  }
  function reset() {
    version++;
    scope = '';
    records = [];
    byNumber.clear();
    view.closeModal('contactsModal');
    dismissed();
    favorites();
    $('composeHints').replaceChildren();
    $('callPersonActions').replaceChildren();
    lock(false);
  }
  async function save(previous, addition, done) {
    if (busy || !current() || !mode) return;
    const key = scope, gen = scene, epoch = view.viewEpoch, job = ++version;
    const valid = () => job === version && view.current(epoch) && available() === key;
    lock(true);
    let result, problem = '';
    try {
      await view.api.atomicStored(key, data => {
        if (!valid() || scene !== gen) throw Error('编辑已取消');
        try { result = changeContacts(data,previous,addition); return result; }
        catch (error) { problem = error.message; throw error; }
      });
      if (!valid()) return;
      loadRows(key,result);
      if (scene === gen) {
        lock(false);
        done();
      }
    } catch {
      if (valid() && gen === scene) feedback(problem || '未能保存，请检查浏览器存储');
    } finally { if (valid()) lock(false); }
  }
  function edit(tel = '') {
    if (!mode || !current() || busy) return;
    clearForm();
    editing = find(tel);
    $('contactsTitle').textContent = editing ? '编辑联系人' : '新建联系人';
    $('bookDirectory').hidden = $('bookPreview').hidden = true;
    $('contactEditor').hidden = false;
    $('contactRemove').hidden = !editing;
    $('contactName').value = editing?.name || '';
    $('contactTel').value = editing?.tel || contactNumber(tel);
    $('contactStar').checked = editing?.star ?? true;
    feedback('');
    $('contactName').focus();
  }
  function choose(row, perform) {
    if (busy || !mode || find(row.tel) !== row) return;
    if (perform(row.tel) !== false) view.closeModal('contactsModal');
  }
  function showList() {
    const list = $('contactRows'), pick = mode === 'pick';
    const matches = filterContacts(rows(), $('contactFilter').value, starred);
    $('contactCount').textContent = matches.length+' / '+records.length+' 个号码';
    $('contactsAll').setAttribute('aria-pressed',String(!starred));
    $('contactsStarred').setAttribute('aria-pressed',String(starred));
    $('contactNew').hidden = pick;
    $('contactNew').disabled = records.length >= MAX_CONTACTS;
    $('bookExport').disabled = !records.length;
    $('bookImport').disabled = records.length >= MAX_CONTACTS;
    list.replaceChildren();
    if (!matches.length) {
      const empty = element('div','desk-blank');
      empty.append(element('strong','',!records.length?'通讯录还是空的':starred?'没有匹配的收藏':'没有匹配的联系人'),
        element('p','',!records.length?'可以新建联系人，或从 .vcf 名片文件导入。':'试试姓名中的一个字或号码中的几位数字。'));
      list.append(empty);
      return;
    }
    for (const row of matches) {
      const item = element('div','book-row');
      const identity = element('div','book-identity');
      identity.append(avatar(row.name));
      const label = element('div','');
      label.append(element('strong','',row.name),element('bdi','',row.tel));
      identity.append(label);
      const buttons = element('div','book-actions');
      const labelFor = text => text+' '+row.name+' '+row.tel;
      const send = hint(action(pick?'选择':'短信',()=>choose(row,compose),'message'),labelFor(pick?'选择':'写短信给'));
      if (pick) {
        buttons.append(send);
      } else {
        const star = hint(action('收藏', () => save(row, {...row,star:!row.star}, () => {
          const index = [...list.children].indexOf(item);
          showList();
          (list.children[index]?.querySelector('.book-star') || $('contactFilter')).focus();
          feedback(row.star?'已取消收藏':'已添加到拨号盘');
        }),'star','icon-button book-star'),labelFor(row.star?'取消收藏':'收藏'));
        star.setAttribute('aria-pressed', String(row.star));
        const open = hint(action('编辑',()=>edit(row.tel),'edit','icon-button book-edit'),labelFor('编辑'));
        buttons.append(star,
          hint(action('拨号',()=>choose(row,dial),'phone'),labelFor('填入拨号盘')),
          send,
          hint(action('查短信',()=>choose(row,search),'history'),labelFor('查找来自该号码的短信')),
          open);
      }
      item.append(identity,buttons);
      list.append(item);
    }
  }
  function directory(note = '') {
    clearForm();
    $('bookDirectory').hidden = false;
    $('bookPreview').hidden = $('contactEditor').hidden = true;
    $('contactsTitle').textContent = mode === 'pick'?'选择收件人':'通讯录';
    $('contactFilter').value = '';
    $('contactRows').parentElement.querySelector('.desk-transfer').hidden = mode === 'pick';
    starred = false;
    showList();
    feedback(note);
    $('contactFilter').focus();
  }
  async function open(purpose = 'book', tel = '') {
    if (!view.real) { view.openLogin(); return; }
    if (busy || mode) return;
    const gen = ++scene;
    mode = purpose;
    $('bookDirectory').hidden = $('contactEditor').hidden = $('bookPreview').hidden = true;
    $('contactsTitle').textContent = purpose==='pick'?'选择收件人':'通讯录';
    feedback('正在读取本地通讯录…');
    $('editContact').setAttribute('aria-expanded','true');
    view.openModal('contactsModal');
    const ok = await load();
    if (gen !== scene) return;
    if (!ok) { feedback('无法读取本浏览器的通讯录，请重新打开后再试。'); return; }
    if (tel) edit(tel); else directory();
  }
  $('editContact').onclick = $('smsBook').onclick = () => open();
  $('composeBook').onclick = () => open('pick');
  $('contactsModal').addEventListener('dismiss',dismissed);
  $('contactNew').onclick = () => edit();
  $('contactsAll').onclick = () => { starred = false; showList(); };
  $('contactsStarred').onclick = () => { starred = true; showList(); };
  $('contactFilter').oninput = showList;
  $('contactCancel').onclick = $('bookCancel').onclick = () => directory();
  $('contactRemove').onclick = () => {
    if (editing && confirm('从本浏览器删除联系人 '+editing.name+'（'+editing.tel+'）？')) {
      void save(editing,null,()=>directory('已删除联系人'));
    }
  };
  $('contactEditor').onsubmit = event => {
    event.preventDefault();
    const row = contactRecord($('contactName').value, $('contactTel').value, $('contactStar').checked);
    if (!row) { feedback('请填写姓名和 3–31 位号码，可保留开头的 + 号'); return; }
    void save(editing, row, () => directory('联系人已保存'));
  };
  $('bookImport').onclick = () => $('bookFile').click();
  $('bookFile').onchange = async () => {
    const file = $('bookFile').files[0], gen = scene;
    $('bookFile').value = '';
    if (!file || busy || !current()) return;
    if (file.size > MAX_CARD_BYTES) { feedback('请选择不超过 256 KB 的 .vcf 文件'); return; }
    lock(true);
    try {
      const data = await file.arrayBuffer();
      if (gen !== scene || !current()) return;
      const {additions, skipped} = parseCards(data,records);
      if (!additions.length) { feedback('文件中没有可新增的联系人，已跳过重复或格式不符的名片。'); return; }
      batch = additions;
      $('bookDirectory').hidden = true;
      $('bookPreviewTitle').textContent = '将新增 '+batch.length+' 个号码';
      $('bookPreviewList').replaceChildren(...batch.map(row=>element('p','',row.name+' · '+row.tel)));
      $('bookPreview').hidden = false;
      feedback(skipped?'已跳过重复或格式不符的记录 '+skipped+' 条':'仅导入姓名和号码，保留已有联系人。');
      lock(false);
      $('bookCancel').focus();
    } catch (error) { if (gen === scene) feedback(error.message || '无法读取文件'); }
    finally { if (gen === scene || !mode) lock(false); }
  };
  $('bookConfirm').onclick = () => {
    if (!batch) return;
    const count = batch.length;
    void save(null, batch, () => directory('已导入 '+count+' 个号码'));
  };
  $('bookExport').onclick = () => {
    if (!rows().length || !confirm('导出本浏览器的 '+records.length+' 个联系人？名片文件含姓名和完整号码，请妥善保管。')) return;
    const link = element('a','');
    link.href = URL.createObjectURL(new Blob([contactCards(records)], {type:'text/vcard;charset=utf-8'}));
    link.download = 'RustSimHub-contacts.vcf';
    link.click();
    setTimeout(()=>URL.revokeObjectURL(link.href), 1000);
  };
  function composeHints(enabled) {
    const input = $('smsRecipient'), hints = $('composeHints');
    const query = input.value.trim();
    $('composeBook').disabled = !enabled;
    hints.replaceChildren();
    if (!enabled || !query) return;
    const hit = find(query);
    if (hit) {
      hints.append(element('strong','',hit.name+' · '+hit.tel));
      return;
    }
    if (document.activeElement !== input) return;
    for (const row of filterContacts(rows(),query).slice(0,3)) {
      hints.append(action(row.name+' · '+row.tel,()=>{ if (find(row.tel)===row) compose(row.tel); }));
    }
  }
  function shortcuts(container, source, kind) {
    if (!container) return;
    container.replaceChildren();
    const number = contactNumber(source);
    if (!number) return;
    const entry = find(number);
    if (kind !== 'preview') container.append(action('同号短信',()=>search(source),'history'));
    if (kind === 'call') container.append(action('写短信',()=>compose(number),'message'));
    else container.append(action('填入拨号盘',()=>dial(number),'phone'));
    container.append(action(entry?'编辑联系人':'存入通讯录',()=>open('book',number),'book'));
  }
  return {load, reset, open, find, rows, composeHints, shortcuts};
}
