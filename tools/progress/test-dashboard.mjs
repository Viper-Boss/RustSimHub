// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {calculate,selectModules,estimateDays,dependencyReady,handoffText,publicURL,teamNodes,personAssignments,personHandoffText} from '../../docs/progress/dashboard.mjs';
const data=JSON.parse(readFileSync(new URL('../../docs/progress/progress.json',import.meta.url),'utf8'));
const stats=calculate(data);
assert.equal(stats.original,data.original_milestones.reduce((sum,m)=>sum+m.done_points,0));assert.equal(stats.total,169);assert.equal(stats.parked,9);
assert.equal(stats.done+stats.remaining,169);
assert.ok(stats.hours[0]>0&&stats.hours[1]>=stats.hours[0]);
assert.equal(selectModules(data).length,23);
assert.equal(selectModules(data,{scope:'parked'}).flatMap(row=>row.matches).length,9);
assert.equal(selectModules(data,{query:'FWD-03'}).length,1);
assert.equal(selectModules(data,{query:'FWD-03'})[0].matches[0].id,'FWD-03');
assert.equal(selectModules(data,{query:'不存在的完全随机任务'}).length,0);
assert.equal(selectModules(data,{condition:'done'}).reduce((sum,row)=>sum+row.matches.length,0),stats.done);
const pendingOffline=selectModules(data,{condition:'offline-ready'}).flatMap(row=>row.matches);
const allTasks=data.modules.flatMap(m=>m.tasks);
const sample=JSON.parse(JSON.stringify(data));
for(const m of sample.modules)for(const t of m.tasks){
  delete t.simulation;
  delete t.field;
  if(['FWD-01','FWD-02','FWD-03'].includes(t.id)){
    t.status=t.id==='FWD-01'?'done':'needs_user';
    t.simulation={tested:'virtual sample',pending:'check '+t.id};
  }
}
const simulated=query=>selectModules(sample,{condition:'simulated',query}).flatMap(r=>r.matches.map(t=>t.id));
assert.deepEqual(simulated(''),['FWD-02','FWD-03']);
assert.deepEqual(simulated('check FWD-03'),['FWD-03']);
const field=query=>selectModules(sample,{condition:'field',query}).flatMap(r=>r.matches.map(t=>t.id));
assert.deepEqual(field(''),[]);
sample.modules[0].tasks[0].field={tested:'measured',pending:''};
sample.modules[0].tasks[1].field={tested:'measured',pending:'remaining work'};
assert.deepEqual(field('measured'),['FWD-01','FWD-02']);
assert.deepEqual(field('remaining work'),['FWD-02']);
const completeIds=new Set(allTasks.filter(t=>t.status==='done').map(t=>t.id));
assert.deepEqual(pendingOffline.map(t=>t.id),allTasks.filter(t=>t.offline_delegable&&!['parked','done'].includes(t.status)&&t.dependencies.every(id=>completeIds.has(id))).map(t=>t.id));
assert.equal(stats.offlineReady,pendingOffline.length);
assert.ok(selectModules(data,{condition:'offline'}).flatMap(row=>row.matches).every(t=>t.offline_delegable&&t.status!=='done'));
const map=new Map(data.modules.flatMap(m=>m.tasks).map(t=>[t.id,t]));
for(const id of ['FWD-01','FWD-02'])map.set(id,{...map.get(id),status:'done'});
for(const id of ['FWD-03','FWD-04'])map.set(id,{...map.get(id),status:'todo'});
assert.equal(dependencyReady(map.get('FWD-03'),map),true);assert.equal(dependencyReady(map.get('FWD-04'),map),false);
assert.deepEqual(estimateDays([24,48],12),[2,4]);assert.throws(()=>estimateDays([24,48],0));
assert.equal(publicURL('https://github.com/Viper-Boss/RustSimHub/pull/12'),'https://github.com/Viper-Boss/RustSimHub/pull/12');
assert.equal(publicURL('docs/开发 说明.md'),'https://github.com/Viper-Boss/RustSimHub/blob/main/docs/'+encodeURIComponent('开发 说明.md'));
assert.ok(publicURL('docs/PROGRESS-SCALE.md').startsWith('https://github.com/Viper-Boss/RustSimHub/blob/main/'));
assert.ok(handoffText(data.modules[0]).includes('FWD-22'));
assert.ok(handoffText(data.modules[0]).includes('不要假定你可以操作设备'));
const revised=structuredClone(data),candidate=revised.modules.filter(m=>m.scope!=='parked').flatMap(m=>m.tasks).find(t=>t.status!=='done');
if(candidate){candidate.status='done';assert.equal(calculate(revised).original,stats.original);assert.equal(calculate(revised).done,stats.done+1);assert.ok(calculate(revised).weighted>stats.weighted);}
console.log('Dashboard calculation/filter/dependency/estimate/URL/handoff checks passed.');
// A minimal DOM for Node. All data values must arrive through text nodes.
class TestNode {
  constructor(tag,text=''){
    this.tag=tag;
    this.text=text;
    this.children=[];
    this.dataset={};
    this.style={setProperty:(key,value)=>{this.style[key]=value;}};
  }
  append(...children){
    assert.ok(children.every(child=>child instanceof TestNode));
    this.children.push(...children);
  }
  setAttribute(name,value){this[name]=value;}
  get textContent(){return this.text+this.children.map(child=>child.textContent).join('');}
  get descendants(){return [this,...this.children.flatMap(child=>child.descendants)];}
}
globalThis.Node=TestNode;
globalThis.document={createElement:tag=>new TestNode(tag),createTextNode:text=>new TestNode('#text',text)};
const cards=teamNodes(data.team,data);
const elements=cards.flatMap(card=>card.descendants);
const deliveryFixture=structuredClone(data.team),deliveryMember=deliveryFixture.members[2];
deliveryMember.work.deliveries=[{pr:1,head:'a'.repeat(40),state:'MERGED'},{pr:3,head:'b'.repeat(40),state:'OPEN'},{pr:2,head:'c'.repeat(40),state:'CLOSED'}];
deliveryMember.work.reviews=[];
const deliveryCard=teamNodes(deliveryFixture,data).find(card=>card.id==='person-'+deliveryMember.id);
const deliveries=deliveryCard.descendants.filter(node=>node.tag==='a'&&node.title);
assert.deepEqual(deliveries.map(node=>node.textContent),['PR #3 · 待合并 · 未关联验收','PR #2 · 已关闭 · 未关联验收','PR #1 · 已合并 · 未关联验收']);
assert.equal(deliveries[0].title,'HEAD '+'b'.repeat(40));
assert.equal(deliveries[0].href,'https://github.com/Viper-Boss/RustSimHub/pull/3');
assert.equal(deliveryMember.work.accepted_steps,data.team.members[2].work.accepted_steps);
for(const {login} of data.team.members)if(login)assert.ok(elements.some(node=>node.href==='https://github.com/'+encodeURIComponent(login)));
assert.ok(cards.some(card=>card.textContent.includes('未填报')));
for(const member of data.team.members.filter(m=>m.id!=='lead'))assert.ok(cards.find(card=>card.dataset.personId===member.id).textContent.includes(member.work.accepted_steps+' / '+member.work.assigned_steps));
assert.equal(cards.filter(card=>card.tag==='article').length,5);
const named=structuredClone(data.team);
named.members[1].name='团队 <A> & B';
assert.ok(teamNodes(named)[1].descendants.some(node=>node.tag==='#text'&&node.text.includes(named.members[1].name)));
assert.ok(teamNodes(null)[0].textContent.includes('尚未生成'));
const people=personAssignments(data),lead=people.find(p=>p.member.id==='lead');
const allProjects=people.flatMap(p=>p.projects.map(row=>row.task.id));
assert.equal(allProjects.length,stats.total);assert.equal(new Set(allProjects).size,stats.total);
assert.equal(people.reduce((n,p)=>n+p.remaining,0),stats.remaining);
assert.equal(people.reduce((n,p)=>n+p.completed,0),stats.done);
assert.equal(lead.remaining,stats.remaining-people.filter(p=>p.member.id!=='lead').reduce((n,p)=>n+p.remaining,0));
for(const p of people.filter(p=>p.member.id!=='lead')){
  assert.deepEqual(p.steps.map(s=>s.id),p.member.step_ids);
  assert.deepEqual(p.projects.map(row=>row.task.id).sort(),[...p.member.task_ids].sort());
  for(const step of p.steps)assert.ok(elements.some(node=>node.dataset.stepId===step.id));
}
assert.equal(elements.filter(node=>node.dataset.stepId).length,data.team.members.reduce((n,m)=>n+m.step_ids.length,0));
const filtered=teamNodes(data.team,data,{query:'C-07'});
assert.ok(filtered.some(card=>card.id==='person-member-c'));
assert.ok(!filtered.some(card=>card.id==='person-member-a'));
assert.deepEqual(teamNodes(data.team,data,{query:'nonexistent-person-task-qxyz'}),[]);
const a=people.find(p=>p.member.id==='member-a'),b=people.find(p=>p.member.id==='member-b');assert.equal(a.steps.length,0);assert.equal(a.projects.length,0);assert.ok(!personHandoffText(a).includes('A-30'));assert.ok(personHandoffText(b).includes('A-30'));assert.ok(personHandoffText(b).includes('B-29'));assert.equal(b.steps.length,68);
const annotated=structuredClone(data);
const note=annotated.team.task_plan.members.find(m=>m.steps.length).steps[0];
note.work='进度 < 100% & 待验收';
const annotatedSteps=teamNodes(annotated.team,annotated).flatMap(card=>card.descendants);
assert.ok(annotatedSteps.find(node=>node.dataset.stepId===note.id).descendants.some(node=>node.tag==='#text'&&node.text===note.work));
const duplicate=structuredClone(data);duplicate.team.members[2].task_ids.push(duplicate.team.members[3].task_ids[0]);assert.throws(()=>personAssignments(duplicate));
console.log('Team cards, independent work/code metrics, pending member and DOM text rendering passed.');
console.log('All personal steps, unique project ownership, lead integration boundary, search and private handoff checks passed.');
