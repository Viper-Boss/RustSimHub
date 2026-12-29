// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';

const web = new URL('../crates/edge/src/web/workspace/', import.meta.url);
const html = await readFile(new URL('index.html',web), 'utf8');
const code = await readFile(new URL('feature-finder.js',web),'utf8');
const {findFeatures, shortcuts} = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
const all = findFeatures('');
assert.ok(html.includes('id="settingsShortcuts"'));
assert.equal(new Set(shortcuts.map(({item})=>item.selector)).size,6);
for (const {item,label} of shortcuts) {
  assert.ok(all.includes(item) && item.page==='settings' && item.selector.startsWith('#'));
  assert.ok(label.length<=6);
}
assert.equal(all.length, new Set(all.map(item => item.title)).size);
for (const {page, selector, title, glyph} of all) {
  const section = html.split('id="page-' + page + '"')[1]?.split('id="page-')[0];
  assert.ok(section, page);
  assert.ok(html.includes('id="i-' + glyph + '"'), glyph);
  if (selector && selector !== '@theme') {
    if (selector.startsWith('#')) assert.ok(section.includes('id="' + selector.slice(1) + '"'), title);
    else assert.match(section, new RegExp('class="[^"]*\\b' + selector.slice(1) + '\\b'), title);
  }
}
const first = text => findFeatures(text)[0]?.selector;
assert.equal(first('Ｗｉ‑Ｆｉ'), '.wifi-card');
assert.equal(first('设置 sip'), '#sip-title');
assert.equal(first('  分机   响铃 '), '#sip-title');
assert.equal(first('外观'), '@theme');
assert.equal(first('回滚'), '#checkUpdate');
assert.equal(first('DNS USB'), '#usb-share-heading');
assert.equal(first('eMMC'), '.device-health-card');
assert.equal(first('CPU 历史'), '.health-trend-card');
for (const text of ['^.*$', '<img onerror=alert(1)>', 'fixture-owner','123456789', 'constructor', 'sip 漫游']) {
  assert.deepEqual(findFeatures(text), []);
}
assert.doesNotMatch(code, /fetch\(|\.request\(|\.click\(|sessionStorage|localStorage|document\.cookie/);
console.log('PASS local feature finder, ranked keywords and static destinations (' + all.length + ')');
