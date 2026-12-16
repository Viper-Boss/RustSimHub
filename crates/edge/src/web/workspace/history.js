// SPDX-License-Identifier: AGPL-3.0-only
import { clientsInput } from '/clients.js';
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
const temporaryFailure = error => error?.coreCode === 'busy' || [429,503].includes(error?.httpStatus);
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
// A browser cannot enumerate existing grants. Keep the form empty until an
// owner explicitly loads targets, and never infer access from a client's scopes.
class HistoryAccess {
  constructor(request,verify) {
    this.request = request;
    this.verify = verify;
    this.epoch = 0;
    const field = name => document.getElementById('history'+name);
    this.panel = field('Access');
    this.status = field('AccessState');
    this.read = field('Clients');
    this.form = field('Permissions');
    this.target = field('Target');
    this.user = field('User');
    this.all = field('AllUsers');
    this.allRow = field('AllUsersRow');
    this.choices = field('Types');
    this.grant = field('Grant');
    this.revoke = field('Revoke');
    this.read.onclick = () => this.load();
    this.target.onchange = () => this.select();
    this.user.oninput = this.choices.onchange = () => this.update();
    this.all.onchange = () => {
      this.user.value = '';
      this.user.disabled = this.all.checked;
      this.update();
    };
    this.grant.onclick = () => this.submit(false);
    this.revoke.onclick = () => this.submit(true);
  }
  reset(source) {
    this.epoch++;
    this.source = source;
    this.panel.hidden = !source;
    this.panel.open = false;
    this.read.disabled = false;
    this.form.hidden = true;
    this.form.disabled = false;
    this.clients = [];
    this.target.replaceChildren();
    this.select();
  }
  async load() {
    if (!this.source || this.read.disabled) return;
    const epoch = this.epoch;
    this.read.disabled = this.form.hidden = true;
    this.status.textContent = '正在验证所有者身份…';
    try {
      await this.verify();
      if (epoch !== this.epoch) return;
      const clients = clientsInput(await this.request({op:'clients'}));
      if (epoch !== this.epoch) return;
      this.clients = clients.filter(c => c.kind !== 'owner' && c.active && c.generation > 0);
      if (new Set(this.clients.map(c => c.hex)).size !== this.clients.length) throw Error('设备公钥重复，请刷新');
      this.target.replaceChildren(new Option('请选择目标设备',''), ...this.clients.map(c =>
        new Option((c.kind === 'nas' ? 'NAS' : '客户端')+' · '+c.hex.slice(0,8)+'…'+c.hex.slice(-8)+' · 第 '+c.generation+' 代', c.hex)));
      this.select();
      this.form.hidden = !this.clients.length;
      if (this.form.hidden) this.status.textContent = '没有可管理的设备，请先在访问与安全中批准客户端。';
    } catch (error) {
      if (epoch === this.epoch) this.status.textContent = error.message;
    } finally {
      if (epoch === this.epoch) this.read.disabled = false;
    }
  }
  select() {
    this.client = this.clients.find(c => c.hex === this.target.value);
    this.status.textContent = this.user.value = '';
    this.user.disabled = this.all.checked = false;
    this.allRow.hidden = this.client?.kind !== 'nas';
    this.choices.replaceChildren();
    for (const entity of this.source?.entities || []) {
      if (!this.client?.scopes.includes(entity === 'calls' ? 'calls.read' : 'sms.read')) continue;
      const label = document.createElement('label'), box = document.createElement('input');
      label.className = 'check-label';
      box.type = 'checkbox';
      box.value = entity;
      label.append(box,types[entity]);
      this.choices.append(label);
    }
    if (this.client && !this.choices.childElementCount) this.status.textContent = '该设备没有相应的读取权限，只能撤销授权。';
    this.update();
  }
  update() {
    const user = this.user.value;
    const valid = this.all.checked ? this.client?.kind === 'nas' :
      user.trim() && !/\p{Cc}/u.test(user) && new TextEncoder().encode(user).length <= 128;
    this.grant.disabled = !this.client || !valid || !this.choices.querySelector('input:checked');
    this.revoke.disabled = !this.client;
  }
  async submit(revoke) {
    const c = this.client;
    if (!c || this.form.hidden || this.read.disabled || c.hex !== this.target.value) return;
    this.update();
    if (!revoke && this.grant.disabled) return;
    const epoch = this.epoch, source = this.source.source;
    const entities = [...this.choices.querySelectorAll('input:checked')].map(box => box.value);
    const user = this.all.checked ? null : this.user.value;
    const action = revoke ? '撤销此设备在该来源的所有历史权限' :
      '替换此设备的历史授权\n用户范围：'+(user === null ? '全部用户' : '旧用户 ID '+user)+'\n记录：'+entities.map(e => types[e]).join('、');
    if (!confirm(action+'\n来源：'+source+'\n设备公钥：'+c.hex+'\n请核对以上信息后确认。')) return;
    this.form.disabled = this.read.disabled = true;
    this.status.textContent = '正在核对目标设备…';
    let sent = false;
    try {
      const latest = clientsInput(await this.request({op:'clients'})).filter(row => row.hex === c.hex);
      if (epoch !== this.epoch) return;
      if (latest.length !== 1 || !latest[0].active || latest[0].generation !== c.generation ||
          latest[0].kind !== c.kind || latest[0].scopes.join() !== c.scopes.join())
        throw Error('设备授权已变化，未提交。请重新读取设备。');
      sent = true;
      const result = await this.request(revoke ? {op:'revoke_history',source,public_key:c.public_key} :
        {op:'grant_history',source,public_key:c.public_key,expected_generation:c.generation,legacy_user:user,entities});
      if (epoch !== this.epoch) return;
      if (result?.ok !== true || (!revoke && (result.generation !== c.generation || result.explicit_history_delegation !== true)))
        throw Error('设备回执不匹配');
      this.status.textContent = revoke ? '已撤销该设备对此来源的访问权限。' : '已更新该设备的历史授权。';
    } catch (error) {
      if (epoch !== this.epoch) return;
      this.status.textContent = !sent ? error.message : error.coreCode === 'denied' ?
        '设备拒绝了操作，请核对用户 ID 和权限并重新验证身份。' : '授权结果未确认，请在目标设备核对。未自动重试。';
    } finally {
      if (epoch === this.epoch) {
        this.form.hidden = true;
        this.user.value = '';
        this.form.disabled = this.read.disabled = false;
      }
    }
  }
}

export class HistoryArchive {
  constructor({request,verify}) {
    this.access = new HistoryAccess(request,verify);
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
    this.more.textContent = '读取下一页';
    this.more.disabled = true;
    this.list.replaceChildren();
    this.detail.replaceChildren();
    this.detail.hidden = true;
  }
  reset() {
    this.access.reset();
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
    this.access.reset(source);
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
      this.more.textContent = '读取下一页';
      const count = this.list.childElementCount;
      this.status.textContent = count ? '已显示 '+count+' 条记录'+(this.more.hidden?'，已到末尾。':'。') : '此类型暂无历史记录。';
    } catch (error) {
      if (view !== this.view) return;
      if (!temporaryFailure(error)) return this.failed(error);
      this.more.hidden = false;
      this.more.textContent = after ? '重试读取下一页' : '重试读取记录';
      this.status.textContent = '设备暂时无法读取记录，请稍后重试。';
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
      if (!current()) return;
      if (!temporaryFailure(error)) return this.failed(error);
      const retry = document.createElement('button');
      retry.type = 'button';
      retry.className = 'button secondary';
      retry.textContent = '重试读取详情';
      retry.onclick = () => current() && this.showDetail(row,button);
      this.detail.replaceChildren('设备暂时无法读取详情，请稍后重试。',retry);
    }
  }
}
