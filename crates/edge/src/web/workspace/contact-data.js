// SPDX-License-Identifier: AGPL-3.0-only
// Contacts belong to a (device, browser key) pair. Never infer a country
// prefix, compare just a suffix, or turn a service code into a dial action.
export const MAX_CONTACTS = 100;
export const MAX_CARD_BYTES = 256 * 1024;
const badText = /[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u;

export function contactNumber(raw) {
  if (typeof raw !== 'string' || badText.test(raw) || raw.length > 64) return '';
  const tel = raw.replace(/[\s()-]/g, '');
  return /^\+?[0-9]{3,31}$/.test(tel) ? tel : '';
}

export function contactRecord(name, number, star = false) {
  name = typeof name === 'string' ? name.trim() : '';
  const tel = contactNumber(number);
  if (!name || name.length > 24 || badText.test(name) || !tel) return null;
  return {name, tel, star:star === true};
}

function same(a, b) {
  return a.tel === b.tel && a.name === b.name && a.star === b.star;
}

export function readContacts(stored) {
  if (stored === undefined) return [];
  if (!Array.isArray(stored) || stored.length > MAX_CONTACTS) return null;
  const rows = [], seen = new Set();
  for (const row of stored) {
    const checked = contactRecord(row?.name, row?.tel, row?.star);
    if (!checked || !same(checked, row) || seen.has(checked.tel)) return null;
    rows.push(checked);
    seen.add(checked.tel);
  }
  return rows;
}

// Apply inside one IndexedDB read-write transaction. Do not silently erase
// a record changed in another tab, or truncate an incompatible address book.
export function changeContacts(stored, previous, next) {
  const rows = readContacts(stored);
  if (!rows) throw Error('联系人数据格式异常，原数据已保留');
  if (previous) {
    const index = rows.findIndex(row => same(row, previous));
    if (index < 0) throw Error('联系人已在其他页面更改，请重新打开通讯录');
    rows.splice(index, 1);
  }
  const additions = Array.isArray(next) ? next : next ? [next] : [];
  if (rows.length + additions.length > MAX_CONTACTS) throw Error('通讯录最多可保存 100 个号码');
  const result = readContacts([...additions, ...rows]);
  if (!result) throw Error('号码已存在或格式有误，请核对后再保存');
  return result;
}

export function filterContacts(rows, term, starred = false) {
  const query = term.trim().toLowerCase();
  const number = query.replace(/[\s()-]/g,'');
  return rows.filter(row => (!starred || row.star) &&
    (row.name.toLowerCase().includes(query) || (number && row.tel.includes(number))));
}

function cardLines(line) {
  // Fold on complete code points so a long UTF-8 name survives a round trip.
  const encode = new TextEncoder();
  let result = '', bytes = 0;
  for (const c of line) {
    const size = encode.encode(c).length;
    if (bytes + size > 75) { result += '\r\n '; bytes = 1; }
    result += c;
    bytes += size;
  }
  return result;
}

export function contactCards(rows) {
  return rows.map(row => {
    const name = row.name.replace(/[\\;,]/g,'\\$&');
    return ['BEGIN:VCARD','VERSION:3.0','FN:'+name,'N:'+name+';;;;','TEL;TYPE=VOICE:'+row.tel,
      'X-RUSTSIMHUB-STAR:'+(row.star?'1':'0'),'END:VCARD',''].map(cardLines).join('\r\n');
  }).join('');
}

// A deliberately small local import surface. Read only UTF-8 display names
// and literal phone numbers. Never fetch embedded media, URLs or other fields.
export function parseCards(bytes, existing) {
  if (!bytes?.byteLength || bytes.byteLength > MAX_CARD_BYTES) throw Error('请选择 256 KB 以内的 UTF-8 名片文件');
  let text;
  try { text = new TextDecoder('utf-8',{fatal:true}).decode(bytes); }
  catch { throw Error('无法读取名片，请选择 UTF-8 编码的 .vcf 文件'); }
  const seen = new Set(existing.map(row=>row.tel)), additions = [];
  let card = null, skipped = 0, count = 0;
  for (const line of text.replace(/\r\n?/g,'\n').replace(/\n[ \t]/g,'').split('\n')) {
    if (!line.trim()) continue;
    if (/^BEGIN:VCARD$/i.test(line)) {
      if (card) throw Error('名片格式不完整');
      card = {numbers:[], name:'', star:false};
    } else if (/^END:VCARD$/i.test(line)) {
      if (!card) throw Error('名片格式不完整');
      count++;
      if (!card.numbers.length) skipped++;
      for (const raw of card.numbers) {
        const row = contactRecord(card.name, raw, card.star);
        if (!row || seen.has(row.tel)) { skipped++; continue; }
        if (additions.length + existing.length >= MAX_CONTACTS) throw Error('导入后将超过 100 个号码，请分批整理');
        additions.push(row);
        seen.add(row.tel);
      }
      card = null;
    } else if (card) {
      const colon = line.indexOf(':');
      if (colon < 0) continue;
      const meta = line.slice(0,colon);
      if (/;ENCODING=/i.test(meta)) continue;
      const key = meta.split(';',1)[0].replace(/^[a-z0-9_-]+\./i,'').toUpperCase();
      const value = line.slice(colon+1);
      if (key === 'FN') card.name = value.replace(/\\([,;\\])/g,'$1');
      if (key === 'TEL') card.numbers.push(value.replace(/^tel:/i,''));
      if (key === 'X-RUSTSIMHUB-STAR') card.star = value === '1';
    }
  }
  if (card || !count) throw Error('未找到完整的名片，请检查文件');
  return {additions, skipped};
}
