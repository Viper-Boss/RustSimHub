// SPDX-License-Identifier: AGPL-3.0-only
const types = {sms:'短信',calls:'通话',contacts:'联系人'};
const fields = {
  sender:'发件人',recipient:'收件人',peer:'对方',content:'短信正文',type:'类型',state:'状态',
  delivery_status:'投递状态',timestamp:'时间',created_at:'创建时间',updated_at:'更新时间',
  deleted_at:'删除时间',direction:'方向',remote_number:'对方号码',phase:'通话阶段',
  active_at:'接通时间',ended_at:'结束时间',read_at:'读取时间',end_reason:'结束原因',
  failure_code:'失败代码',display_name:'姓名',notes:'备注',is_favorite:'收藏',avatar:'头像',
  label:'标签',original_number:'原始号码',canonical_e164:'国际号码',region:'地区',is_primary:'主号码'
};
const digest = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value);
const sequence = value => typeof value === 'string' && /^(0|[1-9]\d{0,18})$/.test(value) && BigInt(value) <= 9223372036854775807n;
function validate(condition) { if (!condition) throw Error('设备历史记录格式有误，请刷新来源'); }
function validatePage(page, source, entity, after) {
  const cursor = page?.cursor;
  validate(page?.archived === true && Array.isArray(page.records) && page.records.length <= 16 &&
    cursor?.source === source && cursor.entity === entity && digest(cursor.archive_epoch) && digest(cursor.audience) &&
    (!after || (cursor.archive_epoch === after.archive_epoch && cursor.audience === after.audience)));
  let last = after?.after ?? '0';
  for (const row of page.records) {
    validate(row?.archived === true && row.entity === entity && typeof row.deleted === 'boolean' && sequence(row.id) && BigInt(row.id) > BigInt(last));
    last = row.id;
  }
  validate(cursor.after === last);
}
function addFields(list, values, labels) {
  for (const [key,label] of Object.entries(labels)) {
    const value = values[key];
    if (!['string','number','boolean'].includes(typeof value) || value === '') continue;
    const term = document.createElement('dt'), description = document.createElement('dd');
    term.textContent = label;
    description.textContent = ['is_favorite','is_primary','read','favorite','marked_unread'].includes(key)
      ? (value === true || value === 1 ? '是' : '否') : String(value);
    list.append(term,description);
  }
}
export class HistoryArchive {
  constructor({request}) {
    this.request = request;
    this.source = document.getElementById('historySource');
    this.entity = document.getElementById('historyEntity');
    this.status = document.getElementById('historyState');
    this.list = document.getElementById('historyList');
    this.detail = document.getElementById('historyDetail');
    this.more = document.getElementById('historyMore');
    this.source.onchange = () => this.selectSource();
    this.entity.onchange = () => this.firstPage();
    this.more.onclick = () => this.loadPage();
    document.getElementById('historyRead').onclick = () => this.open();
    this.view = this.preview = 0;
    this.reset();
  }
  clearRows() {
    this.view++;
    this.preview++;
    this.loading = false;
    this.cursor = null;
    this.more.hidden = true;
    this.more.disabled = true;
    this.list.replaceChildren();
    this.detail.replaceChildren();
    this.detail.hidden = true;
  }
  reset() {
    this.clearRows();
    this.sources = [];
    this.source.replaceChildren();
    this.entity.replaceChildren();
    this.source.disabled = this.entity.disabled = true;
    this.status.textContent = '';
  }
  async open() {
    const previous = this.source.value, entity = this.entity.value;
    this.reset();
    const view = this.view;
    this.status.textContent = '正在读取历史来源…';
    try {
      const health = await this.request({op:'health'});
      if (view !== this.view) return;
      if (health.history_read_api !== true) {
        this.status.textContent = '设备当前未提供历史记录服务。';
        return;
      }
      const result = await this.request({op:'history_sources'});
      if (view !== this.view) return;
      validate(result?.archived === true && Array.isArray(result.sources) && result.sources.length <= 32);
      const unique = new Set();
      for (const entry of result.sources) {
        validate(digest(entry?.source) && !unique.has(entry.source) && Array.isArray(entry.entities) &&
          entry.entities.length > 0 && entry.entities.every(type => Object.hasOwn(types,type)) && new Set(entry.entities).size === entry.entities.length);
        unique.add(entry.source);
      }
      this.sources = result.sources;
      this.source.replaceChildren(...this.sources.map(({source},i) => new Option('历史库 '+(i+1)+' · '+source.slice(0,8),source)));
      this.source.disabled = !this.sources.length;
      if (!this.sources.length) { this.status.textContent = '当前账户没有可读取的历史来源。'; return; }
      if (unique.has(previous)) this.source.value = previous;
      await this.selectSource(this.source.value === previous ? entity : '');
    } catch (error) {
      if (view === this.view) { this.reset(); this.status.textContent = error.message; }
    }
  }
  selectSource(preferred = '') {
    const source = this.sources.find(entry => entry.source === this.source.value);
    this.entity.replaceChildren(...(source?.entities || []).map(type => new Option(types[type],type)));
    this.entity.disabled = !source;
    if (source?.entities.includes(preferred)) this.entity.value = preferred;
    return this.firstPage();
  }
  firstPage() {
    this.clearRows();
    return this.loadPage();
  }
  async loadPage() {
    const view = this.view, source = this.source.value, entity = this.entity.value;
    if (this.loading || !source || !entity || (this.cursor && this.more.hidden)) return;
    const after = this.cursor;
    this.loading = this.more.disabled = true;
    this.status.textContent = '正在读取'+types[entity]+'记录…';
    try {
      const page = await this.request({op:'history_page',source,entity,after,limit:16});
      if (view !== this.view) return;
      validatePage(page,source,entity,after);
      for (const row of page.records) {
        const button = document.createElement('button');
        button.className = 'history-row-button'; button.type = 'button'; button.dataset.historyId = row.id;
        const flags = [row.deleted && '已删除',row.user_state?.favorite && '收藏',row.user_state?.marked_unread && '标记未读'].filter(Boolean);
        button.textContent = [types[entity]+' #'+row.id,...flags].join(' · ');
        button.onclick = () => this.showDetail(row,button);
        this.list.append(button);
      }
      this.cursor = page.cursor;
      this.more.hidden = page.records.length < 16;
      const count = this.list.childElementCount;
      this.status.textContent = count ? '已显示 '+count+' 条记录'+(this.more.hidden?'，已到末尾。':'。') : '此类型暂无历史记录。';
    } catch (error) {
      if (view === this.view) this.failed(error);
    } finally {
      if (view === this.view) { this.loading = false; this.more.disabled = this.more.hidden; }
    }
  }
  failed(error) {
    this.reset();
    this.status.textContent = error.message+'。请刷新来源后重试。';
  }
  async showDetail(row,button) {
    const view = this.view, preview = ++this.preview, source = this.source.value, entity = this.entity.value;
    const current = () => view === this.view && preview === this.preview;
    this.list.querySelector('[aria-current]')?.removeAttribute('aria-current');
    button.setAttribute('aria-current','true');
    this.detail.hidden = false;
    this.detail.textContent = '正在读取详情…';
    try {
      const result = await this.request({op:'history_detail',source,entity,record_id:row.id});
      if (!current()) return;
      validate(result?.archived === true && result.id === row.id && result.entity === entity && typeof result.deleted === 'boolean');
      const title = document.createElement('h3'), list = document.createElement('dl');
      title.textContent = types[entity]+' #'+row.id+(result.deleted?' · 已删除':'');
      addFields(list,result,result.deleted ? {deleted_at:fields.deleted_at} : fields);
      if (!result.deleted && result.user_state) addFields(list,result.user_state,{read:'已读',favorite:'个人收藏',marked_unread:'标记未读'});
      this.detail.replaceChildren(title,list);
      if (!result.deleted && entity === 'contacts') {
        for (const phone of result.phones || []) {
          const numbers = document.createElement('dl'); addFields(numbers,phone,fields); this.detail.append(numbers);
        }
      }
      const back = document.createElement('button');
      back.type = 'button';
      back.className = 'button secondary';
      back.textContent = '返回已选记录';
      back.onclick = () => {
        this.preview++;
        this.detail.hidden = true;
        this.detail.replaceChildren();
        button.focus();
      };
      this.detail.append(back);
      if (matchMedia('(max-width: 760px)').matches) {
        title.tabIndex = -1;
        title.focus({preventScroll:true});
        title.scrollIntoView({block:'nearest'});
      }
    } catch (error) {
      if (current()) this.failed(error);
    }
  }
}
