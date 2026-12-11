// SPDX-License-Identifier: AGPL-3.0-only
const uuid=value=>typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
export function smsListText(sms){
 const d=sms?.display;
 const prefix=d&&typeof d.sender==='string'&&typeof d.timestamp==='string'&&typeof d.preview==='string'
  ?`${d.sender.slice(0,256)||'未知发件人'}\n${d.timestamp.slice(0,128)||'时间未知'}\n${d.preview.slice(0,384)|| (sms.binary?'二进制短信':'（正文为空）')}`
  :'短信 · 点击查看内容';
 return prefix+(sms.binary?'\n二进制短信':'')+(sms.duplicate_candidate?'\n可能重复，待核对':'');
}
export function smsDetailText(detail){
 if(typeof detail?.sender!=='string'||detail.sender.length>256||typeof detail.timestamp!=='string'||detail.timestamp.length>128||typeof detail.text!=='string'||detail.text.length>4096||!Array.isArray(detail.data)||detail.data.length>4096||detail.data.some(v=>!Number.isInteger(v)||v<0||v>255))throw Error('短信详情暂不可显示');
 return `来自：${detail.sender}\n时间：${detail.timestamp||'未知'}\n\n${detail.text||'（没有文字正文）'}`+(detail.data.length?`\n\n二进制内容：${detail.data.length} 字节`:'');
}
export class SmsManager {
 constructor({document,request,reloadInbox,confirm,onTrashRows=()=>{},onRead=()=>{},clearDetail=()=>{document.getElementById('sms-detail').textContent='';},sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms))}){
  this.doc=document;this.sleep=sleep;this.request=request;this.reloadInbox=reloadInbox;this.clearDetail=clearDetail;this.onTrashRows=onTrashRows;this.onRead=onRead;this.confirm=confirm;this.$=id=>document.getElementById(id);this.generation=0;
  this.$('delete-sms').onclick=()=>void this.deleteSelected();
  this.$('trash-refresh').onclick=()=>void this.loadTrash(true);
  this.$('more-trash').onclick=()=>void this.loadTrash();
  this.$('sms-read-all').onclick=()=>void this.markAllRead();this.review=new SmsDuplicateReview({document,request});this.reset();
 }
 reset(){this.generation++;this.reading=false;this.$('sms-read-all').disabled=false;this.$('sms-read-state').textContent='';this.available=false;this.selected=null;this.review.reset();this.cursor=null;this.active=null;this.loading=null;this.uncertain=false;this.preview=0;this.restoreButtons=new Set();this.$('trash-section').hidden=true;this.$('trash-list').replaceChildren();this.$('trash-detail').textContent='';this.$('sms-management-state').textContent='删除和恢复需要所有者最近5分钟内登录';this.$('more-trash').disabled=true;this.update();}
 current(g){if(g!==this.generation)throw Error('短信管理会话已结束');}
 // Clears the unread-SMS indicator: every message the inbox lists is marked seen,
 // the same as opening each one. Paced to one per second: Edge allows 120 API requests a
 // minute in total and the phone panel polls every 2 s. A failed mark is retried once after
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
    let ack;try{ack=await mark();}catch{this.current(g);state.textContent=`已标记 ${done}/${ids.length} 条，请求过于频繁，1 分钟后自动继续…`;await this.sleep(61000);this.current(g);ack=await mark();}
    this.current(g);if(ack?.ok===true)this.onRead(id);done++;state.textContent=`正在标记 ${done}/${ids.length}…`;
   }
   state.textContent=ids.length?`已将 ${done} 条短信标为已读，短信提示会停止`:'收件箱没有短信';
  }catch(error){if(g===this.generation)state.textContent=`没有全部完成（已标记 ${done} 条，保持已读）：${error.message}`;}
  finally{if(g===this.generation){this.reading=false;button.disabled=false;}}
 }
 update(){this.review.setOwner(this.available);this.$('delete-sms').disabled=!this.available||!this.selected||!!this.active||!!this.loading||this.uncertain;this.$('trash-refresh').disabled=!this.available||!!this.active||!!this.loading;for(const button of this.restoreButtons)button.disabled=!this.available||!!this.active||!!this.loading||this.uncertain;}
 select(id,detail=null){this.selected=id;this.review.select(id,detail);this.update();}
 async permissions(){const g=this.generation;try{const r=await this.request({op:'sms_management_status'});this.current(g);this.available=r.available===true;this.$('trash-section').hidden=!this.available;this.update();return this.available;}catch{if(g===this.generation){this.available=false;this.$('trash-section').hidden=true;this.update();}return false;}}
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
 async deleteSelected(){const id=this.selected;if(!this.available||!id||this.active||this.loading||this.uncertain)return;if(!this.confirm('将这条短信移到棒子本地回收站？其他客户端也会隐藏它，SIM 存储保持不变。'))return;await this.change(id,true);}
 async restore(id){if(!this.available||this.active||this.loading||this.uncertain)return;if(!this.confirm('恢复这条短信，让其他客户端重新可见？'))return;await this.change(id,false);}
 async change(id,deleted){
  const g=this.generation,marker={};let confirmed=false,submitted=false;this.active=marker;this.update();
  try{const allowed=await this.permissions();this.current(g);if(!allowed){this.$('sms-management-state').textContent='操作未提交：无法确认最近5分钟内的所有者登录。请点击“重新登录管理短信”，再选择记录操作。';return;}
   if(deleted&&this.selected!==id){this.$('sms-management-state').textContent='当前短信选择已变化，操作未提交；请重新核对记录。';return;}
   submitted=true;const result=await this.request({op:deleted?'delete_sms':'restore_sms',sms_id:id});this.current(g);if(result.sms_id!==id||result.deleted!==deleted)throw Error('操作响应不匹配');confirmed=true;this.selected=null;this.review.reset();this.clearDetail();this.$('trash-detail').textContent='';this.preview++;
   await this.reloadInbox();this.current(g);if(!await this.loadTrash(true,true))throw Error('回收站刷新未完成');this.current(g);this.$('sms-management-state').textContent=deleted?'已移到本地回收站；其他客户端补同步后会隐藏该记录':'已恢复；其他客户端补同步后可重新查看';
  }catch(error){if(g===this.generation){this.uncertain=submitted&&!confirmed;this.$('sms-management-state').textContent=confirmed?'操作已确认，列表刷新未完成；请刷新核对':submitted?`操作结果未确认：${error.message||'连接中断'}。请刷新状态核对；不会自动重试`:'操作未提交，请重新登录后核对记录。';}}
  finally{if(this.active===marker){this.active=null;this.update();}}
 }
}

const smsUuid=value=>typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
function reviewText(detail,id){
 if(detail?.summary?.id!==id||!smsUuid(id)||typeof detail.sender!=='string'||detail.sender.length>256||typeof detail.timestamp!=='string'||detail.timestamp.length>128||typeof detail.text!=='string'||detail.text.length>4096||!Array.isArray(detail.data)||detail.data.length>4096||detail.data.some(v=>!Number.isInteger(v)||v<0||v>255))throw Error('短信核对响应无效');
 return JSON.stringify({id,line:detail.summary.line,sender:detail.sender,timestamp:detail.timestamp,text:detail.text,binary_bytes:detail.data.length,binary_hex:detail.data.map(v=>v.toString(16).padStart(2,'0')).join('')},null,2);
}

// Candidate links preserve ambiguity. Reviewing sends only explicit read commands;
// local deletion stays in the existing Owner/consent/tombstone flow above.
export class SmsDuplicateReview {
 constructor({document,request}){this.$=id=>document.getElementById(id);this.request=request;this.generation=0;this.owner=false;this.$('sms-compare').onclick=()=>this.compare();this.$('sms-compare-trash').onclick=()=>this.compare(true);this.reset();}
 reset(){this.generation++;this.id=null;this.candidate=null;this.loading=null;this.loadedFromTrash=false;this.$('sms-comparison').hidden=true;this.$('sms-comparison-current').textContent='';this.$('sms-comparison-prior').textContent='';this.$('sms-comparison-state').textContent='';this.update();}
 update(){this.$('sms-compare').disabled=!this.candidate||!!this.loading;this.$('sms-compare-trash').disabled=!this.owner||!this.candidate||!!this.loading;this.$('sms-compare-trash').hidden=!this.owner;}
 setOwner(owner){
  if(this.owner&&!owner&&(this.loading?.trash||this.loadedFromTrash)){this.generation++;this.loading=null;this.loadedFromTrash=false;this.$('sms-comparison-prior').textContent='';this.$('sms-comparison-state').textContent='所有者权限已变化，请重新登录后核对回收站。';}
  this.owner=owner;this.update();
 }
 select(id,detail){
  this.reset();
  if(!detail?.summary?.duplicate_candidate)return;
  this.$('sms-comparison').hidden=false;
  try{
   const text=reviewText(detail,id),candidate=detail.summary.duplicate_candidate;
   if(!smsUuid(candidate)||candidate===id)throw Error('候选关联无效');
   this.id=id;this.candidate=candidate;this.$('sms-comparison-current').textContent=text;
   this.$('sms-comparison-state').textContent='候选旧记录保留独立ID。相同内容也可能来自两条真实来信；请先核对，再决定是否将当前记录移到本地回收站。';
  }catch(error){this.$('sms-comparison-state').textContent=error.message||'候选关联暂不可用';}
  this.update();
 }
 async compare(trash=false){
  if(!this.candidate||this.loading||trash&&!this.owner)return false;
  const g=this.generation,id=this.id,candidate=this.candidate,marker={trash};this.loading=marker;this.loadedFromTrash=false;this.$('sms-comparison-prior').textContent='';this.$('sms-comparison-state').textContent='正在读取候选旧记录…';this.update();
  try{
   const detail=await this.request({op:trash?'deleted_sms_detail':'sms_detail',sms_id:candidate});
   if(g!==this.generation||id!==this.id||candidate!==this.candidate||trash&&!this.owner)return false;
   const text=reviewText(detail,candidate);this.$('sms-comparison-prior').textContent=text;this.loadedFromTrash=trash;
   this.$('sms-comparison-state').textContent=trash?'已读取回收站中的候选旧记录。核对后可使用“移到回收站”处理当前记录；旧记录保持原状态。':'已读取候选旧记录；两条本地记录各有独立ID。核对后可使用“移到回收站”处理当前记录，也可保留两份。';return true;
  }catch(error){if(g===this.generation){this.$('sms-comparison-prior').textContent='';this.$('sms-comparison-state').textContent=trash?'回收站中的候选暂不可查看，请检查所有者登录和权限。':'候选旧记录暂不可查看；它可能已移入回收站。所有者可手动选择从回收站读取。';}return false;}
  finally{if(this.loading===marker){this.loading=null;this.update();}}
 }
}
