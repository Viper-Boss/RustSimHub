// SPDX-License-Identifier: AGPL-3.0-only
const uuid=value=>typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
export function smsListText(sms){
 const d=sms?.display;
 const lines=[];
 if(d&&typeof d.sender==='string'&&typeof d.timestamp==='string'&&typeof d.preview==='string'){
  lines.push(d.sender.slice(0,256)||'未知发件人',d.timestamp.slice(0,128)||'时间未知');
  if(d.preview)lines.push(d.preview.slice(0,384));
  else if(!sms.binary)lines.push('（正文为空）');
 }else lines.push('短信 · 点击查看内容');
 if(sms.binary)lines.push('二进制短信');
 if(sms.duplicate_candidate)lines.push('可能重复，待核对');
 return lines.join('\n');
}
export function smsBodyText(detail){
 const body=typeof detail.text==='string'?detail.text:'';
 const size=Array.isArray(detail.data)?detail.data.length:0;
 const binary=size?'二进制短信 · '+size+' 字节':detail.summary?.binary===true?'二进制短信':'';
 return [body,binary].filter(Boolean).join('\n\n')||'（没有文字正文）';
}
export function smsDetailText(detail){
 if(typeof detail?.sender!=='string'||detail.sender.length>256||typeof detail.timestamp!=='string'||detail.timestamp.length>128||typeof detail.text!=='string'||detail.text.length>4096||!Array.isArray(detail.data)||detail.data.length>4096||detail.data.some(v=>!Number.isInteger(v)||v<0||v>255))throw Error('短信详情暂不可显示');
 return `来自：${detail.sender}\n时间：${detail.timestamp||'未知'}\n\n${smsBodyText(detail)}`;
}
export class SmsManager {
 constructor({document,request,reloadInbox,confirm,reviewButton,verifyOwner,canChange=()=>true,onReviewChange=()=>{},onTrashRows=()=>{},onRead=()=>{},clearDetail=()=>{document.getElementById('sms-detail').textContent='';},sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms))}){
  this.doc=document;this.sleep=sleep;this.request=request;this.reloadInbox=reloadInbox;this.clearDetail=clearDetail;this.onTrashRows=onTrashRows;this.onRead=onRead;this.confirm=confirm;this.$=id=>document.getElementById(id);this.generation=0;
  Object.assign(this,{reviewButton,verifyOwner,canChange,onReviewChange});
  if(reviewButton)reviewButton.onclick=()=>this.reconcileChange();
  this.$('delete-sms').onclick=()=>void this.deleteSelected();
  this.$('trash-refresh').onclick=()=>void this.loadTrash(true);
  this.$('more-trash').onclick=()=>void this.loadTrash();
  this.$('sms-read-all').onclick=()=>void this.markAllRead();this.review=new SmsDuplicateReview({document,request});this.reset();
 }
 reset(){this.generation++;this.reading=false;this.$('sms-read-all').disabled=false;this.$('sms-read-state').textContent='';this.available=false;this.otpFolderApi=false;this.selected=null;this.review.reset();this.cursor=null;this.active=null;this.loading=null;this.pendingChange=null;this.preview=0;this.restoreButtons=new Set();this.$('trash-section').hidden=true;this.$('trash-list').replaceChildren();this.$('trash-detail').textContent='';this.$('sms-management-state').textContent=this.verifyOwner?'':'删除和恢复需要所有者最近5分钟内登录';this.$('more-trash').disabled=true;this.update();}
 current(g){if(g!==this.generation)throw Error('短信管理会话已结束');}
 // Clears the unread-SMS indicator: every message the inbox lists is marked seen,
 // the same as opening each one. Paced to one per second: Edge allows 120 API requests a
 // minute in total and the phone panel polls every 2 s. Only HTTP 429 is retried once after
 // the rate window resets (marking read is idempotent); a second failure stops, marked ones stay read.
 async markAllRead(){
  if(this.reading)return;
  const g=this.generation,button=this.$('sms-read-all'),state=this.$('sms-read-state');this.reading=true;button.disabled=true;state.textContent='正在标记…';
  let done=0;
  try{
   const ids=[];let after=null;
   for(let page=0;;page++){
    if(page===64)throw Error('短信过多，请逐条查看');
    const result=await this.request({op:'inbox',after,limit:16});this.current(g);
    if(!Array.isArray(result?.messages)||result.messages.length>16||result.messages.some(sms=>!uuid(sms?.id)))throw Error('短信列表已变化，请稍后再试');
    for(const sms of result.messages)ids.push(sms.id);
    if(result.messages.length<16)break;
    after=result.cursor;
   }
   for(const id of ids){
    const mark=()=>this.request({op:'notification_read',entity:'sms',record_id:id});
    if(done)await this.sleep(1000);this.current(g);
    let ack;
    try{ack=await mark();}
    catch(error){
     this.current(g);
     if(error?.httpStatus!==429)throw error;
     state.textContent=`已标记 ${done}/${ids.length} 条，请求过于频繁，1 分钟后自动继续…`;
     await this.sleep(61000);this.current(g);ack=await mark();
    }
    this.current(g);
    if(ack?.ok!==true)throw Error('设备未确认短信已读状态');
    this.onRead(id);done++;state.textContent=`正在标记 ${done}/${ids.length}…`;
   }
   state.textContent=ids.length?`已将 ${done} 条短信标为已读，短信提示会停止`:'收件箱没有短信';
  }catch(error){if(g===this.generation)state.textContent=`没有全部完成（已标记 ${done} 条，保持已读）：${error.message}`;}
  finally{if(g===this.generation){this.reading=false;button.disabled=false;}}
 }
 get uncertain(){return !!this.pendingChange;}
 update(){
  if(this.reviewButton){
   this.reviewButton.hidden=!this.uncertain;
   this.reviewButton.disabled=!!this.active||!!this.loading;
  }
  const locked=!this.available&&!this.verifyOwner;
  this.review.setOwner(this.available);this.$('delete-sms').disabled=locked||!this.selected||!!this.active||!!this.loading||this.uncertain;this.$('trash-refresh').disabled=!this.available||!!this.active||!!this.loading;for(const button of this.restoreButtons)button.disabled=locked||!!this.active||!!this.loading||this.uncertain;}
 select(id,detail=null){this.selected=id;this.review.select(id,detail);this.update();}
 async permissions(){const g=this.generation;try{const r=await this.request({op:'sms_management_status'});this.current(g);this.available=r.available===true;this.otpFolderApi=r.otp_folder_api===true;this.$('trash-section').hidden=!this.available;this.update();return this.available;}catch{if(g===this.generation){this.available=false;this.otpFolderApi=false;this.$('trash-section').hidden=true;this.update();}return false;}}
 async loadTrash(reset=false,internal=false){
  if(!this.available||this.loading||this.active&&!internal)return;
  const g=this.generation,marker={};this.loading=marker;this.update();
  try{const page=await this.request({op:'deleted_inbox',after:reset?null:this.cursor,limit:16});this.current(g);
   if(!Array.isArray(page.messages)||page.messages.length>16||!page.cursor||typeof page.cursor.seq!=='string'||typeof page.cursor.db_epoch!=='string')throw Error('回收站响应无效');
   const rows=[],buttons=[];
   for(const sms of page.messages){if(typeof sms.id!=='string'||sms.id.length!==36)throw Error('回收站记录无效');
    const row=this.doc.createElement('div'),label=this.doc.createElement('span'),view=this.doc.createElement('button'),restore=this.doc.createElement('button');row.className='row sms-row';row.setAttribute?.('data-sms-record',sms.id);label.textContent=smsListText(sms);view.textContent='查看';restore.textContent='恢复';view.onclick=()=>void this.showDeleted(sms.id);restore.onclick=()=>void this.restore(sms.id);row.append(label,view,restore);rows.push(row);buttons.push(restore);
   }
   if(reset){this.$('trash-list').replaceChildren();this.$('trash-detail').textContent='';this.preview++;this.restoreButtons.clear();}
   this.$('trash-list').append(...rows);for(const button of buttons)this.restoreButtons.add(button);this.cursor=page.cursor;this.$('more-trash').disabled=page.messages.length<16;this.$('sms-management-state').textContent=page.messages.length?'回收站已更新':'本页没有已删除的短信';this.onTrashRows();return true;
  }catch(error){if(g===this.generation)this.$('sms-management-state').textContent=`回收站读取失败：${error.message||'请重新登录后刷新'}`;return false;}
  finally{if(this.loading===marker){this.loading=null;this.update();}}
 }
 async showDeleted(id){const g=this.generation,preview=++this.preview;try{const detail=await this.request({op:'deleted_sms_detail',sms_id:id});this.current(g);if(preview===this.preview)this.$('trash-detail').textContent=smsDetailText(detail);}catch(error){if(g===this.generation&&preview===this.preview){this.$('trash-detail').textContent='';this.$('sms-management-state').textContent=error.message||'回收站详情暂不可用';}}}
 async deleteSelected(){const id=this.selected;if(!id)return;await this.change(id,true,'将这条短信移到棒子本地回收站？其他客户端也会隐藏它，SIM 存储保持不变。');}
 async restore(id){await this.change(id,false,'恢复这条短信，让其他客户端重新可见？');}
 async refreshFolders(g){
  this.selected=null;this.review.reset();this.clearDetail();this.$('trash-detail').textContent='';this.preview++;
  // Classic resolves without a value on success. The workspace reports partial reads explicitly.
  const inbox=await this.reloadInbox();this.current(g);
  const trash=await this.loadTrash(true,true);this.current(g);
  if(inbox===false||!trash)throw Error('列表刷新未完成');
 }
 async reconcileChange(){
  const pending=this.pendingChange;
  if(!pending||this.active||this.loading)return;
  const g=this.generation, status=this.$('sms-management-state');
  this.active=pending;this.update();
  status.textContent='正在核对上次短信操作…';
  try{
   const allowed=await (this.verifyOwner?this.verifyOwner():this.permissions());this.current(g);
   if(!allowed){status.textContent='请验证所有者身份后再核对。';return;}
   // Only a matching detail proves the current folder. A missing row on either
   // first page is inconclusive, and this check never repeats the write.
   const {id,deleted}=pending;
   if(!uuid(id))throw Error('记录编号无效');
   const read=trash=>this.request({op:trash?'deleted_sms_detail':'sms_detail',sms_id:id});
   let detail,inTrash=deleted;
   try{detail=await read(inTrash);}
   catch{
    this.current(g);
    inTrash=!deleted;
    detail=await read(inTrash);
   }
   this.current(g);
   if(detail?.summary?.id!==id)throw Error('记录不匹配');
   await this.refreshFolders(g);this.current(g);
   this.pendingChange=null;
   const folder=inTrash?'回收站':'收件箱';
   status.textContent=inTrash===deleted?'已核对，该短信在'+folder+'中。':'已核对，该短信仍在'+folder+'中，可重新操作。';
   this.onReviewChange();
  }catch{
   if(g===this.generation)status.textContent='尚未核实该短信的位置和列表，请稍后再核对。不会自动重试。';
  }finally{if(this.active===pending){this.active=null;this.update();}}
 }
 async change(id,deleted,question){
  if ((!this.available&&!this.verifyOwner)||this.active||this.loading||this.uncertain||!this.canChange()) return;
  if (!this.verifyOwner && !this.confirm(question)) return;
  const g=this.generation,marker={};let confirmed=false,submitted=false;this.active=marker;this.update();
  try{const allowed=await (this.verifyOwner?this.verifyOwner():this.permissions());this.current(g);if(!allowed){this.$('sms-management-state').textContent='操作未提交，未完成所有者验证。';return;}
   if(deleted&&this.selected!==id){this.$('sms-management-state').textContent='当前短信选择已变化，操作未提交；请重新核对记录。';return;}
   if(!this.canChange()){this.$('sms-management-state').textContent='操作未提交，请先完成或核对批量操作。';return;}
   if (this.verifyOwner && !this.confirm(question)) return;
   submitted=true;const result=await this.request({op:deleted?'delete_sms':'restore_sms',sms_id:id});this.current(g);if(result.sms_id!==id||result.deleted!==deleted)throw Error('操作响应不匹配');confirmed=true;
   await this.refreshFolders(g);this.current(g);this.$('sms-management-state').textContent=deleted?'已移到本地回收站；其他客户端补同步后会隐藏该记录':'已恢复；其他客户端补同步后可重新查看';
  }catch(error){if(g===this.generation){if(submitted&&!confirmed){this.pendingChange={id,deleted};this.onReviewChange();}
   this.$('sms-management-state').textContent=confirmed?'操作已确认，列表刷新未完成；请刷新核对':submitted?`操作结果未确认：${error.message||'连接中断'}。请${this.reviewButton?'点击“核对上次短信操作”':'刷新状态核对'}，不会自动重试`:'操作未提交，请重新登录后核对记录。';}}
  finally{if(this.active===marker){this.active=null;this.update();}}
 }
}

const smsUuid=value=>typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
function reviewRecord(detail,id){
 if(detail?.summary?.id!==id||!smsUuid(id)||typeof detail.sender!=='string'||detail.sender.length>256||typeof detail.timestamp!=='string'||detail.timestamp.length>128||typeof detail.text!=='string'||detail.text.length>4096||!Array.isArray(detail.data)||detail.data.length>4096||detail.data.some(v=>!Number.isInteger(v)||v<0||v>255))throw Error('短信核对响应无效');
 return {id,line:detail.summary.line,sender:detail.sender,timestamp:detail.timestamp,text:detail.text,binary_bytes:detail.data.length,binary_hex:detail.data.map(v=>v.toString(16).padStart(2,'0')).join('')};
}

// Candidate links preserve ambiguity. Reviewing sends only explicit read commands;
// local deletion stays in the existing Owner/consent/tombstone flow above.
export class SmsDuplicateReview {
 constructor({document,request}){
  this.doc=document;this.$=id=>document.getElementById(id);this.request=request;this.generation=0;this.owner=false;
  this.$('sms-compare').onclick=()=>this.compare();this.$('sms-compare-trash').onclick=()=>this.compare(true);this.reset();
 }
 render(side,record=null,body=''){
  const card=this.$('sms-comparison-'+side);
  const raw=this.$('sms-comparison').tagName==='DETAILS' ? this.$('sms-comparison-raw-'+side) : null;
  const json=record ? JSON.stringify(record,null,2) : '';
  if(!raw){card.textContent=json;return;}
  raw.textContent=json;
  card.replaceChildren();
  if(!record)return;
  const sender=this.doc.createElement('strong');
  const timestamp=this.doc.createElement('small');
  const message=this.doc.createElement('p');
  sender.textContent=record.sender||'未知发件人';
  timestamp.textContent=record.timestamp.replace(/^(\d{4}-\d{2}-\d{2})T/,'$1 ')||'时间未知';
  message.textContent=body;
  card.append(sender,timestamp,message);
 }
 reset(){
  this.generation++;this.id=null;this.candidate=null;this.loading=null;this.loadedFromTrash=false;
  const comparison=this.$('sms-comparison');
  comparison.hidden=true;
  if(comparison.tagName==='DETAILS'){
   comparison.open=false;
   this.$('sms-comparison-raw').open=false;
  }
  this.render('current');this.render('prior');this.$('sms-comparison-state').textContent='';this.update();
 }
 update(){this.$('sms-compare').disabled=!this.candidate||!!this.loading;this.$('sms-compare-trash').disabled=!this.owner||!this.candidate||!!this.loading;this.$('sms-compare-trash').hidden=!this.owner;}
 setOwner(owner){
  if(this.owner&&!owner&&(this.loading?.trash||this.loadedFromTrash)){this.generation++;this.loading=null;this.loadedFromTrash=false;this.render('prior');this.$('sms-comparison-state').textContent='所有者权限已变化，请重新登录后核对回收站。';}
  this.owner=owner;this.update();
 }
 select(id,detail){
  this.reset();
  if(!detail?.summary?.duplicate_candidate)return;
  this.$('sms-comparison').hidden=false;
  try{
   const candidate=detail.summary.duplicate_candidate;
   if(!smsUuid(candidate)||candidate===id)throw Error('候选关联无效');
   const record=reviewRecord(detail,id);
   this.id=id;this.candidate=candidate;this.render('current',record,smsBodyText(detail));
   this.$('sms-comparison-state').textContent='内容相同也可能是不同来信。请先核对两条记录，再决定是否移走当前短信。';
  }catch(error){this.$('sms-comparison-state').textContent=error.message||'候选关联暂不可用';}
  this.update();
 }
 async compare(trash=false){
  if(!this.candidate||this.loading||trash&&!this.owner)return false;
  const g=this.generation,id=this.id,candidate=this.candidate,marker={trash};this.loading=marker;this.loadedFromTrash=false;this.render('prior');this.$('sms-comparison-state').textContent='正在读取候选旧记录…';this.update();
  try{
   const detail=await this.request({op:trash?'deleted_sms_detail':'sms_detail',sms_id:candidate});
   if(g!==this.generation||id!==this.id||candidate!==this.candidate||trash&&!this.owner)return false;
   this.render('prior',reviewRecord(detail,candidate),smsBodyText(detail));this.loadedFromTrash=trash;
   this.$('sms-comparison-state').textContent=trash?'已读取回收站中的候选旧记录。核对后可使用“移到回收站”处理当前记录；旧记录保持原状态。':'已读取候选旧记录；两条本地记录各有独立ID。核对后可使用“移到回收站”处理当前记录，也可保留两份。';return true;
  }catch(error){if(g===this.generation){this.render('prior');this.$('sms-comparison-state').textContent=trash?'回收站中的候选暂不可查看，请检查所有者登录和权限。':'候选旧记录暂不可查看；它可能已移入回收站。所有者可手动选择从回收站读取。';}return false;}
  finally{if(this.loading===marker){this.loading=null;this.update();}}
 }
}
