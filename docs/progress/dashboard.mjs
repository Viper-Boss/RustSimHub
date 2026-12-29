// SPDX-License-Identifier: AGPL-3.0-only
export const REPOSITORY = 'https://github.com/Viper-Boss/RustSimHub';
export const needLabels = {device:'代理实机',user:'用户配合',provider:'获准提供商目标',data_card:'待换流量卡',second_device:'第二设备',server:'测试服务器',remote_peer:'外网对端',sms_authorization:'新短信授权',ble_authorization:'单独BLE授权'};
export const statusLabels = {todo:'待推进',ready:'已就绪',in_progress:'进行中',needs_user:'待用户',needs_data:'待换卡',done:'已完成',parked:'已搁置'};
export const midpoint = task => (task.estimate_hours[0]+task.estimate_hours[1])/2;
export const number = value => Number.isInteger(value) ? String(value) : value.toFixed(1);
export function publicURL(value) {
  const base=REPOSITORY+'/';
  const path=value.startsWith(base)?value.slice(base.length):'blob/main/'+value.split('/').map(encodeURIComponent).join('/');
  const url=new URL(base+path);
  return url.href.startsWith(base) ? base+url.href.slice(base.length) : base;
}

export function calculate(data) {
  const active=data.modules.filter(m=>m.scope!=='parked').flatMap(m=>m.tasks);
  const done=active.filter(t=>t.status==='done'), remaining=active.filter(t=>t.status!=='done');
  const taskMap=new Map(active.map(t=>[t.id,t]));
  const totalWeight=active.reduce((sum,t)=>sum+midpoint(t),0), doneWeight=done.reduce((sum,t)=>sum+midpoint(t),0);
  return {original:data.original_milestones.reduce((sum,m)=>sum+m.done_points,0),total:active.length,done:done.length,remaining:remaining.length,
    parked:data.modules.filter(m=>m.scope==='parked').reduce((sum,m)=>sum+m.tasks.length,0),
    weighted:totalWeight ? doneWeight/totalWeight*100 : 100,
    hours:[0,1].map(i=>remaining.reduce((sum,t)=>sum+t.estimate_hours[i],0)),
    offline:remaining.filter(t=>t.offline_delegable).length,
    offlineReady:remaining.filter(t=>offlineReady(t,taskMap)).length,
    assisted:remaining.filter(t=>t.needs.some(n=>!['device'].includes(n))).length};
}

export function dependencyReady(task, taskMap) {
  return task.dependencies.every(id=>taskMap.get(id)?.status==='done');
}

function offlineReady(task, taskMap) {
  return task.offline_delegable && !['done','parked'].includes(task.status) && dependencyReady(task,taskMap);
}

export function selectModules(data, {query='',scope='all',condition='all'}={}) {
  const taskMap=new Map(data.modules.flatMap(m=>m.tasks).map(t=>[t.id,t]));
  const term=query.trim().toLocaleLowerCase();
  return data.modules.filter(m=>scope==='all' ? m.scope!=='parked' : m.scope===scope).map(m=>{
    const moduleMatches=[m.id,m.title,m.summary,...m.paths].join(' ').toLocaleLowerCase().includes(term);
    const matches=m.tasks.filter(t=>{
      const textMatch=!term||moduleMatches||[t.id,t.title,t.work,t.acceptance,t.field?.tested,t.field?.pending,t.simulation?.tested,t.simulation?.pending].join(' ').toLocaleLowerCase().includes(term);
      const conditionMatch=condition==='all'||(condition==='done'&&t.status==='done')||
        (condition==='field'&&t.field)||
        (condition==='simulated'&&t.simulation&&!['done','parked'].includes(t.status))||
        (condition==='offline-ready'&&offlineReady(t,taskMap))||
        (condition==='offline'&&t.offline_delegable&&t.status!=='done'&&t.status!=='parked')||
        (condition==='assist'&&t.status!=='done'&&t.needs.some(n=>n!=='device'))||
        (condition==='actionable'&&['todo','ready','in_progress'].includes(t.status)&&dependencyReady(t,taskMap)&&t.needs.every(n=>n==='device'));
      return textMatch&&conditionMatch;
    });
    return {module:m,matches};
  }).filter(row=>row.matches.length);
}

export function estimateDays(hours, capacity) {
  if(!Number.isFinite(capacity)||capacity<1||capacity>24) throw new Error('有效工作小时超出范围');
  return hours.map(value=>Math.ceil(value/capacity));
}

export function handoffText(module) {
  return [`RustSimHub / ${module.id} · ${module.title}`,`仓库：${REPOSITORY}`,`范围来源：${publicURL(module.source)}`,`代码：${module.paths.join('、')}`,
    '先读AGENTS.md、HANDOFF顶部和最新进度。仅按任务授权开展工作；不要假定你可以操作设备。真实验收由实机负责人安排，提交时提供SHA、命令、结果及未验证项。',
    ...module.tasks.map(t=>`\n${t.id} [${statusLabels[t.status]}] ${t.title}\n动作：${t.work}\n验收：${t.acceptance}\n预计：${t.estimate_hours.join('–')}有效小时；依赖：${t.dependencies.join('、')||'无'}；条件：${t.needs.map(n=>needLabels[n]).join('、')||'离线可做'}`)].join('\n');
}

export function personAssignments(data, team=data?.team) {
  if(!team?.members?.length)return [];
  const active=(data?.modules||[]).filter(m=>m.scope!=='parked').flatMap(m=>m.tasks.map(task=>({task,module:m})));
  const owners=new Map();
  for(const member of team.members.filter(m=>m.id!=='lead'))for(const id of member.task_ids){
    if(owners.has(id))throw new Error('项目动作有重复离线负责人');
    owners.set(id,member.id);
  }
  return team.members.map(member=>{
    const projects=active.filter(row=>(owners.get(row.task.id)||'lead')===member.id);
    const steps=team.task_plan?.members.find(m=>m.member_id===member.id)?.steps||[];
    return {member,projects,steps,remaining:projects.filter(row=>row.task.status!=='done').length,
      completed:projects.filter(row=>row.task.status==='done').length,delegated:owners.size};
  });
}

const stepLabels={not_accepted:'待交付 / 待审',offline_accepted:'离线已审',accepted:'范围已验收'};
const idQuery=term=>/^[a-z][a-z0-9]*-\d{2}$/.test(term);
const stepMatches=(step,term)=>idQuery(term)?[step.id,...step.task_ids].some(id=>id.toLocaleLowerCase()===term):[step.id,step.title,step.work,step.acceptance,...step.task_ids].join(' ').toLocaleLowerCase().includes(term);
const projectMatches=(row,term)=>idQuery(term)?row.task.id.toLocaleLowerCase()===term:[row.task.id,row.task.title,row.task.work,row.task.acceptance,row.module.title].join(' ').toLocaleLowerCase().includes(term);

export function personHandoffText(person) {
  const m=person.member;
  return [`RustSimHub / ${m.name}`,`任务书：${publicURL(m.handoff)}`,
    m.id==='lead'?'主线保留实际执行、签名、审核集成与最终验收；成员动作不重复计数。':'仅实现任务书明确授权的离线子范围。先交当前小PR，接口/迁移/安全提案先审；不能把离线、合并或CI当实机验收。',
    ...person.steps.map(s=>`\n${s.id} [${stepLabels[s.status]}] ${s.title}\n${s.work}${s.acceptance?'\n验收/主线保留：'+s.acceptance:''}\n来源：${publicURL(s.source)}#L${s.line}`),
    '\n涉及的项目动作（仍按全局验收闭环）：',
    ...person.projects.filter(row=>row.task.status!=='done').map(({task:t})=>`${t.id} [${statusLabels[t.status]}] ${t.title}\n动作：${t.work}\n验收：${t.acceptance}`)].join('\n');
}

// Snapshot fields are text, never markup. Only the renderer chooses tags,
// classes, and the destination repository for evidence links.
function element(tag, className, ...children) {
  const node=document.createElement(tag);
  if(className)node.className=className;
  for(const child of children){
    if(child==null)continue;
    if(child instanceof Node)node.append(child);
    else node.append(document.createTextNode(String(child)));
  }
  return node;
}
const div=(className,...children)=>element('div',className,...children);
const span=(text,className)=>element('span',className,text);
const strong=text=>element('strong','',text);
const paragraph=(text,className)=>element('p',className,text);
function button(action,id,...children) {
  const node=element('button','',...children);
  node.type='button';
  node.dataset[action]=id;
  return node;
}
function safeHref(url) {
  const value = String(url ?? '').trim();
  if (/^#[A-Za-z0-9_-]+$/.test(value)) return value;
  try {
    const parsed = new URL(value);
    if (parsed.protocol === 'https:' || parsed.protocol === 'http:') return parsed.href;
  } catch {}
  return '#';
}
function link(url,label,className) {
  const node=element('a',className,label);
  node.href=safeHref(url);
  node.target='_blank';
  node.rel='noopener';
  return node;
}
function details(className,open,summary,...children) {
  const node=element('details',className,summary,...children);
  node.open=Boolean(open);
  return node;
}
function bar(className,percent,variable='width') {
  const fill=element('i');
  const amount=Number.isFinite(percent)?Math.min(100,Math.max(0,percent)):0;
  fill.style.setProperty(variable,amount+'%');
  return div(className,fill);
}

function personTasks(person,data,query) {
  const {member:m,steps,projects}=person,term=query.trim().toLocaleLowerCase();
  const personMatch=term&&[m.name,m.login,m.role].join(' ').toLocaleLowerCase().includes(term);
  const visibleSteps=steps.filter(s=>!term||personMatch||stepMatches(s,term));
  const visibleProjects=projects.filter(row=>!term||personMatch||projectMatches(row,term));
  if(term&&!visibleSteps.length&&!visibleProjects.length)return null;
  const group=(items,key)=>{const result=new Map();for(const item of items){const k=key(item);if(!result.has(k))result.set(k,[]);result.get(k).push(item);}return [...result];};
  const batches=group(visibleSteps,s=>s.batch);
  const current=batches.find(([_,rows])=>rows.some(s=>s.status==='not_accepted'))?.[0];
  const batch=(name,label,className,open,list)=>{
    const node=details(className,open,element('summary','',span(name),element('small','',label)),list);
    node.dataset.personBatch='';
    return node;
  };
  function step(s) {
    const summary=element('summary','',element('code','',s.id),span(s.title),element('b','',stepLabels[s.status]));
    const body=div('person-step-body',paragraph(s.work));
    if(s.acceptance)body.append(element('h5','','包级验收与主线保留'),paragraph(s.acceptance));
    if(s.task_ids.length)body.append(paragraph('涉及项目动作：'+s.task_ids.join('、'),'person-scope'));
    body.append(link(publicURL(s.source)+'#L'+encodeURIComponent(s.line),'核对任务书原文 ↗'));
    const node=details(s.status==='not_accepted'?'person-step':'person-step reviewed',false,summary,body);
    node.dataset.stepId=s.id;
    return node;
  }
  const taskMap=new Map((data?.modules||[]).flatMap(module=>module.tasks).map(t=>[t.id,t]));
  const projectList=rows=>div('person-project-list',...rows.map(({task:t})=>{
    const state=t.status==='todo'&&!dependencyReady(t,taskMap)?'前置待完成':statusLabels[t.status];
    const node=button('teamTask',t.id,element('code','',t.id),span(t.title),element('small','',state));
    node.className='person-project';
    return node;
  }));
  const pending=visibleProjects.filter(row=>row.task.status!=='done'),archived=visibleProjects.filter(row=>row.task.status==='done');
  const modules=group(pending,row=>row.module.title);
  const focus=modules.find(([_,rows])=>rows.some(row=>row.task.id===data?.focus?.task_id))?.[0]||modules[0]?.[0];
  const lead=m.id==='lead';
  const projectBatches=div('person-batches',...modules.map(([name,rows])=>
    batch(name,rows.length+' 个动作','person-batch project-batch',term||lead&&name===focus,projectList(rows))));
  const expand=button('personExpand',m.id,'显示全部任务');
  expand.setAttribute('aria-expanded','false');
  const tasks=div('person-tasks',div('person-tasks-head',element('h4','',lead?'主线执行清单':'个人交付清单'),
    div('',expand,button('personCopy',m.id,'复制个人清单'))));
  if(lead){
    tasks.append(element('p','person-boundary','主线专属执行 ',strong(person.remaining),
      ' 项；另有 '+person.delegated+' 项成员动作需要主线审核/集成，见其个人列表，不重复计数。'),projectBatches);
  }else{
    tasks.append(element('p','person-boundary',strong(steps.length),' 个个人交付步骤 · 涉及 ',strong(projects.length),
      ' 个项目动作。步骤已审和项目闭环分别记录；未验收不等于未开工。'));
    if(steps.length)tasks.append(div('person-batches',...batches.map(([name,rows])=>
      batch(name,rows.filter(s=>s.status!=='not_accepted').length+' / '+rows.length+' 已审','person-batch',
        term||name===current,div('person-step-list',...rows.map(step))))));
    else tasks.append(paragraph(projects.length?'详细步骤数据待生成，请先查看任务书。':'当前没有分配任务；历史提交和验收记录保留。'));
    tasks.append(details('person-projects',term&&pending.length,
      element('summary','','涉及的项目动作 · '+pending.length+'项未闭环'),
      paragraph('本人只做任务书划定的离线子范围；下列为全局动作原验收，真实环境仍由主线安排。','person-boundary'),projectBatches));
  }
  if(archived.length)tasks.append(details('person-archive',term,element('summary','','已闭环项目归档 · '+archived.length+'项'),
    paragraph('归档入口不用于推定代码作者或贡献比例。','person-boundary'),projectList(archived)));
  return tasks;
}

export function teamNodes(team, data=null, {query=''}={}) {
  if(!team?.members?.length)return [paragraph('团队统计尚未生成；不显示推测数值。')];
  const count=value=>Number.isSafeInteger(value)&&value>=0?value:0;
  const number=value=>count(value).toLocaleString('zh-CN');
  const total=count(team.totals.product), labels={assigned:'已分配',in_progress:'任务进行中',submitted:'已提交 · 待审核'};
  const people=personAssignments(data,team);
  return team.members.map((m,index)=>{
    const tasks=personTasks(people[index],data,query);
    if(!tasks)return null;
    const s=m.stats,w=m.work,product=count(s.current_lines.product),pct=total?product/total*100:0;
    const accepted=count(w.accepted_steps),assigned=count(w.assigned_steps);
    const github=m.login?link('https://github.com/'+encodeURIComponent(m.login),m.name+' ↗'):m.name;
    const work=index===0?'历史主线 + 持续集成 / 设备 / 审核':'已审 '+accepted+' / '+assigned+' 个分配步骤';
    const prRows=[...w.deliveries].sort((a,b)=>b.pr-a.pr).map(p=>{
      const review=w.reviews.find(r=>r.pr===p.pr);
      const state=review?({needs_re_review:'HEAD变化 · 需复审',needs_changes:'需修改',offline_accepted:'离线范围通过',accepted:'范围已验收'}[review.state]||'待审核'):'未关联验收';
      const delivery={OPEN:'待合并',MERGED:'已合并',CLOSED:'已关闭'}[p.state]||'状态待核对';
      const node=link(REPOSITORY+'/pull/'+count(p.pr),'PR #'+count(p.pr)+' · '+delivery+' · '+state);
      node.title='HEAD '+p.head;
      return node;
    });
    const avatar=span(m.id==='lead'?'V':m.id.slice('member-'.length).toUpperCase(),'team-avatar');
    avatar.setAttribute('aria-hidden','true');
    const estimate=m.estimate_hours?m.estimate_hours.map(number).join('–')+'小时':m.id==='lead'?'主线持续推进':assigned?'未填报':'当前无分配';
    const actual=w.self_reported_hours===null?'未填报':w.self_reported_hours+'小时（自报）';
    const share=bar('team-share',Number(pct.toFixed(3)));
    share.setAttribute('aria-label','当前产品代码归属比例');
    const stat=(label,value)=>div('',element('dt','',label),element('dd','',value));
    const contribution=details('team-contribution',false,element('summary','','代码贡献与PR记录'),
      div('team-code',strong(number(product)),span('主线产品非空行'),element('small','','当前产品代码归属 '+pct.toFixed(1)+'%')),
      share,element('dl','team-numbers',
        stat('独立测试行',number(s.current_lines.tests)),
        stat('工具 / 配置行',number(count(s.current_lines.tooling)+count(s.current_lines.firmware))),
        stat('主线提交（含文档）',number(s.commits)),
        stat('累计增 / 删（含空行）','+'+number(s.added)+' / −'+number(s.deleted))),
      div('team-prs',...(prRows.length?prRows:[span('尚无本仓库PR交付')])),paragraph(m.access,'team-access'));
    const profile=div('team-profile',div('team-person',avatar,div('',element('h3','',github),span(m.role))),
      element('b','team-state',labels[m.state]||'状态待核对'),
      div('team-work',strong(work),paragraph(m.package),bar('team-work-track',assigned?accepted/assigned*100:0),
        span('计划：'+estimate+' · 实耗：'+actual)),
      link(publicURL(m.handoff),'任务书与交付要求 ↗','team-task'),contribution);
    const card=element('article','team-card team-tone-'+index,profile,tasks);
    card.id='person-'+m.id;
    card.dataset.personId=m.id;
    return card;
  }).filter(Boolean);
}

function initialize() {
  let data=JSON.parse(document.getElementById('progress-data').textContent);
  let scope='all', shown=[], selectedModule=null, selectedFocus=null;
  const byId=id=>document.getElementById(id);
  const dialog=byId('module-dialog');
  function renderPeople(){
    const cards=teamNodes(data.team,data,{query:byId('team-search')?.value||''});
    byId('team-grid').replaceChildren(...(cards.length?cards:[paragraph('没有匹配的人员或任务，请换一个关键词。','person-empty')]));
    byId('team-jumps')?.replaceChildren(...(data.team?.members||[]).map(m=>{
      const jump=element('a','',m.name);
      jump.href='#person-'+encodeURIComponent(m.id);
      jump.dataset.personJump=m.id;
      return jump;
    }));
    if(byId('team-result'))byId('team-result').textContent=`${byId('team-grid').querySelectorAll('[data-person-id]').length}位成员 · 任务内容来自任务书，审核状态来自对应HEAD记录`;
  }
  const safeStorage={get(key){try{return localStorage.getItem(key);}catch{return null;}},set(key,value){try{localStorage.setItem(key,value);}catch{}}};
  let paused=safeStorage.get('rsh-progress-motion')==='paused';
  const motionMedia=window.matchMedia('(prefers-reduced-motion: reduce)');
  const date=value=>new Date(value).toLocaleString('zh-CN',{year:'numeric',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',hour12:false});
  function toast(message) {const node=byId('toast');node.textContent=message;node.hidden=false;clearTimeout(toast.timer);toast.timer=setTimeout(()=>{node.hidden=true;},4500);}
  function motion() {document.documentElement.classList.toggle('motion-paused',paused);byId('motion-toggle').setAttribute('aria-pressed',String(paused));byId('motion-toggle').title=paused?'恢复装饰动画':'暂停装饰动画';}
  motion();
  byId('motion-toggle').addEventListener('click',()=>{paused=!paused;safeStorage.set('rsh-progress-motion',paused?'paused':'running');motion();});
  const savedCapacity=Number(safeStorage.get('rsh-progress-capacity'));
  if([4,8,12,16,24].includes(savedCapacity))byId('capacity').value=String(savedCapacity);
  function renderEstimate() {const value=calculate(data),capacity=Number(byId('capacity').value),days=estimateDays(value.hours,capacity);byId('hours-range').textContent=value.hours.map(number).join('–');byId('days-range').textContent=`按${capacity}小时/日约${days[0]}–${days[1]}天 · 等待另计`;}
  byId('capacity').addEventListener('change',()=>{safeStorage.set('rsh-progress-capacity',byId('capacity').value);renderEstimate();});
  function renderSummary() {
    const value=calculate(data);
    byId('overall-value').textContent=number(value.original);byId('overall-gauge').style.setProperty('--progress',value.original+'%');
    byId('overall-visual').setAttribute('aria-label',`原计划进度${number(value.original)}%，目标100%`);
    byId('original-caption').textContent=`已有${number(value.original)}点；新增扩展独立跟踪`;
    byId('milestone-title').textContent=`${number(value.original)}%的来处，每一项都保留边界。`;
    document.querySelector('meta[name="description"]').content=`RustSimHub公开开发进度：原计划${number(value.original)}%，完整剩余动作、验收证据、依赖和预计工时。`;
    byId('original-remaining').textContent=number(100-value.original);byId('original-bar').style.width=value.original+'%';
    byId('sprint-percent').textContent=value.weighted.toFixed(1);byId('sprint-bar').style.width=value.weighted+'%';
    byId('done-fraction').textContent=`${value.done} / ${value.total} 已完成`;byId('remaining-count').textContent=value.remaining;byId('parked-count').textContent=`另${value.parked}项搁置`;
    byId('module-count').textContent=`${data.modules.filter(m=>m.scope!=='parked').length}个模块 · 离线项 ${value.offline} · 其中 ${value.offlineReady} 项前置已完成`;
    byId('snapshot-time').textContent='更新于 '+date(data.updated_at);byId('baseline-label').textContent=data.baseline_version;
    byId('focus-id').textContent=data.focus.task_id;byId('focus-title').textContent=data.focus.title;byId('focus-description').textContent=data.focus.description;
    byId('focus-flags').replaceChildren(span(data.focus.state,'tag mint'),span('凭实际证据推进','tag'));
    byId('facts').replaceChildren(...data.facts.map(f=>div('fact',strong(f.value),span(f.label),element('small','',f.detail))));
    byId('milestones').replaceChildren(...data.original_milestones.map(m=>div('milestone',
      div('milestone-top',span(m.id),element('strong','',number(m.done_points),span('/'+m.weight))),
      bar('milestone-bar',m.done_points/m.weight*100,'--amount'),div('milestone-name',m.label),
      div('milestone-percent',number(m.weight-m.done_points)+'点待验收'))));
    byId('constraints').replaceChildren(...data.constraints.map(value=>element('li','',value)));
    byId('estimate-note').textContent=data.estimate.method+' '+data.estimate.confidence+'。';
    byId('activity-list').replaceChildren(...[...data.activity].reverse().slice(0,12).map(item=>{
      const time=element('time','',date(item.at));
      time.dateTime=item.at;
      return element('li','activity-item',time,strong(item.title),paragraph(item.detail));
    }));
    byId('footer-status').textContent=`${value.total}个当前动作 · ${data.modules.length}个模块 · 仓库快照，非设备实时遥测`;
    if(byId('team-grid')){
      renderPeople();
      byId('team-source').textContent=data.team?`Git统计截面 ${data.team.source_revision.slice(0,12)} · ${date(data.team.generated_at)} · 产品 / 测试 / 工具分别计数；未映射产品作者 ${number(data.team.unmapped.current_lines.product)}行`:'团队统计待生成';
    }
    renderEstimate();renderRoute();renderModules();
  }
  function renderRoute() {
    const phases=[['usable','01 / FUNCTION FIRST','把常用功能先交付','转发、独立首配、日常电话/短信、网络与NAS接入。'],['extensions','02 / REACH FURTHER','补齐远程与应急入口','NKNGuard、TURN、使用统计和BLE；保持独立授权与开关。'],['release','03 / PROVE THE SYSTEM','走完真正的发行验收','失败恢复、最终镜像、灯光、安全、长测与第二台复验。']];
    byId('route-grid').replaceChildren(...phases.map(([phase,code,title,description])=>{
      const tasks=data.modules.filter(m=>m.phase===phase).flatMap(m=>m.tasks),remaining=tasks.filter(t=>t.status!=='done');
      const hours=[0,1].map(i=>remaining.reduce((s,t)=>s+t.estimate_hours[i],0));
      return element('article','route-card',div('route-number',span(code),span('↗')),element('h3','',title),paragraph(description),
        div('route-meta',span(tasks.length+'个动作'),span('·'),span((tasks.length-remaining.length)+'个完成'),
          span('·'),span('余'+hours.map(number).join('–')+'h')));
    }));
  }
  function renderModules() {
    shown=selectModules(data,{scope,query:byId('search').value,condition:byId('task-filter').value});
    const count=shown.reduce((sum,row)=>sum+row.matches.length,0);
    byId('result-count').textContent=`${shown.length}个模块 · ${count}个匹配动作`;
    byId('empty-state').hidden=shown.length!==0;
    byId('module-grid').replaceChildren(...shown.map(({module:m,matches})=>{
      const done=m.tasks.filter(t=>t.status==='done').length,remaining=m.tasks.filter(t=>t.status!=='done');
      const hours=[0,1].map(i=>remaining.reduce((sum,t)=>sum+t.estimate_hours[i],0));
      const current=m.tasks.some(t=>t.id===data.focus.task_id),assisted=remaining.filter(t=>t.needs.some(n=>n!=='device')).length;
      const badge={original:'原计划收尾',extension:'新增扩展',parked:'搁置 / 按需'}[m.scope];
      const label=matches.length===m.tasks.length?m.tasks.length:matches.length+'项匹配 / 共'+m.tasks.length;
      const hint=m.scope==='parked'?'不计当前冲刺分母':assisted?'后续'+assisted+'项需外部配合':'可继续离线 / 实机推进';
      return element('article','module-card'+(current?' current':'')+(m.scope==='parked'?' parked':''),
        div('module-head',span(m.id+(current?' / NEXT':''),'module-code'),span(badge,'module-badge')),
        element('h3','',m.title),paragraph(m.summary),
        div('module-numbers',element('span','',strong(m.tasks.length),' 个动作 ',span('/ '+done+'完成','done-text')),
          span(hours.map(number).join('–')+' h','eta')),
        bar('module-progress',done/m.tasks.length*100,'--amount'),
        div('module-foot',span(hint),button('module',m.id,'展开'+label+'个动作 ↗')));
    }));
  }
  function openModule(key, focus=null) {
    selectedModule=data.modules.find(m=>m.id===key);if(!selectedModule)return;
    selectedFocus=focus;
    const m=selectedModule,taskMap=new Map(data.modules.flatMap(x=>x.tasks).map(t=>[t.id,t]));
    const owners=new Map(personAssignments(data).flatMap(p=>p.projects.map(row=>[row.task.id,p.member])));
    const selection=shown.find(row=>row.module.id===key),filtered=(byId('search').value.trim()||byId('task-filter').value!=='all')&&!focus;
    const tasks=filtered&&selection?selection.matches:m.tasks;
    byId('dialog-code').textContent=`${m.id} / ${m.scope==='original'?'原计划收尾':m.scope==='extension'?'新增扩展':'搁置 / 按需'}`;
    byId('dialog-title').textContent=m.title;byId('dialog-summary').textContent=m.summary;
    const done=m.tasks.filter(t=>t.status==='done').length;
    byId('dialog-stat').replaceChildren(span(done+' / '+m.tasks.length+'个完成','tag mint'),
      span(filtered?'当前显示'+tasks.length+'个匹配动作':'按每个动作的验收条件更新','tag'));
    byId('dialog-paths').textContent=m.paths.join('\n');byId('dialog-source').href=publicURL(m.source);
    byId('task-list').replaceChildren(...tasks.map(t=>{
      const dependencyText=t.dependencies.length?t.dependencies.map(id=>`${id} ${taskMap.get(id)?.status==='done'?'✓':'待完成'}`).join('、'):'无跨动作硬依赖';
      const needs=t.needs.length?t.needs.map(n=>needLabels[n]||n).join('、'):'可由代理离线推进';
      const state=t.status==='todo'&&!dependencyReady(t,taskMap)?'前置待完成':statusLabels[t.status];
      const owner=owners.get(t.id),ownership=owner?.id==='lead'?(t.status==='done'?'主线项目归档；不据此推定代码作者。':'主线执行；真实环境、签名与最终验收按前置安排。'):owner?`${owner.name}负责任务书明确的离线子范围；主线审核、集成并安排实际环境验收。`:'搁置或按需范围，未分配执行。';
      const row=(label,text)=>div('task-row',element('b','',label),paragraph(text));
      const body=div('task-body',row('分工',ownership),row('动作',t.work),row('验收',t.acceptance),
        t.simulation?row('模拟已测',t.simulation.tested):null,
        t.field?row('本轮实机',t.field.tested):null,
        (t.field||t.simulation)&&t.status!=='done'?row('还需验收',(t.field||t.simulation).pending):null,
        row('前置',dependencyText),row('条件',needs),
        div('task-extra',span('动作原估时'+t.estimate_hours.map(number).join('–')+'有效小时','tag lavender'),
          t.passive_wait_hours?span('另有'+t.passive_wait_hours+'小时观测','tag gold'):null,
          span(t.offline_delegable?'含离线实现范围':'含实机 / 外部验收条件','tag'),
          t.actual_hours!==null?span('实耗'+number(t.actual_hours)+'h','tag mint'):null));
      if(t.evidence.length){
        const links=element('p');
        t.evidence.forEach((e,i)=>{
          if(i)links.append(element('br'));
          links.append(link(publicURL(e),e.split('/').pop()+' ↗','task-link'));
        });
        body.append(div('task-row',element('b','','证据'),links));
      }
      const summary=element('summary','',span(t.id,'task-index'),span(t.title,'task-title'),span(state,'task-status'));
      const item=details('task'+(t.status==='done'?' done':'')+(focus===t.id?' focused':''),focus===t.id,summary,body);
      item.id='task-'+t.id;
      return item;
    }));
    if(!dialog.open)dialog.showModal();document.body.style.overflow='hidden';
    if(focus)requestAnimationFrame(()=>byId('task-'+focus)?.scrollIntoView({block:'center',behavior:paused||motionMedia.matches?'auto':'smooth'}));
    else dialog.scrollTop=0;
  }
  byId('module-grid').addEventListener('click',event=>{const target=event.target.closest('[data-module]');if(target)openModule(target.dataset.module);});
  byId('team-search')?.addEventListener('input',renderPeople);
  byId('team-jumps')?.addEventListener('click',event=>{
    const link=event.target.closest('[data-person-jump]');if(!link)return;
    event.preventDefault();if(byId('team-search').value){byId('team-search').value='';renderPeople();}
    byId('person-'+link.dataset.personJump)?.scrollIntoView({block:'start',behavior:paused||motionMedia.matches?'auto':'smooth'});
  });
  byId('team-grid')?.addEventListener('click',async event=>{
    const task=event.target.closest('[data-team-task]');
    if(task){const module=data.modules.find(m=>m.tasks.some(t=>t.id===task.dataset.teamTask));if(module)openModule(module.id,task.dataset.teamTask);return;}
    const expand=event.target.closest('[data-person-expand]');
    if(expand){const card=expand.closest('[data-person-id]'),open=expand.getAttribute('aria-expanded')!=='true';card.querySelectorAll('[data-person-batch],.person-projects').forEach(node=>{node.open=open;});expand.setAttribute('aria-expanded',String(open));expand.textContent=open?'收起任务分组':'显示全部任务';return;}
    const copy=event.target.closest('[data-person-copy]');
    if(copy){const person=personAssignments(data).find(p=>p.member.id===copy.dataset.personCopy);if(!person)return;try{await navigator.clipboard.writeText(personHandoffText(person));toast('已复制本人步骤、项目动作和验收边界。');}catch{toast('当前环境不能写剪贴板，请展开任务或查看任务书。');}}
  });
  const openFocus=()=>{const module=data.modules.find(m=>m.tasks.some(t=>t.id===data.focus.task_id));if(module)openModule(module.id,data.focus.task_id);};
  byId('focus-open').addEventListener('click',openFocus);byId('focus-detail').addEventListener('click',openFocus);
  byId('dialog-close').addEventListener('click',()=>dialog.close());dialog.addEventListener('close',()=>{document.body.style.overflow='';selectedModule=null;selectedFocus=null;});
  dialog.addEventListener('click',event=>{if(event.target===dialog){const rect=dialog.getBoundingClientRect();if(event.clientX<rect.left||event.clientX>rect.right||event.clientY<rect.top||event.clientY>rect.bottom)dialog.close();}});
  byId('copy-handoff').addEventListener('click',async()=>{if(!selectedModule)return;try{await navigator.clipboard.writeText(handoffText(selectedModule));toast('已复制完整模块说明，可交给Claude离线接手。');}catch{toast('当前环境不能写剪贴板，可下载完整Markdown清单。');}});
  document.querySelectorAll('[data-scope]').forEach(button=>button.addEventListener('click',()=>{scope=button.dataset.scope;document.querySelectorAll('[data-scope]').forEach(x=>{x.classList.toggle('selected',x===button);x.setAttribute('aria-pressed',String(x===button));});renderModules();}));
  byId('search').addEventListener('input',renderModules);byId('task-filter').addEventListener('change',renderModules);
  document.addEventListener('keydown',event=>{if(event.key==='/'&&!dialog.open&&!['INPUT','TEXTAREA','SELECT'].includes(document.activeElement.tagName)){event.preventDefault();byId('search').focus();}});
  byId('export-json').addEventListener('click',()=>{const blob=new Blob([JSON.stringify(data,null,2)+'\n'],{type:'application/json;charset=utf-8'}),url=URL.createObjectURL(blob),anchor=document.createElement('a');anchor.href=url;anchor.download='RustSimHub-remaining-'+data.updated_at.slice(0,10)+'.json';anchor.click();setTimeout(()=>URL.revokeObjectURL(url),1000);});
  byId('refresh-data').addEventListener('click',async()=>{
    if(location.protocol==='file:'){toast('这是可离线阅读的单文件快照；请打开GitHub Pages读取更新。');return;}
    const button=byId('refresh-data');button.disabled=true;button.textContent='读取中…';
    try{const response=await fetch(new URL('progress.json',location.href),{cache:'no-store',credentials:'omit'});if(!response.ok)throw new Error('snapshot unavailable');const next=await response.json();if(next.schema!==1||next.project?.repository!==REPOSITORY||!Array.isArray(next.modules))throw new Error('snapshot shape');calculate(next);data=next;renderSummary();toast('已读取仓库最新公开快照。');}
    catch{toast('暂时未能读取更新，保留当前快照和进度。');}
    finally{button.disabled=false;button.textContent='读取最新进度 ↻';}
  });
  renderSummary();
}

if(typeof document!=='undefined')initialize();
