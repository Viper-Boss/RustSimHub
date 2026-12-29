// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
const source=await readFile(new URL('../crates/edge/src/web/workspace/contact-data.js',import.meta.url));
const {contactRecord, contactCards, parseCards, changeContacts, readContacts, MAX_CARD_BYTES} =
  await import('data:text/javascript;base64,'+source.toString('base64'));
const encode=s=>new TextEncoder().encode(s);
const a=contactRecord('实验,室;\\分机', '+1 (555) 0101',true);
const b=contactRecord('研'.repeat(24),'5550101');
assert.equal(a.tel,'+15550101');
const rows=changeContacts(undefined,null,[a,b]);
const card=contactCards(rows);
assert.ok(card.split('\r\n').every(line=>encode(line).length<=75));
assert.deepEqual(parseCards(encode(card),[]),{additions:rows,skipped:0});
assert.deepEqual(parseCards(encode(card),[a]),{additions:[b],skipped:1});
assert.equal(readContacts([a,a]),null);
assert.throws(()=>changeContacts(rows,{...a,star:false},null));
assert.deepEqual(readContacts(rows),[a,b]);
for(const invalid of ['*123#','tel:5550102','555\n0102','5550102;123']) assert.equal(contactRecord('分机',invalid),null);
for(const invalid of [encode('BEGIN:VCARD'),Uint8Array.of(0xff),new Uint8Array(MAX_CARD_BYTES+1)])
  assert.throws(()=>parseCards(invalid,[]));
const full=Array.from({length:100},(_,i)=>contactRecord('分机',String(100+i)));
assert.throws(()=>parseCards(encode(card),full));
assert.equal(full.length,100);
console.log('PASS local address book round-trip, UTF-8 folding, limits, exact numbers and concurrent edits');
