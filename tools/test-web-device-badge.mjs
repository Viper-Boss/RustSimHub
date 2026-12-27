// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
const source = await readFile(new URL('../crates/edge/src/web/workspace/device-badge.js',import.meta.url),'utf8');
const {checkedBadge,bindDeviceBadge} = await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));

const initial = {revision:'0'.repeat(32),outcome:'current',badge:{name:'',color:'auto'}};
const existing = {revision:'1'.repeat(32),outcome:'current',badge:{name:'España 2',color:'teal'}};
assert.equal(checkedBadge(initial).name,'');
assert.equal(checkedBadge(existing).name,'España 2');
for (const name of ['\nX','  ','A\u202e','<img>','a'.repeat(17), '--', null]) {
  assert.throws(()=>checkedBadge({...existing,badge:{name,color:'sky'}}));
}
assert.throws(()=>checkedBadge({...existing,badge:{name:'5',color:'auto'}}));
assert.throws(()=>checkedBadge({...existing,revision:'bad'}));
assert.throws(()=>checkedBadge(existing,true));
assert.throws(()=>checkedBadge({...existing,outcome:'stale'}));
assert.doesNotMatch(source,/localStorage|sessionStorage|\.innerHTML|document\.title/);

const fields = new Map();
const $ = id => {
  if (!fields.has(id)) fields.set(id,{dataset:{},setAttribute(){},addEventListener(name,fn){this[name]=fn;},querySelectorAll(){return [];}});
  return fields.get(id);
};
let writes = 0, calls = 0, finish, respond = async () => existing;
const view = bindDeviceBadge({$,signedIn:()=>true,auth:async c=>{
  if (c.op==='set_device_badge') writes++;
  else assert.equal(c.op,'device_badge_status');
  calls++;
  return respond(c);
}});
await view.read();
view.setModel('Model A');
assert.equal($('workspaceModel').textContent,'España 2');
$('badgeName').value='走廊'; $('badgeName').input();
respond = async () => {throw Error();};
const start = calls;
await Promise.all([$('badgeSave').click(),$('badgeSave').click()]);
assert.equal(calls,start+2);
assert.equal(writes,1);
assert.ok($('badgeSave').disabled);
assert.equal($('badgeName').value,'走廊');
assert.equal($('phoneBadge').textContent,'España 2');
respond = async()=>existing;
await view.read();
assert.equal($('badgeName').value,'走廊');
assert.equal($('badgeSave').disabled,false);
respond = async () => new Promise(r=>{finish=r;});
const save = $('badgeSave').click();
view.reset();
respond = async()=>initial;
await view.read();
finish({...existing,outcome:'saved',badge:{name:'走廊',color:'teal'}});
await save;
assert.ok($('heroBadge').hidden);
assert.equal($('badgeName').value,'');
respond = async()=>existing;
await view.read();
respond = async()=>{throw Object.assign(Error(),{coreCode:'denied'});};
await view.read();
assert.equal($('badgeName').value,'');
assert.equal($('phoneBadge').textContent,'');
assert.ok($('badgeName').disabled);
console.log('PASS owner badge validation, stale session, lost acknowledgement and denial');
