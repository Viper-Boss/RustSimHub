// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {UpdatePackage} from '../crates/edge/src/web/update-package.js';

const html = await readFile(new URL('../crates/edge/src/web/index.html', import.meta.url), 'utf8');
const ids = Array.from(html.matchAll(/id="(update-package[^"]*)"/g), ([, id]) => id);
const initialFile = {name:'release.rshapp',size:512};
const manifest = 'b'.repeat(64);
const wait = () => new Promise(setImmediate);
const makeElement = () => ({append(child) { this.button = child; }, replaceChildren(...children) { this.children = children; }});
const version = (epoch, char) => ({epoch, manifest_sha256:char.repeat(64)});
const oldReceipt = {state:'received',request_id:'12345678-1234-4234-8234-123456789abc',phase:'restored',...version(122,'a')};
const preview = {ok:true,json:async()=>({verified:true,epoch:123,schema_min:6,schema_max:6,manifest_sha256:manifest})};

function tabStorage() {
  const records = new Map();
  return {records, getItem:key=>records.get(key)??null, setItem:(key,value)=>records.set(key,value),
    removeItem:key=>records.delete(key)};
}

function fixture({native = false, storage = tabStorage(), pin = 'c'.repeat(64)} = {}) {
  const elements = new Map(ids.map(id => [id, makeElement()]));
  const element = suffix => elements.get('update-package' + suffix);
  let time = 0;
  let timer;
  const state = {token:'a'.repeat(64), consent:true, receipt:{...oldReceipt}, requests:[], calls:[],
    preview, canSubmit:true, canDelete:false, reconnects:0};
  const panel = new UpdatePackage({
    document:{getElementById:id=>elements.get(id),createElement:makeElement},
    getToken:()=>state.token,
    getDevicePin:()=>pin, storage:()=>storage,
    request:async command=>{
      state.requests.push(command);
      if (state.denied) { state.denied = false; throw Object.assign(Error(),{coreCode:'denied'}); }
      if (command.op === 'delete_update_backup') return {deletion_queued:true,epoch:command.backup.epoch};
      if (state.statusError) throw state.statusError;
      return {available:true,can_submit:state.canSubmit,can_delete_backup:state.canDelete,
        receipt:state.receipt,retention:state.retention,cleanup:state.cleanup,upload_space:state.uploadSpace,trial_space:state.trialSpace};
    },
    reconnect:async()=>{state.reconnects++;},
    confirm:native ? undefined : message=>{state.asked=message;return state.consent;},
    fetch:native ? undefined : async (url, options)=>{
      state.calls.push({url,options});
      if (url.endsWith('/preview')) return state.preview;
      if (state.submitStatus) return {status:state.submitStatus};
      state.receipt = {state:'received',epoch:123,manifest_sha256:manifest,
        request_id:options.headers['X-RustSimHub-Update-Request'] ?? JSON.parse(options.body).request_id};
      if (state.lost) throw Error('lost response');
      return {status:202,json:async()=>({...state.receipt})};
    },
    now:()=>time,schedule:(fn,delay)=>{timer={fn,delay};return timer;},cancel:()=>{timer=null;}
  });
  return {panel,element,state,storage, advance:ms=>{time+=ms;}, select:async file=>{element('').files=[file];await element('').onchange();},
    async tick(){assert.ok(timer,'status polling scheduled');const next=timer;time+=next.delay;next.fn();await wait();}};
}

{
  const {panel,element,state,select} = fixture();
  state.token = null;
  panel.reset();
  assert.equal(element('').disabled,true);
  assert.equal(element('-submit').disabled,true);
  state.token = 'a'.repeat(64);
  for (const file of [{name:'bad.zip',size:512},{name:'empty.rshapp',size:0},{name:'big.rshapp',size:26*1024*1024}]) {
    await select(file);
    assert.equal(element('-submit').disabled,true);
  }
  assert.equal(state.calls.length,0);
  state.preview={ok:false,status:422};
  await select(initialFile);
  assert.equal(element('-preview').hidden,false);
  assert.match(element('-state').textContent,/验证失败/);
  state.preview=preview;
  await element('-preview').onclick();
  assert.equal(element('-submit').textContent,'安装固件 1.123');
  assert.equal(element('-submit').disabled,true,'a verified preview alone is not install authorization');
  await panel.query();
  assert.equal(element('-submit').disabled,false);
  assert.equal(element('-epoch').textContent,'固件 1.123');
  assert.equal(element('-schema').textContent,'6–6');
  assert.equal(state.calls.at(-1).options.body,initialFile);
  assert.equal(state.calls.at(-1).options.headers.Authorization,'Bearer ' + state.token);
  let finish;
  state.preview=new Promise(resolve=>{finish=resolve;});
  const action=select(initialFile);
  const signal=state.calls.at(-1).options.signal;
  state.token=null;
  panel.reset();
  assert.equal(signal.aborted,true);
  finish(preview);
  await action;
  assert.equal(element('-submit').disabled,true);
}
console.log('PASS: file selection verifies automatically, invalid packages never enable installation, reset fences stale requests.');

{
  const {panel,element,state,storage,select} = fixture();
  const reserve = 16 * 1024 * 1024;
  state.uploadSpace = {available_bytes:reserve-1024, reserve_bytes:reserve};
  await panel.query();
  await select(initialFile);
  assert.match(element('-state').textContent,/上传暂存空间还差 2 KiB/);
  assert.match(element('-space').textContent,/可用 .*需要/);
  assert.equal(element('-submit').disabled,true);
  await panel.submit();
  assert.equal(state.calls.length,1);
  assert.equal(storage.records.size,0);

  state.uploadSpace.available_bytes = reserve + initialFile.size;
  await panel.query();
  assert.equal(element('-submit').disabled,false,'exact space should allow submit');
  state.submitStatus = 507;
  await panel.submit();
  assert.equal(state.calls.length,2);
  assert.equal(storage.records.size,0,'507 did not publish an update');
  assert.match(element('-state').textContent,/空间不足.*刷新状态/);
  assert.equal(element('-submit').disabled,true);
  await panel.submit();
  assert.equal(state.calls.length,2);

  state.uploadSpace = {available_bytes:-1,reserve_bytes:reserve};
  await panel.query();
  assert.equal(element('-submit').disabled,true,'invalid telemetry cannot clear the 507 guard');
  state.uploadSpace = {available_bytes:reserve+initialFile.size,reserve_bytes:reserve};
  await panel.query();
  assert.equal(element('-submit').disabled,false);
  state.statusError = {coreCode:'denied'};
  await panel.query();
  assert.equal(element('-space').textContent,'设备尚未报告');
  assert.equal(element('-submit').disabled,true);
}
console.log('PASS: upload space forecast, authoritative 507 rejection and fresh owner recheck.');

{
  const {panel,element,state,storage,select} = fixture();
  const MiB = 1024 * 1024, file = {...initialFile, size:22*MiB};
  const report = async available => {
    state.uploadSpace = {available_bytes:available, reserve_bytes:16*MiB};
    state.trialSpace = {...state.uploadSpace, format:1, same_volume:true, database_bytes:4*MiB};
    await panel.query();
  };
  await report(58*MiB);
  await select(file);
  assert.match(element('-space').textContent,/可用 58.00 MiB .*上传需要 38.00 MiB .*试用合计需要 64.00 MiB/);
  assert.match(element('-state').textContent,/试用空间还差 6.00 MiB/);
  assert.equal(element('-submit').disabled,true);
  await panel.submit();
  await panel.installDownloaded({...version(123,'b'),size:file.size});
  assert.match(panel.message,/试用空间还差 6.00 MiB/);
  assert.equal(state.calls.length,1,'only preview ran, neither installation was submitted');
  assert.equal(storage.records.size,0);

  await report(64*MiB);
  assert.equal(element('-submit').disabled,false);
  state.trialSpace.database_bytes++;
  await panel.submit();
  assert.equal(state.calls.length,1,'WAL growth after preview prevents publishing an upload');
  assert.equal(storage.records.size,0);
  assert.match(element('-state').textContent,/还差 1 B/);
  await report(64*MiB-1);
  assert.equal(element('-submit').disabled,true);
  assert.match(element('-state').textContent,/还差 1 B/);
  await report(64*MiB);
  const sample = state.trialSpace;
  state.trialSpace = null;
  await panel.submit();
  assert.equal(state.calls.length,1,'losing a known trial measurement cannot bypass the recheck');
  assert.match(element('-state').textContent,/无法复核试用空间/);
  await panel.installDownloaded({...version(123,'b'),size:file.size});
  assert.equal(state.calls.length,1);
  for (const bad of [undefined, null, {...sample,format:2}, {...sample,same_volume:false},
    {...sample,available_bytes:0}, {...sample,reserve_bytes:0}, {...sample,database_bytes:-1},
    {...sample,database_bytes:1.1}, {...sample,database_bytes:Number.MAX_SAFE_INTEGER}]) {
    state.trialSpace = bad;
    await panel.query();
    assert.equal(element('-submit').disabled,true,'do not downgrade an existing trial check');
    assert.match(element('-state').textContent,/无法复核试用空间/);
  }

  const current=version(122,'1'), newer=version(121,'2'), older=version(120,'3');
  state.retention={format:1,current,backups:[newer,older]};
  state.cleanup={format:1,current,rotates_out:{version:older,bytes:10*MiB},reclaimable:[],
    unlisted:[{version:version(118,'4'),bytes:10*MiB}],omitted:3};
  await report(58*MiB);
  assert.equal(element('-submit').disabled,true,'protected, unlisted or omitted slots cannot cover a gap');
  state.cleanup.reclaimable=[{version:version(117,'5'),bytes:6*MiB}];
  await report(58*MiB-1);
  assert.equal(element('-submit').disabled,true,'the listed slots must cover the entire gap');
  await report(58*MiB);
  assert.equal(element('-submit').disabled,false);
  assert.match(element('-state').textContent,/还差 6.00 MiB.*自动回收并复检/);
  state.consent=false;
  await panel.submit();
  assert.match(state.asked,/安装固件 1.123/);
  assert.equal(state.calls.length,1,'reclaim preview still needs normal confirmation');
  await report(38*MiB-1);
  assert.match(element('-state').textContent,/上传暂存空间还差 1 B/);
  assert.equal(element('-submit').disabled,true,'reclamation only runs after upload');
  state.cleanup.reclaimable=[{version:newer,bytes:12*MiB}];
  await report(58*MiB);
  assert.equal(element('-submit').disabled,true,'a protected backup cannot be counted twice');
  state.statusError = {coreCode:'denied'};
  await panel.query();
  assert.equal(panel.trialSpace,null);
  assert.equal(element('-space').textContent,'设备尚未报告');
}
console.log('PASS: two-stage estimates isolate old devices, test the exact byte boundary and allow only scoped pre-trial reclamation.');

{
  const {panel,element,state,select,tick} = fixture();
  await panel.query();
  assert.match(element('-receipt').textContent,/恢复原版本/);
  assert.equal(element('-submit').hidden,undefined);
  await select(initialFile);
  assert.equal(element('-submit').disabled,false);
  state.consent=false;
  await panel.submit();
  assert.equal(state.calls.length,1);
  state.consent=true;
  state.lost=true;
  await panel.submit();
  await wait();
  assert.equal(state.calls.length,2);
  assert.match(element('-receipt').textContent,/已受理固件 1.123/);
  assert.equal(state.calls[1].options.headers['X-RustSimHub-Update-Manifest'],manifest);
  assert.equal(element('-submit').disabled,true);
  await panel.submit();
  assert.equal(state.calls.length,2);
  state.receipt={...state.receipt,phase:'running'};
  state.denied=true;
  await tick();
  assert.equal(state.reconnects,1);
  assert.match(element('-receipt').textContent,/正在安装/);
  state.receipt={...state.receipt,phase:'confirmed'};
  await tick();
  assert.match(element('-receipt').textContent,/固件 1.123 已安装并通过健康检查/);
  assert.equal(element('-progress').hidden,true);
  assert.equal(element('-current').textContent,'正在核对固件版本');
  state.retention={format:1,current:version(123,'b'),backups:[version(121,'a')]};
  await tick();
  assert.equal(element('-current').textContent,'当前固件 1.123');
  assert.equal(element('-backups').children[0].button.textContent,'删除固件 1.121');
  assert.equal(state.requests.some(command=>command.op==='discard_update_upload'),false);
  state.statusError={coreCode:'unsupported'};
  await panel.query();
  assert.equal(panel.pollTimer,null,'finished retention checks should not resume on an unsupported status');
  assert.match(element('-state').textContent,/未启用网页安装服务/);
  assert.equal(state.calls.length,2);
}
console.log('PASS: a finished upload needs no removal, one confirmation submits, polling resumes after a lost reply and device restart.');

{
  const originalFetch=globalThis.fetch;
  const originalConfirm=globalThis.confirm;
  let requests=0;
  try {
    globalThis.confirm=function(message){assert.equal(this,globalThis);assert.match(message,/123/);return true;};
    globalThis.fetch=function(url,{headers}) {
      assert.equal(this,globalThis);
      requests++;
      return url.endsWith('/preview') ? preview : {status:202,json:async()=>({state:'received',
        request_id:headers['X-RustSimHub-Update-Request'],epoch:123,manifest_sha256:manifest})};
    };
    const {panel,select}=fixture({native:true});
    await panel.query();
    await select(initialFile);
    await panel.submit();
    assert.equal(requests,2);
    panel.reset();
  } finally {
    globalThis.fetch=originalFetch;
    if (originalConfirm===undefined) delete globalThis.confirm;
    else globalThis.confirm=originalConfirm;
  }
}
console.log('PASS: browser fetch and confirmation use the Window receiver.');

{
  const {panel,element,state,tick}=fixture();
  const backup=version(121,'c');
  state.retention={format:1,current:version(123,'d'),backups:[backup]};
  await panel.query();
  assert.equal(element('-current').textContent,'当前固件 1.123');
  assert.equal(element('-backups').children[0].button.disabled,true);
  state.canDelete=true;
  await panel.query();
  state.consent=false;
  await element('-backups').children[0].button.onclick();
  assert.equal(state.requests.some(command=>command.op==='delete_update_backup'),false);
  state.consent=true;
  await element('-backups').children[0].button.onclick();
  assert.deepEqual(state.requests.at(-1),{op:'delete_update_backup',backup});
  state.retention={...state.retention,backups:[]};
  await tick();
  assert.equal(element('-backups').children.length,0);
  assert.match(element('-state').textContent,/已删除固件 1.121/);
  assert.equal(state.receipt.phase,'restored');
  assert.equal(element('-discard'),undefined);
}
console.log('PASS: backup deletion remains a separate confirmed action and only targets the selected backup.');

{
  const {panel,element,state,select,tick}=fixture();
  const MiB=1024*1024, slot=(epoch,char,size=8)=>({version:version(epoch,char),bytes:size*MiB});
  const current=version(122,'1'), newer=version(121,'2'), older=version(120,'3');
  state.canDelete=true;
  state.uploadSpace={available_bytes:40*MiB,reserve_bytes:16*MiB};
  state.retention={format:1,current,backups:[newer,older]};
  await panel.query();
  await select({name:'release.rshapp',size:10*MiB});
  // An updater without a report still states the rollback versions.
  assert.equal(element('-fallback').textContent,'固件 1.122、1.121');
  assert.equal(element('-cleanup').textContent,'设备尚未报告');
  assert.equal(element('-free').textContent,'设备尚未报告');
  assert.match(element('-scope').textContent,/未报告/);
  assert.equal(element('-submit').disabled,false);
  state.consent=false;
  await panel.submit();
  assert.match(state.asked,/保留固件 1.122、1.121供回退。设备未报告清理范围/);

  const report={format:1,current,rotates_out:{version:older,bytes:8*MiB},reclaimable:[slot(118,'5',6)],
    unlisted:[slot(117,'6')],omitted:0};
  state.cleanup=report;
  await panel.query();
  assert.equal(element('-cleanup').textContent,'固件 1.118、1.120，约 14.00 MiB');
  assert.equal(element('-free').textContent,'约 44.00 MiB');
  assert.match(element('-scope').textContent,/可自动清理：固件 1.118。/);
  assert.match(element('-scope').textContent,/自动保留当前版本和最近两个已确认的回退版本/);
  await panel.submit();
  assert.match(state.asked,/保留固件 1.122、1.121供回退，清理固件 1.118、1.120。/);
  assert.equal(state.calls.length,1,'declining the plan uploads nothing');

  // A report for another version, a kept version or missing sizes is not shown.
  for (const bad of [{...report,current:newer},{...report,rotates_out:null},{...report,rotates_out:slot(119,'8')},
      {...report,reclaimable:[{version:newer,bytes:1}]},{...report,unlisted:[slot(118,'5')]},{...report,omitted:-1}]) {
    state.cleanup=bad;
    await panel.query();
    assert.equal(element('-cleanup').textContent,'设备尚未报告');
    assert.equal(element('-unlisted').children.length,0);
  }

  state.cleanup=report;
  await panel.query();
  assert.equal(element('-unlisted').hidden,false);
  state.consent=true;
  await element('-unlisted').children[0].button.onclick();
  assert.match(state.asked,/永久删除旧固件 1.117/);
  assert.deepEqual(state.requests.at(-1),{op:'delete_update_backup',backup:version(117,'6')});
  state.cleanup=undefined;
  await tick();
  assert.doesNotMatch(element('-state').textContent,/已删除/,'a missing report proves nothing');
  state.cleanup={...report,unlisted:[]};
  await tick();
  assert.match(element('-state').textContent,/已删除固件 1.117/);
  assert.equal(element('-unlisted').hidden,true);

  state.retention={format:1,current,backups:[newer]};
  state.cleanup={...report,rotates_out:null,reclaimable:[],unlisted:[]};
  await panel.query();
  assert.equal(element('-cleanup').textContent,'无需清理');
  assert.equal(element('-free').textContent,'约 30.00 MiB');
}
console.log('PASS: upgrade forecast names rollback, cleanup and remaining space, rejects mismatched reports and removes unlisted firmware only on request.');

{
  const {panel,element,state,select}=fixture();
  state.statusError={coreCode:'unsupported'};
  await panel.query();
  assert.match(element('-state').textContent,/未启用网页安装服务/);
  await select(initialFile);
  assert.match(element('-state').textContent,/已验证.*未启用网页安装服务/);
  assert.equal(element('-submit').disabled,true);
  await panel.submit();
  state.statusError=null;
  for (const flag of [undefined,false,'true']) {
    state.canSubmit=flag;
    await panel.query();
    assert.match(element('-state').textContent,/仅可检查/);
    await panel.submit();
    assert.equal(element('-submit').disabled,true);
  }
  assert.deepEqual(state.calls.map(call=>call.url),['/api/update/v1/preview']);
  state.canSubmit=true;
  state.canDelete=undefined;
  state.retention={format:1,current:version(121,'d'),backups:[version(120,'c')]};
  await panel.query();
  assert.equal(element('-submit').disabled,false);
  assert.equal(element('-backups').children[0].button.disabled,true);
  state.canDelete=true;
  await panel.query();
  const remove=element('-backups').children[0].button;
  assert.equal(remove.disabled,false);
  for (const [problem,expected] of [[{coreCode:'busy'},/设备忙/],[{coreCode:'update_pending'},/另有更新/],
        [{coreCode:'denied'},/所有者/],[{httpStatus:403},/所有者/]]) {
    state.statusError=problem;
    await panel.query();
    assert.match(element('-state').textContent,expected);
    assert.equal(element('-submit').disabled,true);
    assert.equal(element('-retention').hidden,true);
    await remove.onclick();
    await panel.submit();
  }
  assert.equal(element('').disabled,true);
  await select(initialFile);
  assert.equal(state.calls.length,1);
  assert.ok(state.requests.every(command=>command.op==='update_upload_status'));
  state.statusError=null;
  await panel.query();
  assert.equal(element('').disabled,false);
}
console.log('PASS: unsupported and preview-only devices, separate deletion permission, denied and busy status do not reuse stale capabilities.');

for (const lost of [false,true]) {
  const {panel,element,state,select,advance}=fixture();
  await panel.query();
  await select(initialFile);
  state.lost=lost;
  state.statusError={coreCode:'busy'};
  await panel.submit();
  await wait();
  const expected={...state.receipt,phase:'confirmed'};
  state.statusError=null;
  advance(70000);
  for(const receipt of [null,oldReceipt,{...expected,epoch:124},{...expected,manifest_sha256:'e'.repeat(64)},
      {...expected,phase:'unknown'},{...expected,request_id:'-'.repeat(36)}]){
    state.receipt=receipt;
    await panel.query();
    assert.equal(panel.waiting(),true);
    assert.equal(element('-submit').disabled,true);
    assert.doesNotMatch(element('-receipt').textContent,/通过健康检查|恢复原版本/);
    await panel.submit();
  }
  advance(500000);
  state.receipt=null;
  await panel.query();
  assert.equal(element('-progress').hidden,true);
  assert.equal(element('-submit').disabled,true);
  assert.equal(element('-query').disabled,false);
  assert.match(element('-state').textContent,/刷新状态.*勿重复提交/);
  state.receipt=expected;
  await panel.query();
  assert.equal(panel.waiting(),false);
  assert.match(element('-receipt').textContent,/通过健康检查/);
  assert.deepEqual(state.calls.map(call=>call.url),['/api/update/v1/preview','/api/update/v1/submit']);
}
console.log('PASS: missing, malformed and unrelated receipts never unlock repeat submission, including after automatic polling stops.');

{
  const {panel,element,state,select}=fixture();
  await panel.query();
  await select(initialFile);
  state.submitStatus=403;
  await panel.submit();
  assert.equal(element('-submit').disabled,true);
  assert.equal(panel.waiting(),false);
  assert.match(element('-state').textContent,/所有者/);
  await panel.submit();
  assert.equal(state.calls.length,2);
}
console.log('PASS: submission denied by device requires a new capability check.');

{
  const {panel,element,state,select}=fixture();
  await panel.query();
  state.preview={ok:false,status:403};
  await select(initialFile);
  assert.equal(element('').disabled,true);
  await panel.query();
  state.preview=preview;
  await select(initialFile);
  state.submitStatus=409;
  await panel.submit();
  await wait();
  assert.equal(element('-submit').disabled,true);
  assert.equal(panel.candidate,null);
  await panel.submit();
  assert.equal(state.calls.filter(item=>item.url.endsWith('/submit')).length,1);
}
console.log('PASS: preview authorization failures close file input, and submission conflicts invalidate the checked package.');

for (const lost of [true,false]) {
  const first=fixture();
  await first.panel.query();
  await first.select(initialFile);
  first.state.lost=lost;
  first.state.statusError={coreCode:'busy'};
  await first.panel.submit();
  await wait();
  const storage=first.storage;
  const [[key,raw]]=storage.records;
  assert.ok(key.endsWith('c'.repeat(64)));
  const expected=first.state.receipt;
  assert.deepEqual(JSON.parse(raw),{request_id:expected.request_id,epoch:123,manifest_sha256:manifest});
  first.panel.reset();
  assert.equal(storage.records.size,1);
  const other=fixture({storage,pin:'d'.repeat(64)});
  await other.panel.query();
  assert.equal(other.panel.waiting(),false);
  assert.equal(storage.records.size,1);
  const next=fixture({storage});
  await next.panel.query();
  assert.equal(next.panel.waiting(),true);
  assert.equal(next.element('').disabled,true);
  assert.doesNotMatch(next.element('-receipt').textContent,/恢复原版本/);
  next.state.receipt={...expected,phase:'running'};
  await next.panel.query();
  assert.equal(storage.records.size,1);
  next.state.receipt={...expected,phase:lost?'confirmed':'restored'};
  await next.panel.query();
  assert.equal(storage.records.size,0);
  assert.equal(next.panel.waiting(),false);
  assert.equal(next.state.calls.length,0);
  assert.ok(next.state.requests.every(command=>command.op==='update_upload_status'));
}
console.log('PASS: tab reload and sign-out preserve only the exact operation reference for the same device until a matching terminal receipt.');

{
  const {panel,storage,select,state}=fixture();
  await panel.query();
  await select(initialFile);
  let finish;
  panel.fetch=(url,options)=>{
    assert.equal(url,'/api/update/v1/submit');
    assert.equal(JSON.parse([...storage.records.values()][0]).request_id,options.headers['X-RustSimHub-Update-Request']);
    return new Promise(resolve=>{finish=resolve;});
  };
  const action=panel.submit();
  assert.equal(storage.records.size,1,'request reference is durable for this tab before the upload resolves');
  state.token=null;
  panel.reset();
  finish({status:403});
  await action;
  assert.equal(storage.records.size,1,'late replies from the previous login do not clear the record');
  const fresh=fixture({storage});
  await fresh.panel.query();
  assert.equal(fresh.panel.waiting(),true);
  assert.equal(fresh.state.calls.length,0);
}
console.log('PASS: reset during submission keeps the written reference and ignores stale session replies.');

for (const status of [400,401,403,408,409,413,422,429]) {
  const {panel,storage,state,select}=fixture();
  await panel.query();
  await select(initialFile);
  state.submitStatus=status;
  await panel.submit();
  await wait();
  assert.equal(storage.records.size,0,'explicit rejection '+status);
}

for (const error of ['missing pin','corrupt','read','write','readback']) {
  const storage=tabStorage();
  if (error==='read') storage.getItem=()=>{throw Error('blocked');};
  if (error==='write') storage.setItem=()=>{throw Error('full');};
  if (error==='readback') storage.setItem=()=>{};
  if (error==='corrupt') storage.records.set('rsh-update-v1:'+'c'.repeat(64),'{');
  const {panel,element,state,select}=fixture({storage,pin:error==='missing pin'?null:'c'.repeat(64)});
  await panel.query();
  await select(initialFile);
  await panel.submit();
  assert.equal(element('-submit').disabled,true);
  assert.match(element('-state').textContent,/设备身份|安装记录/);
  assert.deepEqual(state.calls.map(call=>call.url),['/api/update/v1/preview']);
  if (error==='corrupt') assert.equal(storage.records.size,1);
}
console.log('PASS: definitive rejection clears the record. Missing identity, damaged records and unavailable tab storage prevent submission.');

{
  const downloaded = {epoch:123,manifest_sha256:manifest,schema_min:6,schema_max:6};
  const {panel,storage,state} = fixture();
  await panel.installDownloaded({...downloaded,manifest_sha256:'bad'});
  await panel.installDownloaded({...downloaded,epoch:122});
  state.canSubmit = false;
  await panel.installDownloaded(downloaded);
  state.canSubmit = true;
  assert.equal(state.calls.length,0,'invalid, old and unauthorized packages are not sent');
  state.consent = false; // one click is enough: there is no second question
  await panel.installDownloaded(downloaded);
  assert.equal(state.calls[0].url,'/api/update/v1/auto');
  const body = JSON.parse(state.calls[0].options.body);
  assert.deepEqual(body,{action:'install',request_id:state.receipt.request_id,manifest_sha256:manifest});
  assert.equal(storage.records.size,1,'the installation is followed like an uploaded package');
  assert.equal(panel.waiting(),true);
  await panel.installDownloaded(downloaded);
  assert.equal(state.calls.length,1,'a running installation is not sent twice');
}
console.log('PASS: a package downloaded by the device installs with one click and is recorded like an upload.');

{
  const {panel,state} = fixture();
  const install = panel.installDownloaded({epoch:123,manifest_sha256:manifest,schema_min:6,schema_max:6});
  state.token = 'f'.repeat(64);
  await install;
  assert.equal(state.calls.length,0);
}
console.log('PASS: an owner session change cancels the pending click.');

{
  const {panel,state,storage,element} = fixture();
  let visible = true;
  const install = panel.installDownloaded({epoch:123,manifest_sha256:manifest,schema_min:6,schema_max:6}, () => visible);
  visible = false;
  await install;
  assert.equal(state.calls.length,0);
  assert.equal(storage.records.size,0);
  assert.match(element('-state').textContent,/未提交自动安装/);
}
console.log('PASS: leaving the foreground while checking space cannot create a request.');
