// SPDX-License-Identifier: AGPL-3.0-only
// Synthetic replies only. The browser suite covers the complete mounted panel.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
const code = await readFile(new URL('../crates/edge/src/web/workspace/wifi-profiles.js',import.meta.url));
const {WifiProfiles,checkedProfiles} = await import('data:text/javascript;base64,'+code.toString('base64'));

const row = {profile_id:'0'.repeat(64),revision:'a'.repeat(64),ssid:'实验室',priority:50,
  active:true,hidden:false,auto_connect:true,retries:2};
const report = (profiles, outcome='read') => ({schema:1,profiles,outcome});
const only = changes => report([{...row,...changes}]);
assert.deepEqual(checkedProfiles(only({})),[row]);
assert.equal(checkedProfiles(only({revision:null,auto_connect:false}))[0].revision,null);
for (const invalid of [{ssid:'\0'},{ssid:'网'.repeat(11)},{priority:1000},{priority:0.1},
  {auto_connect:false},{active:0},{hidden:null},{retries:-2},{profile_id:'r'.repeat(64)},
  {revision:undefined},{revision:'A'.repeat(64)}]) assert.throws(()=>checkedProfiles(only(invalid)));
for (const invalid of [null,{},report([row,row]),report([row,{...row,profile_id:'f'.repeat(64)}]),
  report([],'saved'), {...report([]),schema:2},report([],'foo')]) assert.throws(()=>checkedProfiles(invalid));
assert.throws(()=>checkedProfiles(only({}),true));
assert.throws(()=>checkedProfiles(report([],'lost'),true));

const dom = new Map();
const fields = () => ({dataset:{},setAttribute(){},replaceChildren(...nodes){this.nodes = nodes;},querySelectorAll(){return [];}});
const document = {getElementById(key){if (!dom.has(key)) dom.set(key,fields()); return dom.get(key);}};
const delay = () => {let finish;const promise=new Promise(r=>{finish=r;});return {finish,promise};};
let allowed = true;
const queue = [], commands = [], drawings = [];
const book = new WifiProfiles({document,request:cmd=>{commands.push(cmd);return queue.shift()();},
  current:()=>allowed,blocked:()=>false});
book.draw = entries => drawings.push(entries);
book.enter(false);
assert.equal(commands.length,0);
const late = delay();
queue.push(()=>late.promise);
book.panel.hidden=false;
const stale = book.read();
await book.read();
assert.equal(commands.length,1);
book.reset();
book.panel.hidden=false;
queue.push(()=>only({ssid:'新会话'}));
await book.read();
late.finish(only({ssid:'旧会话'}));
await stale;
assert.equal(drawings.length,1);
assert.equal(drawings[0][0].ssid,'新会话');
const denied = delay();
queue.push(()=>denied.promise);
const read = book.read();
allowed = false;
denied.finish(only({ssid:'过期'}));
await read;
assert.equal(drawings.length,1);
book.reset();
assert.equal(book.status.textContent,'');
assert.equal(book.refresh.disabled,false);
console.log('PASS saved Wi-Fi bounded schema, session replacement, coalesced reads and revoked access');
