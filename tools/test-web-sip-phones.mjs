// SPDX-License-Identifier: AGPL-3.0-only
// Private management data must not cross a view/session boundary.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
const src = await readFile(new URL('../crates/edge/src/web/workspace/sip-phones.js',import.meta.url));
const {bindSipPhones,checkedSipStatus,issuedText} = await import('data:text/javascript;base64,'+src.toString('base64'));
const revision = 'a'.repeat(32);
const line = {extension:201,label:'书房',ring:false,outbound:true};
const status = {count:1,address:'192.0.2.1',registered:1,policy:{revision,lines:[line]}};
const clean = checkedSipStatus({...status,passwords:['do-not-save'],policy:{revision,lines:[{...line,secret:true}]}});
assert.deepEqual(clean,status);
for (const bad of [{count:0},{count:4},{address:null},{address:'192.0.2.256'},{registered:2},{registered:-1},
  {policy:{revision:'0',lines:[line]}},{policy:{revision,lines:[]}}]) assert.throws(()=>checkedSipStatus({...status,...bad}));
for (const bad of [{ring:1},{outbound:null},{label:' 书房'},{label:'a'.repeat(13)},
  {extension:202},{label:'<script>'},{label:'\u202e'}]) {
  assert.throws(()=>checkedSipStatus({...status,policy:{revision,lines:[{...line,...bad}]}}));
}
assert.equal(checkedSipStatus({...status,policy:undefined}).policy,null);
assert.throws(()=>checkedSipStatus({...status,account_edits:true,policy:null}));
assert.throws(()=>checkedSipStatus({...status,account_edits:'true'}));
const issued={outcome:'saved',revision,count:3,issued:[{extension:202,password:'d'.repeat(24)}]};
assert.equal(issuedText(issued,3,[202]),'202  '+'d'.repeat(24));
assert.throws(()=>issuedText(issued,3,[201]));
assert.throws(()=>issuedText(issued,2,[202]));
for(const invalid of [{revision:''},{outcome:'stale'},{issued:[]},{issued:[...issued.issued,...issued.issued]},
   {issued:[{extension:202,password:'123'}]}]) {
  assert.throws(()=>issuedText({...issued,...invalid},3,[202]));
}
assert.equal(issuedText({outcome:'saved',count:0,revision:null,issued:[]},0,[]),'');

const fields = new Map();
const $ = id => {
  if (!fields.has(id)) fields.set(id,{dataset:{},replaceChildren(){},querySelectorAll(){return [];},querySelector(){return {};}});
  return fields.get(id);
};
const empty = {count:0,registered:0,address:null};
const delay = () => {let finish;const promise=new Promise(r=>{finish=r;});return {finish,promise};};
let pending = delay(), writes = 0, next = async()=>empty;
const view = bindSipPhones({$,signedIn:()=>true,busy:()=>false,auth:async command=>{
  if (command.op==='sip_status') return next();
  assert.equal(command.op,'sip_configure');
  writes++;
  return pending.promise;
}});
await view.read();
const submitted = $('sip-create').onclick();
await $('sip-create').onclick();
view.reset();
await view.read();
const secrets = {count:3,revision,passwords:['a','b','c'].map(c=>c.repeat(24))};
pending.finish(secrets);
await submitted;
assert.equal(writes,1);
assert.equal($('sip-secrets').textContent,'');
assert.equal($('sip-keys').hidden,true);

next = async()=>{throw Error('failed to read account state');};
await $('sip-create').onclick();
assert.equal(writes,2);
assert.match($('sip-state').textContent,/先保存密码/);
assert.ok($('sip-secrets').textContent.includes('b'.repeat(24)));
next = async()=>{throw {coreCode:'denied'};};
await view.read();
assert.equal(writes,2);
assert.equal($('sip-keys').hidden,true);
assert.equal($('sip-secrets').textContent,'');
assert.equal($('sip-create').disabled,true);
assert.equal($('sip-save').disabled,true);
console.log('PASS strict SIP view, removed secrets, late creation, failed read, no repeated reset and permission loss');
