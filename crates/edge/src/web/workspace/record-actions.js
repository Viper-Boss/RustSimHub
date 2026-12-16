// SPDX-License-Identifier: AGPL-3.0-only
const ID = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const sequence = value => typeof value === 'string' && /^(0|[1-9][0-9]{0,18})$/.test(value) && BigInt(value) <= 9223372036854775807n;
const cursor = value => typeof value?.db_epoch === 'string' && value.db_epoch.length > 0 && value.db_epoch.length <= 64 &&
  sequence(value.seq) ? {db_epoch:value.db_epoch,seq:value.seq} : null;
const count = value => Number.isSafeInteger(value) && value >= 0;

export class RecordActions {
  constructor({request,refresh,verifySms,reauthenticateCalls,onChange,currentView}) {
    Object.assign(this,{request,refresh,verifySms,reauthenticateCalls,onChange,currentView});
    this.modes = {sms:false,trash:false,call:false};
    this.selected = {sms:new Set(),trash:new Set(),call:new Set()};
    this.job = null;
    this.uncertain = new Map();
  }
  reset() {
    for (const kind of Object.keys(this.modes)) {
      this.modes[kind]=false;
      this.selected[kind].clear();
    }
    this.onChange();
  }
  choose(kind,id,selected) {
    if (!this.job && this.modes[kind] && ID.test(id)) {
      if (selected) this.selected[kind].add(id);
      else this.selected[kind].delete(id);
      this.onChange();
    }
  }
  group(kind) { return kind==='call'?'call':'sms'; }
  needsReview(kind) { return this.uncertain.has(this.group(kind)); }
  selectVisible(kind,ids) {
    if (this.job || this.needsReview(kind) || !this.modes[kind]) return;
    const visible=ids.filter(id=>ID.test(id));
    const clear=visible.every(id=>this.selected[kind].has(id));
    for (const id of visible) {
      if (clear) this.selected[kind].delete(id);
      else this.selected[kind].add(id);
    }
    this.onChange();
  }
  toggle(kind) {
    if (this.job || this.needsReview(kind)) return;
    this.modes[kind]=!this.modes[kind];
    this.selected[kind].clear();
    this.onChange();
  }
  restrict(kind,ids) {
    for (const id of this.selected[kind]) if (!ids.has(id)) this.selected[kind].delete(id);
  }
  async callScope(stillOpen) {
    const query={op:'call_history_status'};
    try {
      return await this.request(query);
    } catch (error) {
      // Older devices report stale owner verification as a generic denial.
      if (!['owner_reauthentication_required','denied'].includes(error?.coreCode) || !stillOpen()) throw error;
      try { await this.reauthenticateCalls(); }
      catch {
        throw Object.assign(Error('请用所有者账号重新登录后再管理通话记录。'),{coreCode:'owner_reauthentication_required'});
      }
      return stillOpen()?this.request(query):null;
    }
  }
  async execute(kind,all=false,visibleIds) {
    if (this.job || this.needsReview(kind)) return '';
    const stillOpen=this.currentView(kind);
    const whole=all || kind==='otp';
    const ids=whole?[]:[...new Set(visibleIds || this.selected[kind])];
    if (!whole && (!ids.length || ids.some(id=>!ID.test(id)))) return '请先选择列表中的记录。';
    const marker={};this.job=marker;this.onChange();
    const calls=kind==='call',trash=kind==='trash',otp=kind==='otp';
    const label=calls?'删除':trash?(whole?'永久删除':'恢复'):'移到回收站';
    let wrote=false,changed=0,message='';
    try {
      let callScope;
      if (calls) callScope=await this.callScope(stillOpen);
      else if (!await this.verifySms()) return '请验证所有者身份后再管理短信。';
      if (!stillOpen()) return '';
      if (whole) {
        const scope=calls?callScope:await this.request({op:otp?'sms_otp_status':'sms_folder_status'});
        if (!stillOpen()) return '';
        const amount=calls?scope.ended:scope[otp?'otp_inbox':trash?'trash':'inbox'];
        const version=cursor(calls?scope.through:scope.version);
        if (!count(amount) || !version || (!calls && !sequence(scope.head_seq))) throw Error('设备没有返回有效范围。');
        if (!amount) return calls ? '当前没有已结束的通话记录可清除（进行中的通话会保留）。' : '没有可处理的记录。';
        const question=calls?`删除全部 ${amount} 条已结束的通话记录？`:trash?
          `永久删除回收站的 ${amount} 条短信？这些短信无法从回收站恢复，SIM 存储保持原样。`:otp?
          `将收件箱识别到的 ${amount} 条验证码短信移到本地回收站？`:
          `将收件箱全部 ${amount} 条短信移到本地回收站？`;
        const scopeNote=calls || trash ? '' : '\n范围包括历史 SIM 卡的本机短信，不受搜索和筛选限制。';
        if (!confirm(question+scopeNote) || !stillOpen()) return '';
        wrote=true;
        const result=await this.request(calls?{op:'clear_call_history',through:version,expected:amount}:otp?
          {op:'apply_sms_otp_folder',version,head_seq:scope.head_seq,expected:amount}:
          {op:'apply_sms_folder',version,head_seq:scope.head_seq,purge:trash});
        if (result?.changed!==amount) throw Error('设备回执不匹配。');
        changed=amount;
      } else {
        const unit=calls?'条通话记录':'条短信';
        if (!confirm(`${label}所选 ${ids.length} ${unit}？`) || !stillOpen()) return '';
        for (let offset=0; stillOpen() && offset<ids.length; offset+=32) {
          const batch=ids.slice(offset,offset+32);
          wrote=true;
          const result=await this.request(calls?{op:'delete_call_history',call_ids:batch}:
            {op:'set_sms_deleted_batch',sms_ids:batch,deleted:!trash});
          if (!count(result?.changed) || result.changed>batch.length) throw Error('设备回执不匹配。');
          changed+=result.changed;
        }
      }
      message='已'+label+' '+changed+' 条记录。';
    } catch (error) {
      const code=error?.coreCode;
      const status=error?.status;
      const unknown=wrote && !['denied','owner_reauthentication_required','busy','records_changed'].includes(code);
      if (unknown) this.uncertain.set(this.group(kind),kind);
      message=(changed?'已确认 '+changed+' 条。':'')+
        (code==='records_changed'?'确认后记录发生变化，请核对新列表。':
          code==='busy'?(calls?'设备或 SIM 正忙，请稍后重试（进行中的通话不会被清除）。':'设备或 SIM 正忙，请稍后重试。'):
          calls&&code==='owner_reauthentication_required'?(wrote?'所有者验证已过期，请重新发起清除。':'请用所有者账号重新登录后再管理通话记录。'):
          calls&&(code==='denied'||status===403||status===401)?'当前账号无权限管理通话记录，请使用所有者账号登录。':
          unknown?'操作结果待核对，请先刷新记录。':(error?.message || '操作未提交。'));
    } finally {
      if (this.job===marker) {
        if (wrote) {
          this.reset();
          if (stillOpen()) {
            try { await this.refresh(kind); }
            catch {
              this.uncertain.set(this.group(kind),kind);
              message+=' 列表刷新未完成。';
            }
          }
        }
        this.job=null;this.onChange();
      }
    }
    return stillOpen()?message:'';
  }
  async reconcile(kind) {
    if (this.job) return;
    const review=this.uncertain.get(this.group(kind));
    if (!review) return;
    const stillOpen=this.currentView(kind), marker={};
    this.job=marker; this.onChange();
    try {
      await this.refresh(review);
      if (stillOpen()) this.uncertain.delete(this.group(kind));
    } finally {
      if (this.job===marker) { this.job=null; this.onChange(); }
    }
  }
}
