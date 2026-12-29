// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {AutoUpdate} from '../crates/edge/src/web/auto-update.js';

const web = new URL('../crates/edge/src/web/', import.meta.url);
const pages = await Promise.all(['index.html','workspace/index.html'].map(name => readFile(new URL(name, web), 'utf8')));
const idsOf = html => Array.from(html.matchAll(/id="(auto-update[^"]*)"/g), ([, id]) => id).sort();
const ids = idsOf(pages[0]);
const phone = ids.filter(id => id.includes('-phone-'));
assert.equal(phone.length, 4);
assert.deepEqual(idsOf(pages[1]), ids.filter(id => !phone.includes(id)), 'both consoles carry the same controls');
assert.equal(new Set(ids).size, ids.length);

const manifest = 'b'.repeat(64);
const wait = () => new Promise(setImmediate);
const base = {phase:'idle',settings:{auto:true,beta:false,p2p:true},current:208,epoch:null,tag:'',done:0,total:0,via:'',error:'',
  checked:1,failed:false,wifi:true,preview_only:null,manifest_sha256:'',schema_min:0,schema_max:0,peers:2,uploaded:1048576};
const downloading = {...base,phase:'downloading',epoch:210,done:5242880,total:20971520,via:'github'};
const ready = {...downloading,phase:'ready',done:20971520,manifest_sha256:manifest,schema_min:6,schema_max:6};

function element() {
  const classes = new Set(), attributes = {};
  return {attributes, classList:{toggle:(name,on)=>on?classes.add(name):classes.delete(name),has:name=>classes.has(name)},
    setAttribute:(name,value)=>{attributes[name]=value;}};
}

function fixture(status = base) {
  const elements = new Map(ids.map(id => [id, element()]));
  const get = suffix => { const found = elements.get('auto-update' + suffix); assert.ok(found, suffix); return found; };
  const state = {token:'a'.repeat(64), status, requests:[], installs:[], opened:0, waiting:false, timer:null};
  const document = {hidden:false, getElementById:id=>elements.get(id)};
  const panel = new AutoUpdate({
    document, getToken:()=>state.token,
    installer:{waiting:()=>state.waiting, installDownloaded:async candidate=>{state.installs.push(candidate);state.waiting=!state.refused;}},
    open:()=>{state.opened++;},
    fetch:async(url,options)=>{
      const body = JSON.parse(options.body);
      state.requests.push({url,options,body});
      if (state.code) return {ok:false,status:state.code};
      if (state.offline) throw Error('offline');
      if (body.action === 'settings') state.status = {...state.status,settings:body.settings};
      return {ok:true,json:async()=>state.status};
    },
    schedule:(callback,delay)=>(state.timer={callback,delay}), cancel:()=>{state.timer=null;}
  });
  return {panel,state,get,document,tick:async()=>{const {callback}=state.timer;state.timer=null;callback();await wait();}};
}

{
  const {panel,state,get,tick} = fixture(downloading);
  await wait();
  assert.equal(state.requests[0].url,'/api/update/v1/auto');
  assert.equal(state.requests[0].options.headers.Authorization,'Bearer ' + state.token);
  assert.equal(get('-badge').hidden,false);
  assert.ok(get('-badge-ring').classList.has('active'));
  assert.match(get('-state').textContent,/5\.0 MB \/ 20\.0 MB.*GitHub/);
  const quarter = parseFloat(get('-arc').attributes['stroke-dasharray']);
  assert.ok(Math.abs(quarter - Math.PI * 4.5) < 0.1);
  assert.equal(get('-install').hidden,true);
  assert.equal(state.timer.delay,4000);
  await get('-badge').onclick();
  assert.equal(state.installs.length,0,'an unfinished download cannot be installed');

  state.status = ready;
  await tick();
  assert.equal(get('-badge-label').textContent,'更新');
  assert.equal(get('-title').textContent,'固件 1.210');
  assert.equal(get('-phone-badge').attributes.title,'更新到固件 1.210');
  assert.equal(get('-phone-badge-label').textContent,'更新');
  assert.ok(!get('-badge-ring').classList.has('active'));
  assert.equal(get('-install').hidden,false);
  assert.equal(state.installs.length,0,'nothing is installed without a click');
  await get('-badge').onclick();
  assert.deepEqual(state.installs,[{epoch:210,manifest_sha256:manifest,schema_min:6,schema_max:6,size:ready.total}]);
  assert.equal(state.opened,2,'the click also shows the progress');
  assert.match(get('-state').textContent,/正在安装/);
  assert.equal(get('-install').hidden,true);

  state.token = null;
  panel.reset();
  assert.equal(get('').hidden,true);
  assert.equal(get('-badge').hidden,true);
  assert.equal(state.timer,null);
}
console.log('PASS: the ring follows the download and one click installs the verified package.');

{
  const {state,get,tick} = fixture();
  await wait();
  assert.equal(get('-badge').hidden,true);
  assert.match(get('-state').textContent,/已是最新/);
  assert.equal(state.timer.delay,60000);
  get('-p2p').checked = false;
  await get('-p2p').onchange();
  assert.deepEqual(state.requests.at(-1).body,{action:'settings',settings:{auto:true,beta:false,p2p:false}});
  assert.equal(get('-share').textContent,'');
  state.offline = true;
  get('-auto').checked = false;
  await get('-auto').onchange();
  assert.equal(get('-auto').checked,true,'a failed save shows the setting that is really in force');
  assert.match(get('-state').textContent,/未保存/);
  await tick();
  assert.ok(state.timer,'a restart does not stop polling');
  state.offline = false;
  state.status = {...base,phase:'available',epoch:210,settings:{auto:false,beta:false,p2p:true}};
  await tick();
  assert.equal(get('-check').textContent,'下载');
  await get('-check').onclick();
  assert.deepEqual(state.requests.at(-1).body,{action:'check',download:true});
}
console.log('PASS: settings show only confirmed values and a manual download needs a click.');

for (const [status,text] of [[{...base,wifi:false},/不会使用蜂窝/],[{...base,failed:true},/连不上/],
  [{...base,preview_only:211},/测试版 1.211/],[{...downloading,phase:'error',error:'signature'},/签名验证未通过/],
  [{...downloading,phase:'error',error:'space'},/空间不足/],[{...downloading,via:'bt'},/BT 网络/]]) {
  const {get} = fixture(status);
  await wait();
  assert.match(get('-state').textContent,text);
}
for (const status of [{},{...ready,manifest_sha256:'x'},{...base,phase:'other'},{...base,settings:{auto:'yes'}}]) {
  const {get} = fixture(status);
  await wait();
  assert.equal(get('').hidden,true,'a malformed answer is not shown');
}
for (const code of [401,403,404]) {
  const {state,get} = fixture();
  state.code = code;
  await wait();
  const other = fixture();
  other.state.code = code;
  other.panel.reset();
  await wait();
  assert.equal(other.get('').hidden,true);
  assert.equal(other.state.timer,null,'no polling without permission');
  assert.ok(get(''));
}
console.log('PASS: failures are named, malformed or refused answers stay hidden.');

{
  const {panel,state,get} = fixture(ready);
  await wait();
  await Promise.all([get('-install').onclick(), get('-phone-badge').onclick()]);
  await get('-badge').onclick();
  assert.equal(state.installs.length,1);
  state.waiting = false;
  panel.installer.receipt = {epoch:210,phase:'restored'};
  panel.render();
  assert.equal(get('-install').hidden,true);
  assert.equal(get('-badge').hidden,true);
  assert.match(get('-state').textContent,/回退/);
  await panel.install();
  assert.equal(state.installs.length,1);
  state.status = {...ready,epoch:211};
  await panel.poll();
  assert.equal(get('-install').hidden,false);
}
console.log('PASS: concurrent clicks, pending receipts and restored versions cannot submit twice.');

{
  const {panel,state,get,document} = fixture(downloading);
  await wait();
  assert.equal(get('-once').checked,false);
  get('-once').checked = true;
  get('-once').onchange();
  await wait();
  document.hidden = true;
  state.status = ready;
  await panel.poll();
  document.hidden = false;
  state.offline = true;
  await panel.poll();
  assert.equal(state.installs.length,0);
  state.offline = false;
  await Promise.all([panel.poll(),panel.poll()]);
  assert.equal(state.installs.length,1);
  assert.equal(get('-once').checked,false);
  state.waiting = false;
  state.status = {...ready,epoch:211};
  await panel.poll();
  assert.equal(state.installs.length,1);
}
console.log('PASS: only a fresh verified response in the visible owner session can consume a single install request.');

for (const reason of ['owner','reset','cancel','version','beta','wifi','error']) {
  const {panel,state,get} = fixture(downloading);
  await wait();
  get('-once').checked = true;
  get('-once').onchange();
  await wait();
  state.status = {...ready};
  if (reason === 'owner') state.token='c'.repeat(64);
  if (reason === 'reset') panel.reset();
  if (reason === 'cancel') { get('-once').checked=false; get('-once').onchange(); }
  if (reason === 'version') state.status.epoch++;
  if (reason === 'beta') state.status.settings={...ready.settings,beta:true};
  if (reason === 'wifi') state.status.wifi=false;
  if (reason === 'error') state.status.phase='error';
  await panel.poll();
  assert.equal(state.installs.length,0,reason);
}
console.log('PASS: changed session, release, settings, cancellation, errors and non-Wi-Fi cannot trigger an armed install.');

{
  const {panel,state,document,get} = fixture(downloading);
  await wait();
  get('-once').checked=true;
  get('-once').onchange();
  await wait();
  let permitted;
  panel.installer.installDownloaded = async (file,check) => {
    assert.equal(check(),true);
    document.hidden=true;
    permitted=check();
  };
  state.status = {...ready,done:0}; // older firmware reports progress only while transferring
  await panel.poll();
  assert.equal(permitted,false);
  assert.equal(get('-once').checked,false);
}
{
  const {panel,get} = fixture(downloading);
  await wait();
  let next;
  panel.fetch = () => new Promise(resolve => {next=resolve;});
  const stale = panel.poll();
  const old = next;
  const fresh = panel.poll();
  next({ok:true,json:async()=>ready});
  await fresh;
  old({ok:false,status:403});
  await stale;
  assert.equal(get('-install').hidden,false,'late error cannot overwrite a newer status');
}
for(const invalid of [{done:ready.total+1},{total:0},{schema_min:8},{schema_max:null},{manifest_sha256:[manifest]}]){
  const {panel,get,state}=fixture({...ready,...invalid});
  await wait();
  assert.equal(get('').hidden,true);
  await panel.install();
  assert.equal(state.installs.length,0);
}
console.log('PASS: foreground is checked again after preflight, late errors and malformed ready reports cannot control installation.');
