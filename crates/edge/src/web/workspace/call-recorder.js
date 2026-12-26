// SPDX-License-Identifier: AGPL-3.0-only
// Call recording in this browser. Nothing starts by itself and nothing is sent
// anywhere. Sound is saved every two seconds, so a lost call, a closed page or
// a full disk keeps everything recorded up to that point.
const DATABASE = 'rustsimhub-recordings-v1';
const SLICE_MS = 2000;
const RESERVE_BYTES = 256 * 1024;
const NEEDED_BYTES = 20 * 1024 * 1024;
const TYPES = ['audio/webm;codecs=opus','audio/mp4;codecs=mp4a.40.2','audio/mp4'];
const RESUME_KEY = 'rsh-recording-playback';

export const RESULTS = {
  recording:{text:'正在录音',tone:'warning'},
  complete:{text:'已完整保存',tone:'success'},
  ended:{text:'通话结束，已保存到最后收到的声音',tone:'success'},
  interrupted:{text:'声音中断，已保存中断前的内容',tone:'warning'},
  closed:{text:'页面关闭时中断，最后约 2 秒可能缺失',tone:'warning'},
  full:{text:'浏览器空间不足，已保存写满前的内容',tone:'warning'},
  failed:{text:'写入失败，已保存失败前的内容',tone:'warning'},
  empty:{text:'没有录到声音',tone:'neutral'}
};
export const clock = seconds => {
  const s = Math.max(0,Math.floor(seconds || 0)), part = n => String(n).padStart(2,'0');
  return (s >= 3600 ? Math.floor(s/3600)+':'+part(Math.floor(s/60)%60) : part(Math.floor(s/60)))+':'+part(s%60);
};
const size = bytes => bytes < 1024*1024 ? Math.ceil(bytes/1024)+' KB' : (bytes/1024/1024).toFixed(1)+' MB';
const isFull = error => error?.name === 'QuotaExceededError' || error?.inner?.name === 'QuotaExceededError';
const lockName = id => 'rustsimhub-recording-'+id;

export class RecordingStore {
  constructor(indexedDB = globalThis.indexedDB) { this.indexedDB = indexedDB; }
  open() {
    return this.ready ||= new Promise((resolve,reject) => {
      const request = this.indexedDB.open(DATABASE,1);
      request.onupgradeneeded = () => {
        request.result.createObjectStore('items',{keyPath:'id'});
        request.result.createObjectStore('chunks');
      };
      request.onerror = () => { this.ready = null; reject(request.error); };
      request.onsuccess = () => {
        request.result.onversionchange = () => { request.result.close(); this.ready = null; };
        resolve(request.result);
      };
    });
  }
  async run(mode,work) {
    const db = await this.open();
    return new Promise((resolve,reject) => {
      const tx = db.transaction(['items','chunks'],mode);
      let value;
      tx.oncomplete = () => resolve(value?.result);
      tx.onabort = tx.onerror = () => reject(tx.error || Error('录音未能写入'));
      value = work(tx.objectStore('items'),tx.objectStore('chunks'));
    });
  }
  items() { return this.run('readonly',items => items.getAll()); }
  put(item) { return this.run('readwrite',items => { items.put(item); }); }
  // The row and its sound change together, so the length shown is what is there.
  append(item,bytes) {
    return this.run('readwrite',(items,chunks) => { chunks.put(bytes,[item.id,item.chunks]); items.put({...item,chunks:item.chunks+1,bytes:item.bytes+bytes.byteLength}); });
  }
  reserve(item) {
    return this.run('readwrite',(items,chunks) => { items.put(item); chunks.put(new ArrayBuffer(RESERVE_BYTES),[item.id,'reserve']); });
  }
  // Giving back the reserve leaves room to write the result on a full disk.
  async finish(item) {
    await this.run('readwrite',(_,chunks) => { chunks.delete([item.id,'reserve']); });
    await this.put(item);
  }
  async sound(item) {
    const parts = await this.run('readonly',(_,chunks) => chunks.getAll(IDBKeyRange.bound([item.id,0],[item.id,Number.MAX_SAFE_INTEGER])));
    return new Blob(parts,{type:item.type});
  }
  remove(id) {
    return this.run('readwrite',(items,chunks) => { items.delete(id); chunks.delete(IDBKeyRange.bound([id],[id,[]])); });
  }
}

export class CallRecorder {
  // link: the AudioLink. device: the signed-in device, or null. call: {id,number}
  // of the connected call. ended: true once the device reports that call over.
  constructor({document,link,device,call,ended,confirm,store = new RecordingStore(),env = globalThis}) {
    Object.assign(this,{link,device,call,ended,confirm,store,env});
    this.$ = id => document.getElementById(id);
    this.document = document;
    this.active = null;
    this.rows = [];
    this.playing = null;
    this.$('recordToggle').addEventListener('click',() => void (this.active ? this.finish('complete') : this.start()));
    this.$('recordingList').addEventListener('click',event => {
      const button = event.target.closest('button[data-recording]');
      if (button) void this.act(button.dataset.action,button.dataset.recording);
    });
    const player = this.$('recordingPlayer');
    for (const name of ['pause','timeupdate','play','ended']) player.addEventListener(name,() => this.remember());
    this.$('recordingClose').addEventListener('click',() => this.closePlayer());
    env.addEventListener?.('beforeunload',event => { if (this.active) event.preventDefault(); });
    this.render();
  }
  say(text) { this.$('recordState').textContent = text; }
  usable() { return this.link.state === 'active' && !!this.link.stream && !!this.link.audio.srcObject; }

  // Called whenever the link changes. Closing for a fault arrives with a reason.
  linkChanged(state,message) {
    if (state === 'closed' && this.active) { this.active.fault = message || '声音中断'; void this.finish('interrupted'); }
    this.render();
  }
  // Called before the link stops its tracks, for a hang-up and for a fault alike.
  linkStopping() { if (this.active) void this.finish('complete'); }

  async start() {
    const device = this.device();
    if (this.active || this.starting || !device) return;
    if (!this.usable()) return this.say('接通并连接声音后才能录音。');
    const type = TYPES.find(value => this.env.MediaRecorder?.isTypeSupported?.(value));
    if (!type || !this.env.navigator.locks) return this.say('此浏览器不支持保存通话录音。');
    if (!this.agreed && !this.confirm('录音只保存在此浏览器。请先告知对方并取得同意，并遵守当地规定。开始录音？')) return;
    this.agreed = true;
    this.starting = true;
    let context;
    try {
      // Created within the click, before anything is awaited.
      context = new this.env.AudioContext();
      const {stream,audio,generation} = this.link, remote = audio.srcObject;
      const room = await this.env.navigator.storage?.estimate?.().catch(() => null);
      if (room?.quota && room.quota-(room.usage || 0) < NEEDED_BYTES) throw Error('浏览器剩余空间不足 20 MB，未开始录音。请先删除旧录音。');
      const call = this.call() || {};
      const item = {id:this.env.crypto.randomUUID(),device,call:call.id || null,number:call.number || '',started:Date.now(),
        type,state:'recording',seconds:0,chunks:0,bytes:0};
      // The lock tells another tab that this row is still being written.
      const release = await new Promise((resolve,reject) => {
        this.env.navigator.locks.request(lockName(item.id),() => new Promise(done => resolve(done))).catch(reject);
      });
      const target = context.createMediaStreamDestination();
      target.channelCount = 1;
      for (const source of [stream,remote]) context.createMediaStreamSource(source).connect(target);
      const recorder = new this.env.MediaRecorder(target.stream,{mimeType:type,audioBitsPerSecond:32_000});
      const active = {item,release,recorder,context,queue:Promise.resolve(),problem:null,began:0};
      try { await this.store.reserve(item); }
      catch (error) { release(); throw Error(isFull(error) ? '浏览器空间不足，未开始录音。' : '浏览器不能保存录音，请检查是否为无痕窗口。'); }
      if (!this.usable() || this.link.generation !== generation || this.device() !== device) {
        await this.store.remove(item.id).catch(() => {});
        release();
        throw Error('通话声音已变化，未开始录音。');
      }
      active.stopped = new Promise(done => { recorder.onstop = done; });
      recorder.onerror = () => { active.problem ||= 'failed'; void this.finish('failed'); };
      recorder.ondataavailable = event => this.save(active,event.data);
      this.active = active;
      active.began = this.env.performance.now();
      recorder.start(SLICE_MS);
      active.timer = this.env.setInterval(() => this.render(),1000);
      await this.load();
    } catch (error) {
      void context?.close().catch(() => {});
      this.say(error?.message || '未能开始录音。');
    } finally { this.starting = false; this.render(); }
  }

  save(active,blob) {
    if (!blob?.size) return;
    const seconds = (this.env.performance.now()-active.began)/1000;
    active.queue = active.queue.then(async () => {
      // Sound after a gap would not play, so nothing is added past a failure.
      if (active.problem) return;
      const bytes = await blob.arrayBuffer();
      try {
        await this.store.append({...active.item,seconds},bytes);
        Object.assign(active.item,{seconds,chunks:active.item.chunks+1,bytes:active.item.bytes+bytes.byteLength});
      } catch (error) {
        active.problem = isFull(error) ? 'full' : 'failed';
        void this.finish(active.problem);
      }
    });
  }

  // One result per recording. A fault reported right after the link stops still
  // replaces the plain result; a storage problem outranks both.
  async finish(result) {
    const active = this.active;
    if (!active) return;
    active.result = active.result && result === 'complete' ? active.result : result;
    if (active.finishing) return;
    active.finishing = true;
    this.render();
    if (active.recorder.state !== 'inactive') active.recorder.stop();
    else active.recorder.onstop?.();
    await active.stopped;
    await active.queue;
    this.env.clearInterval(active.timer);
    void active.context.close().catch(() => {});
    const {item} = active;
    item.state = active.problem || (item.chunks ? active.result : 'empty');
    let stored = true;
    try { await this.store.finish(item); } catch { stored = false; }
    active.release();
    this.active = null;
    this.say(stored ? `录音 ${clock(item.seconds)}，${RESULTS[item.state].text}。` : '录音结果未能写入，刷新页面后会再次核对。');
    await this.load();
    if (stored && item.state === 'interrupted' && item.call) void this.explain(item);
  }
  // The media link normally closes a moment before the call is reported over.
  async explain(item) {
    for (let i = 0; i < 12; i++) {
      await new Promise(done => this.env.setTimeout(done,1000));
      if (this.device() !== item.device) return;
      if (!this.ended(item.call)) continue;
      item.state = 'ended';
      try { await this.store.put(item); } catch { return; }
      if (!this.active) this.say(`录音 ${clock(item.seconds)}，${RESULTS.ended.text}。`);
      return this.load();
    }
  }

  // Rows left as "recording" by a page that is gone are settled here.
  async load() {
    const device = this.device();
    if (!device || !this.store.indexedDB) { this.rows = []; this.closePlayer(false); return this.render(); }
    try {
      let rows = (await this.store.items()).filter(row => row.device === device);
      const held = new Set(((await this.env.navigator.locks?.query())?.held || []).map(lock => lock.name));
      for (const row of rows) {
        if (row.state !== 'recording' || held.has(lockName(row.id))) continue;
        row.state = row.chunks ? 'closed' : 'empty';
        await this.store.finish(row);
      }
      if (this.device() !== device) return;
      this.rows = rows.sort((a,b) => b.started-a.started);
      this.listProblem = '';
      await this.resume();
    } catch { this.listProblem = '无法读取此浏览器中的录音。'; }
    this.render();
  }
  async act(action,id) {
    const row = this.rows.find(item => item.id === id);
    if (!row || row.id === this.active?.item.id) return;
    try {
      if (action === 'play') await this.open(row,0,true);
      if (action === 'save') {
        const url = this.env.URL.createObjectURL(await this.store.sound(row));
        const link = this.document.createElement('a');
        const at = new Date(row.started-new Date(row.started).getTimezoneOffset()*60000).toISOString().slice(0,19).replace(/[T:]/g,'-');
        link.href = url;
        link.download = `通话录音-${at}.${row.type.startsWith('audio/webm') ? 'webm' : 'm4a'}`;
        link.click();
        this.env.setTimeout(() => this.env.URL.revokeObjectURL(url),60_000);
      }
      if (action === 'delete' && this.confirm('删除这段录音？删除后无法恢复。')) {
        if (this.playing?.id === id) this.closePlayer();
        await this.store.remove(id);
        await this.load();
      }
    } catch { this.say('录音操作未完成，请重试。'); }
  }

  async open(row,at,play) {
    const player = this.$('recordingPlayer'), sound = await this.store.sound(row);
    this.closePlayer(false);
    this.playing = {id:row.id,url:this.env.URL.createObjectURL(sound),ready:false};
    const opened = this.playing;
    this.$('recordingCard').open = true; // Keep resumed playback controls visible after a reload.
    this.$('recordingPlayback').hidden = false;
    this.$('recordingTitle').textContent = `${row.number || '号码未知'} · ${new Date(row.started).toLocaleString('zh-CN')}`;
    player.src = opened.url;
    await new Promise((resolve,reject) => {
      player.onerror = () => reject(Error());
      player.onloadedmetadata = resolve;
    });
    if (player.duration === Infinity) {
      // A recording made in pieces has no length in its header. Going past the
      // end makes the browser find it, and with it the seek bar works.
      await new Promise(resolve => {
        const timer = this.env.setTimeout(resolve,5000);
        player.ondurationchange = () => { if (player.duration !== Infinity) { this.env.clearTimeout(timer); resolve(); } };
        player.currentTime = 1e101;
      });
      player.ondurationchange = null;
    }
    if (this.playing !== opened) return;
    player.currentTime = at;
    opened.ready = true;
    this.$('recordingHint').textContent = '';
    if (play) await player.play().catch(() => { this.$('recordingHint').textContent = `已回到 ${clock(at)}，点击播放继续。`; });
    this.render();
  }
  closePlayer(forget = true) {
    const player = this.$('recordingPlayer');
    if (this.playing) this.env.URL.revokeObjectURL(this.playing.url);
    this.playing = null;
    player.onerror = player.onloadedmetadata = player.ondurationchange = null;
    player.pause();
    player.removeAttribute('src');
    player.load();
    this.$('recordingPlayback').hidden = true;
    if (forget) { this.resumed = true; try { this.env.sessionStorage.removeItem(RESUME_KEY); } catch {} }
  }
  remember() {
    const player = this.$('recordingPlayer');
    if (!this.playing?.ready || this.leaving) return;
    try { this.env.sessionStorage.setItem(RESUME_KEY,JSON.stringify({id:this.playing.id,at:player.ended ? 0 : player.currentTime,play:!player.paused && !player.ended})); } catch {}
  }
  // After the whole page was reloaded, go on where the listener was.
  async resume() {
    if (this.resumed || this.playing) return;
    this.resumed = true;
    let saved;
    try { saved = JSON.parse(this.env.sessionStorage.getItem(RESUME_KEY)); } catch { return; }
    const row = this.rows.find(item => item.id === saved?.id);
    if (row && Number.isFinite(saved.at)) await this.open(row,saved.at,saved.play === true).catch(() => this.closePlayer());
  }

  render() {
    const {active} = this, toggle = this.$('recordToggle'), row = active?.item;
    toggle.hidden = !active && !this.usable();
    toggle.disabled = !!active?.finishing || !!this.starting;
    toggle.setAttribute('aria-pressed',String(!!active));
    this.$('recordLabel').textContent = active?.finishing ? '正在保存' : active ? '停止录音' : '开始录音';
    if (active && !active.finishing) this.say(`正在录音 ${clock((this.env.performance.now()-active.began)/1000)}`);
    this.$('recordingCard').hidden = !this.device();
    this.$('recordingEmpty').hidden = !!this.rows.length;
    this.$('recordingEmpty').textContent = this.listProblem || '此浏览器中没有录音。';
    const key = JSON.stringify(this.rows.map(r => [r.id,r.state,r.seconds,r.bytes,r.id === row?.id]));
    if (key === this.drawn) return;
    this.drawn = key;
    this.$('recordingList').replaceChildren(...this.rows.map(item => {
      const make = (tag,text,className) => Object.assign(this.document.createElement(tag),{textContent:text,className:className || ''});
      const line = make('li',''), main = make('div','','recording-main'), actions = make('div','','recording-actions');
      const result = RESULTS[item.state] || RESULTS.failed, live = item.id === row?.id || item.state === 'recording';
      const title = `${item.number || '号码未知'} · ${new Date(item.started).toLocaleString('zh-CN')}`;
      main.append(make('strong',title),make('span',result.text,'pill '+result.tone),make('small',live ? '' : `${clock(item.seconds)} · ${size(item.bytes)}`));
      if (!live) for (const [action,name,style] of [['play','播放','secondary'],['save','下载','secondary'],['delete','删除','secondary danger-text']]) {
        if (!item.chunks && action !== 'delete') continue;
        const button = make('button',name,'button '+style);
        Object.assign(button,{type:'button'});
        Object.assign(button.dataset,{action,recording:item.id});
        button.setAttribute('aria-label',`${name}录音 ${title}`);
        actions.append(button);
      }
      line.append(main,actions);
      return line;
    }));
  }
}
