// SPDX-License-Identifier: AGPL-3.0-only
// Health checks, notices, trends and the diagnostic report. The device sends
// fixed codes and numbers; every sentence shown here comes from this file.
import { failureHints } from '/forwarding.js';

const LEVELS = ['critical','warning','unknown','info','ok'];
const LEVEL_NAMES = {critical:'故障',warning:'需留意',unknown:'未读到',info:'提示',ok:'正常'};
export const AREAS = {device:'设备',network:'网络',delivery:'投递'};
const SERVICES = {
  network_manager:'网络管理服务',modem_manager:'调制解调器服务',network_agent:'流量与网络监测服务',
  web:'网页服务',status_light:'指示灯服务'
};
const integer = value => Number.isSafeInteger(value) ? value : null;
const number = value => typeof value === 'number' && Number.isFinite(value) ? value : null;
const minutes = seconds => seconds < 60 ? '不到 1 分钟' : seconds < 7200 ? Math.round(seconds/60)+' 分钟' : Math.round(seconds/3600)+' 小时';

// text: what is wrong. advice: what the owner can do. manual: the step changes
// something, so it is only ever described and never run from here.
const step = (text,advice,href,manual=false) => ({text,advice,href,manual});
const RULES = {
  boot_order:{name:'启动与分区',critical:()=>step('共享存储或启动依赖异常','暂停升级，先核实应用分区与挂载顺序。','settings',true),
    degraded:()=>step('核心服务尚未全部就绪','待启动完成后复查，持续异常时请导出诊断报告。','processes')},
  emmc:{name:'存储健康',critical:v=>step('存储存在风险 · I/O 错误 '+v+' 次','暂停写入和升级，优先备份现有配置。','settings',true),
    warning:()=>step('存储空间或介质指标预警','检查可用空间与寿命指标，未知读数不能用于推断剩余寿命。','hardware')},
  shutdown:{name:'上次关机',slow:v=>step('停止服务用时 '+v+' 秒','请对照上次关机记录排查耗时，勿直接缩短超时。','processes'),
    incomplete:v=>step('未确认完整关机 · 已观察 '+v+' 秒','关机记录不完整，检查供电和服务退出情况。','hardware')},
  self_heal:{name:'自动恢复',waiting:()=>step('等待再次确认','短时异常暂不操作。','hardware'),
    service:()=>step('已尝试恢复服务','请等待下一轮采样确认结果。','processes'),
    network:()=>step('已尝试恢复网络','请检查连接是否恢复。','network'),
    blocked:()=>step('恢复受到保护条件限制','检查业务和升级状态，待空闲后复查。','hardware'),
    backoff:v=>step('已尝试 '+v+' 次，暂停重试','避免重复干扰，请检查服务和网络。','processes')},

  cpu:{name:'处理器',high:v=>step(`最近 10 分钟平均占用 ${v}%`,'到进程管理查看占用高的程序。持续不降时可重启设备。','processes',true)},
  memory:{name:'运行内存',high:v=>step(`已用 ${v}%`,'到进程管理查看内存占用。持续不降时可重启设备。','processes',true)},
  temperature:{name:'设备温度',high:v=>step(`当前 ${v} °C`,'把设备移到通风处，避开热源和密闭空间。','hardware',true)},
  power:{name:'疑似高耗电',hot_load:v=>step(`连续 5 次采样温度达到 75 °C 或以上，CPU 平均占用 ${v}%`,'此提示根据温度和负载判断，未测量实际功耗。检查散热，若没有通话、升级或其他任务，请查看进程占用。','processes',true)},
  system_storage:{name:'系统盘',high:v=>step(`已用 ${v}%`,'系统盘由固件管理，请不要手动删除系统文件。更新前先导出诊断报告。','settings')},
  data_storage:{name:'数据分区',high:v=>step(`已用 ${v}%`,'删除不再需要的短信和通话记录。旧安装包由更新程序清理。','messages',true)},
  clock:{name:'设备时间',unsynced:()=>step('尚未完成校时','连接可上网的网络并等待几分钟。校时前不会发送保号提醒。','network')},
  sampling:{name:'性能采样',stale:v=>step(`最近一次采样在 ${minutes(v)}前`,'刷新后仍未恢复时，可重启设备。','hardware',true),
    starting:()=>step('刚启动，还没有采样','等待一分钟后刷新。','hardware')},
  service:{name:'服务进程',stopped:()=>step('进程没有运行','系统会尝试自动拉起。几分钟后仍未恢复时，可重启设备。','processes',true),
    restarting:v=>step(`最近一小时重启了 ${v} 次`,'导出诊断报告留存，再决定是否重启设备。','processes',true)},
  sim:{name:'SIM 卡',absent:()=>step('没有识别到 SIM 卡','断电后重新插好 SIM 卡。','sim',true),
    locked:()=>step('SIM 卡需要 PIN','到 SIM 页面输入 PIN。剩余次数不多时先向运营商核对。','sim',true),
    observing:()=>step('正在确认 SIM 卡','等待几秒后刷新。','sim'),
    unavailable:()=>step('读不到 SIM 状态','等待调制解调器就绪。持续几分钟时可重启设备。','sim',true)},
  wifi:{name:'Wi-Fi',disconnected:()=>step('没有连接 Wi-Fi','只用 USB 时可以忽略。需要远程接入或转发时，请连接网络。','network',true)},
  network_monitor:{name:'网络监测',stale:()=>step('监测数据已过期或服务未启动','此时流量计量和驻网状态不可信。几分钟后仍未恢复时，可重启设备。','network',true)},
  registration:{name:'驻网',searching:()=>step('正在搜索网络','检查信号和天线位置。','sim'),
    denied:()=>step('运营商拒绝注册','核对 SIM 是否停机、欠费或已注销。','sim',true),
    unregistered:()=>step('没有注册到网络','检查信号和套餐状态。','sim',true),
    sms_only:()=>step('网络只提供短信','此时不能通话。请向运营商核对套餐或 VoLTE。','sim',true),
    roaming:()=>step('正在漫游','漫游数据默认关闭，通话和短信按运营商资费计算。','sim')},
  metering:{name:'流量计量',clock_pending:()=>step('等待设备校时','校时后会自动补记。已开启限额时，普通移动数据先保持阻断。','network'),
    uncertain:()=>step('计量曾中断，统计可能偏少','核对运营商账单后，在流量设置中确认。确认前，已开启的限额会保持阻断。','network',true),
    limit_reached:()=>step('本周期已到限额，普通移动数据已阻断','等待下个周期，或在流量设置中调整限额。','network',true)},
  forwarding:{name:'转发服务',unconfigured:()=>step('还没有配置转发','需要时到短信转发页添加通道。','forwarding',true),
    off:()=>step('转发已关闭','需要时到短信转发页开启。','forwarding',true),
    stopped:()=>step('已开启但没有运行','到短信转发页核对状态，再手动恢复。','forwarding',true),
    recovering:v=>step(`没有运行，已自动恢复 ${v} 次`,'等待自动恢复，或到短信转发页手动恢复。','forwarding',true)},
  backlog:{name:'待发队列',waiting:v=>step(`最早一条已等待 ${minutes(v)}`,'先核对设备网络，再核对通道配置。','forwarding')}
};
const UNREAD = step('没有读到这项数据','刷新后重试。没有读数不代表正常。',null);

function checkedRow(row) {
  if (!row || typeof row !== 'object' || !Object.hasOwn(AREAS,row.area) || !LEVELS.includes(row.level) || !Object.hasOwn(RULES,row.id)) return null;
  const rule = RULES[row.id], reason = typeof row.reason === 'string' ? row.reason : '';
  const service = Object.hasOwn(SERVICES,row.service) ? row.service : null;
  if (row.id === 'service' && !service) return null;
  const value = number(row.value);
  const known = reason !== 'name' && Object.hasOwn(rule,reason);
  const detail = row.level === 'ok' ? {text:'正常',advice:'',href:null,manual:false}
    : known && (value !== null || rule[reason].length === 0) ? rule[reason](value) : UNREAD;
  return {id:row.id,area:row.area,level:row.level,reason:known || row.level==='ok' ? reason : 'unread',value,service,
    name:service ? SERVICES[service] : rule.name,...detail};
}

const NOTICE_KINDS = ['delivery','missed_call','prepaid'];
const NETWORK_FAILURES = ['connect','tls','deadline'];
function checkedNotice(row) {
  const line = integer(row?.line), value = integer(row?.value);
  if (!NOTICE_KINDS.includes(row?.kind) || line === null || typeof row.reason !== 'string') return null;
  const base = {kind:row.kind,line,value,reason:row.reason,at:integer(row.at),
    key:[row.kind,line,row.reason,typeof row.reference === 'string' ? row.reference.slice(0,32) : '',integer(row.at) ?? value ?? ''].join(':')};
  if (row.kind === 'delivery') {
    if (!['failed','unknown'].includes(row.reason) || !(value > 0)) return null;
    const failure = typeof row.failure === 'string' && Object.hasOwn(failureHints,row.failure) ? row.failure : null;
    const hint = failure ? failureHints[failure] : '到转发记录查看，并核对接收端。';
    return {...base,area:'delivery',level:'warning',failure,href:'forwarding',manual:true,
      title:row.reason === 'failed' ? `${value} 条转发失败` : `${value} 条转发结果不确定`,
      advice:row.reason === 'failed' ? hint : hint+' 接收端可能已收到，不会自动重发。',
      cause:failure ? (NETWORK_FAILURES.includes(failure) ? 'network' : 'channel') : 'unknown'};
  }
  if (row.kind === 'missed_call') return value > 0 ?
    {...base,area:null,level:'info',href:'phone',manual:false,title:`${value} 个未接来电`,advice:'到电话页查看后，指示灯会随之更新。'} : null;
  const prepaid = {
    expired:['保号期限已到','请尽快发起一次计费的通话或短信，或核对套餐。'],
    due:[`保号还剩 ${value} 天`,'请在到期前完成一次计费的通话或短信。'],
    reminder_failed:['保号提醒没有送达','请核对提醒使用的转发通道。'],
    confirm_billing:['有一次活动等待确认计费','到系统设置确认后，才会重新计算期限。']
  };
  if (!Object.hasOwn(prepaid,row.reason) || (row.reason === 'due' && value === null)) return null;
  // The reminder time changes every day; one deadline is one notice.
  return {...base,key:['prepaid',line,row.reason,String(row.reference ?? '').slice(0,10)].join(':'),
    area:null,level:row.reason === 'due' ? 'info' : 'warning',href:'settings',manual:true,title:prepaid[row.reason][0],advice:prepaid[row.reason][1]};
}

const order = (a,b) => LEVELS.indexOf(a.level)-LEVELS.indexOf(b.level);
const SOURCES = {delivery:'投递记录',missed_call:'未接来电',prepaid:'保号状态'};

// Mirror the bounded fields in Core's resilience projection. Ignore service
// names and any unrecognized payload, even when building local downloads.
const bounded = (n,max) => Number.isSafeInteger(n) && n>=0 && n<=max ? n : null;
const lifeBand = n => !n ? '未知' : n===11 ? '已超估计寿命' : (n-1)*10+'–'+n*10+'%';
const statuses = {
  boot:{ok:['正常','ok'],degraded:['部分未就绪','warning'],critical:['启动异常','critical']},
  storage:{ok:['正常','ok'],warning:['需留意','warning'],critical:['存在风险','critical']},
  last_shutdown:{normal:['正常','ok'],slow:['用时过长','warning'],incomplete:['记录不完整','warning']},
  recovery:{idle:['待命','ok'],blocked:['暂不可用','info'],waiting:['等待复查','info'],
    backoff:['暂停重试','warning'],service:['已尝试恢复服务','info'],network:['已尝试恢复网络','info']}
};

function checkedSystem(h) {
  if (h?.schema !== 1 || bounded(h.age_seconds,150) === null) return null;
  const system = {age_seconds:h.age_seconds,read_only:typeof h.read_only === 'boolean' ? h.read_only : null};
  for (const [key,choices] of Object.entries(statuses)) {
    system[key] = typeof h[key] === 'string' && Object.hasOwn(choices,h[key]) ? h[key] : 'unknown';
  }
  for (const [key,max] of Object.entries({life_time_a:11,life_time_b:11,pre_eol:3,free_mb:4294967295,
    write_mb:2**52,io_errors:4294967295,shutdown_seconds:604800,attempts:3})) system[key] = bounded(h[key],max);
  if (system.read_only || system.io_errors > 0 || system.pre_eol === 3 ||
      system.life_time_a === 11 || system.life_time_b === 11) system.storage = 'critical';
  else if (system.storage !== 'critical' && (system.pre_eol === 2 || system.life_time_a >= 9 || system.life_time_b >= 9)) system.storage = 'warning';
  else if (system.storage === 'ok' && !system.pre_eol && !system.life_time_a && !system.life_time_b) system.storage = 'unknown';
  return system;
}

const replacementStatus = h => ['未知','正常','预警','紧急'][h.pre_eol] || '未知';
const shutdownTime = h => h.last_shutdown === 'unknown' || h.shutdown_seconds === null ? '未记录时长'
  : (h.last_shutdown === 'incomplete' ? '已观察 ' : '用时 ')+h.shutdown_seconds+' 秒';


// Only format bounded numbers. Never render raw device log text.
function radioFacts(report) {
  if (report?.schema !== 1 || integer(report.age_seconds) === null || report.age_seconds > 150 || report.age_seconds < 0) return [];
  const facts = [];
  for (const [key,title] of [['radio_boot','本次启动'],['previous_radio_boot','上次启动']]) {
    const r = report[key];
    if (!r) continue;
    const reasons = {watchdog:'看门狗',intentional:'固件主动复位',fatal:'内部故障'};
    const valid = n => Number.isSafeInteger(n) && n >= 0 && n <= 315360000;
    const steps = [[r.wifi,'Wi-Fi 关联'],[r.modem,'调制解调器启动']].filter(([n])=>valid(n)).sort((a,b)=>a[0]-b[0])
      .map(([n,label])=>'+'+n+' 秒 '+label);
    if (valid(r.resets) && r.resets > 0 && valid(r.last) && Object.hasOwn(reasons,r.reason)) {
      steps.push('复位 '+r.resets+' 次，最近 +'+r.last+' 秒 · '+reasons[r.reason],
        valid(r.recovery) ? r.recovery+' 秒后处理器重新启动' : '未观察到处理器恢复');
    } else if (r.resets === 0) steps.push('日志中未见复位');
    if (steps.length) facts.push({title,steps});
  }
  return facts;
}

function storageFacts(h) {
  if (!h) return '';
  const writes = h.write_mb === null ? '' : ' · 本次开机写入 '+h.write_mb+' MiB';
  const stop = h.last_shutdown === 'unknown' ? '' : ' · 上次关机'+shutdownTime(h);
  return 'eMMC 估计耗用 A / B '+lifeBand(h.life_time_a)+' / '+lifeBand(h.life_time_b)+' · 预寿命状态 '+replacementStatus(h)+writes+stop;
}

export function systemSummary(health) {
  const h = health?.system;
  if (!h) return null;
  const detail = {
    boot:health.uptime === null ? '运行时长未知' : '已运行 '+(health.uptime < 3600 ? minutes(health.uptime)
      : Math.floor(health.uptime/3600)+' 小时 '+Math.floor(health.uptime/60)%60+' 分钟'),
    storage:h.read_only ? '分区处于只读状态' : h.io_errors ? 'I/O 错误 '+h.io_errors+' 次'
      : !h.free_mb && h.storage === 'unknown' ? '未获取完整指标'
      : h.free_mb === null ? '空间未知' : '固件区可用 '+h.free_mb+' MiB',
    last_shutdown:shutdownTime(h),
    recovery:h.attempts === null ? '次数未知' : '已尝试 '+h.attempts+' 次'
  };
  return Object.fromEntries(Object.entries(statuses).map(([key,choices]) => {
    const [label,tone] = choices[h[key]] ?? ['未知','unknown'];
    return [key,{label,tone,detail:detail[key]}];
  }));
}

// Surface the local check ledger separately from the NAS link score.
function scoreDetails(checks,report) {
  const observed = checks.filter(item => ['ok','critical','warning'].includes(item.level));
  if (!observed.length) return null;
  const loss = observed.filter(item => item.level !== 'ok').map(item => ({name:item.name,points:item.level==='critical'?25:10}));
  if (report?.schema===1 && bounded(report.age_seconds,150)!==null &&
    bounded(report.radio_boot?.resets,315360000)>0) loss.push({name:'本次启动调制解调器复位',points:15});
  const score = Math.max(0,100-loss.reduce((sum,item)=>sum+item.points,0));
  return {score,count:observed.length,loss};
}

function scoreText(detail) {
  if (!detail) return '';
  const deductions = detail.loss.map(item => item.name+' −'+item.points);
  return ['本机健康分 '+detail.score+' / 100','已观测 '+detail.count+' 项',...deductions].join(' · ');
}

export function localScore(checks,report) {
  return scoreText(scoreDetails(checks,report));
}

export function checkedHealth(value) {
  if (value?.schema !== 1 || !Array.isArray(value.checks) || !Array.isArray(value.notices)) return null;
  const checks = value.checks.slice(0,64).map(checkedRow).filter(Boolean).sort(order);
  if (!checks.length) return null;
  const system = checkedSystem(value.system_health);
  const rating = scoreDetails(checks,value.system_health);
  return {
    sampledAt:value.clock_valid === true ? bounded(value.sampled_at,253402300799) : null,
    uptime:bounded(value.uptime_seconds,Number.MAX_SAFE_INTEGER),line:integer(value.line),release:integer(value.firmware_epoch),
    sampleAge:integer(value.last_sample_age_seconds),checks,system,storageFacts:storageFacts(system),
    radioFacts:radioFacts(value.system_health),rating,score:scoreText(rating),
    notices:value.notices.slice(0,64).map(checkedNotice).filter(Boolean),
    unavailable:Array.isArray(value.notices_unavailable) ? value.notices_unavailable.filter(id=>Object.hasOwn(SOURCES,id)) : [],
    trend:checkedTrend(value.trend)
  };
}

/** One list for the bell: device faults, then everything tied to a line. */
export function allNotices(health) {
  const faults = health.checks.filter(row => ['critical','warning'].includes(row.level)).map(row => ({
    key:['check',row.id,row.service ?? '',row.reason].join(':'),kind:'device',area:row.area,line:null,level:row.level,at:null,
    title:`${row.name}：${row.text}`,advice:row.advice,href:row.href,manual:row.manual
  }));
  return [...faults,...health.notices];
}

export function diagnose(health) {
  return Object.keys(AREAS).map(area => {
    const rows = health.checks.filter(row => row.area === area);
    const deliveries = health.notices.filter(row => row.area === area);
    const issues = [...rows.filter(row => row.level !== 'ok'),...deliveries].sort(order);
    const faults = issues.filter(row => ['critical','warning'].includes(row.level));
    const unread = !rows.length || rows.some(row => row.level === 'unknown') || (area === 'delivery' && health.unavailable.includes('delivery'));
    const state = faults.some(row => row.level === 'critical') ? 'critical' : faults.length ? 'warning' : unread ? 'unknown' : 'ok';
    let conclusion = {critical:'发现故障',warning:'有需要留意的情况',unknown:'部分数据没有读到，不能确认正常',ok:'未发现问题'}[state];
    if (area === 'delivery' && deliveries.length) {
      const causes = new Set(deliveries.map(row => row.cause));
      conclusion = causes.has('network') ? '投递失败，记录的原因指向网络连接'
        : causes.has('channel') ? '投递失败，记录的原因指向通道配置或接收端' : '有投递未成功，设备没有记录原因';
      if (rows.some(row => row.id === 'forwarding' && row.level === 'critical')) conclusion = '转发服务没有运行，且有投递未成功';
    }
    return {area,state,conclusion,issues,unread};
  });
}

/** Codes, counts and times only. Nothing typed by a person or a network can enter. */
export function healthReport(health, now = new Date()) {
  return {
    format:'rustsimhub-diagnosis',version:1,created_at:now.toISOString(),
    device_time:health.sampledAt === null ? null : new Date(health.sampledAt*1000).toISOString(),
    uptime_seconds:health.uptime,firmware_epoch:health.release,system_health:health.system,
    areas:diagnose(health).map(({area,state,conclusion,unread}) => ({area,state,conclusion,incomplete:unread})),
    checks:health.checks.map(({area,id,service,level,reason,value}) => ({area,id,...(service ? {service} : {}),level,reason,...(value === null ? {} : {value})})),
    notices:health.notices.map(({kind,reason,value,line,failure}) => ({kind,reason,count_or_days:value,
      line:line === health.line ? 'current' : 'earlier',...(failure ? {failure} : {})})),
    unavailable:health.unavailable,
    manual_actions:[...new Set([...health.checks.filter(row=>row.level !== 'ok'),...health.notices].filter(row=>row.manual).map(row=>row.advice))],
    redaction:'不含号码、短信正文、SIM 与硬件标识、地址、网络名称和凭据'
  };
}

const FIELDS = ['cpu_percent','memory_percent','temperature_c','system_storage_percent','data_storage_percent',
  'wifi_rx_bytes_per_second','wifi_tx_bytes_per_second','mobile_rx_bytes_per_second','mobile_tx_bytes_per_second'];
export function checkedTrend(value) {
  const span = bounded(value?.window_seconds,86400);
  if (!(span > 0) || !Array.isArray(value.points) || !Array.isArray(value.gaps) || !Array.isArray(value.fields)) return null;
  const columns = FIELDS.map(name => value.fields.indexOf(name));
  const metric = (v,i) => {
    if (number(v) === null) return null;
    if (i === 2) return v >= -40 && v <= 180 ? v : null;
    return v >= 0 && v <= (i < 5 ? 100 : Number.MAX_SAFE_INTEGER) ? v : null;
  };
  const points = value.points.slice(0,400).map(row => {
    const age = Array.isArray(row) ? integer(row[0]) : null;
    if (age === null || age < 0 || age > span) return null;
    return {age,values:columns.map((at,i) => at < 0 ? null : metric(row[at+1],i))};
  }).filter(Boolean).sort((a,b) => b.age-a.age);
  const gaps = value.gaps.filter(row => Array.isArray(row) && bounded(row[0],span) !== null && bounded(row[1],span) !== null && row[0] > row[1])
    .slice(0,64).map(([from,to]) => [from,to]);
  return {span,points,gaps,point:bounded(value.point_seconds,span) || 60,samples:bounded(value.samples,86401) ?? points.length,
    peaks:columns.map((at,i) => at < 0 || !Array.isArray(value.peaks) ? null : metric(value.peaks[at],i))};
}

// Fixed columns, numeric cells only. A gap has both boundaries and never
// becomes a row of zeroes, even if the system clock is unavailable.
export function trendCsv(health) {
  const trend = health?.trend;
  if (!trend?.points.length) return null;
  const stamp = age => health.sampledAt === null ? '' : new Date((health.sampledAt-age)*1000).toISOString();
  const header = ['kind','utc','age_seconds','end_age_seconds','point_seconds',...FIELDS];
  const rows = trend.points.map(({age,values}) => [
    'sample',stamp(age),age,'',trend.point,...values.map(v=>number(v) ?? '')
  ]);
  for (const [from,to] of trend.gaps) rows.push(['gap',stamp(from),from,to,'',...FIELDS.map(()=> '')]);
  rows.sort((a,b) => b[2]-a[2]);
  return [header,...rows].map(row => row.join(',')).join('\r\n')+'\r\n';
}

const rate = value => value === null ? '—' : value < 1000 ? Math.round(value)+' B/s' : value < 1e6 ? (value/1e3).toFixed(1)+' KB/s' : (value/1e6).toFixed(1)+' MB/s';
const percent = value => value === null ? '—' : value.toFixed(value < 10 ? 1 : 0)+'%';
const degrees = value => value === null ? '—' : value.toFixed(1)+' °C';
export const CHARTS = [
  {title:'处理器占用',series:[[0,'']],format:percent,max:100},
  {title:'内存占用',series:[[1,'']],format:percent,max:100},
  {title:'设备温度',series:[[2,'']],format:degrees,max:100},
  {title:'存储占用',series:[[3,'系统盘'],[4,'数据分区']],format:percent,max:100},
  {title:'Wi-Fi 流量',series:[[5,'接收'],[6,'发送']],format:rate},
  {title:'移动数据流量',series:[[7,'接收'],[8,'发送']],format:rate}
];

/** SVG path of one series. It breaks at missing values and unmeasured time. */
export function trendPath(trend, column, max, width = 600, height = 120) {
  let path = '', previous = null;
  for (const point of trend.points) {
    const value = point.values[column];
    if (value === null) { previous = null; continue; }
    const x = ((1-point.age/trend.span)*width).toFixed(1);
    const y = (height-Math.min(Math.max(value/max,0),1)*height).toFixed(1);
    const split = previous === null || trend.gaps.some(([from,to]) => from <= previous && to >= point.age);
    // A lone reading is drawn as a dot by the round line cap.
    path += split ? `M${x} ${y}L${x} ${y}` : `L${x} ${y}`;
    previous = point.age;
  }
  return path;
}

export class DeviceHealth {
  constructor({document,read,current,copy,download,exportCsv,toast,active,storage}) {
    Object.assign(this,{document,read,current,copy,download,exportCsv,toast,active,storage});
    this.window = 60; this.at = 0; this.epoch = 0; this.health = null; this.job = null; this.cursor = null;
    const $ = this.$ = id => document.getElementById(id);
    for (const button of $('healthWindows').querySelectorAll('button')) {
      button.addEventListener('click',() => {
        const next = Number(button.dataset.healthWindow);
        if (!this.current() || ![60,360,1440].includes(next)) return;
        this.window = next;
        this.cursor = null;
        if (this.health) this.health.trend = null;
        this.renderTrend();
        void this.refresh(true);
      });
    }
    $('healthRefresh').addEventListener('click',() => {
      if (this.current() && !this.job) void this.refresh(true);
    });
    $('healthExport').addEventListener('click',() => {
      if (!this.current() || this.active() !== 'hardware' || this.job ||
          this.health?.trend?.span !== this.window*60) return;
      const csv = trendCsv(this.health);
      if (csv) this.exportCsv(csv,'rustsimhub-trend-'+this.window+'min.csv');
    });
    $('healthCursor').addEventListener('input',event => this.move(Number(event.target.value)));
    $('healthTableBox').addEventListener('toggle',() => this.renderTable());
    $('diagnoseRun').addEventListener('click',() => void this.diagnose());
    $('diagnoseCopy').addEventListener('click',() => void this.copy(this.report(),'诊断报告已复制'));
    $('diagnoseDownload').addEventListener('click',() => this.download(this.report(),'rustsimhub-diagnosis.json'));
    $('markRead').addEventListener('click',() => { this.see(this.notices()); this.renderNotices(); });
    this.reset();
  }
  node(tag, className, text) {
    const node = this.document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }
  reset() {
    this.epoch++; this.health = null; this.job = null; this.at = 0; this.cursor = null; this.failure = '';
    this.diagnosis = null;
    this.render();
    this.renderDiagnosis();
  }
  /** Called with every status round; it decides itself whether a read is due. */
  poll() {
    const wait = this.active() === 'hardware' ? 60000 : 300000;
    if (!this.job && Date.now()-this.at >= wait) void this.refresh();
  }
  async refresh(force = false) {
    if (this.job && !force) return this.job;
    const epoch = ++this.epoch;
    const trend = this.active() === 'hardware';
    const range = this.window;
    this.$('healthRefresh').disabled = this.$('healthExport').disabled = true;
    const live = () => epoch === this.epoch && this.current();
    const job = Promise.resolve().then(async () => {
      try {
        if (!live()) return false;
        const value = await this.read({op:'device_health',...(trend ? {window_minutes:range} : {})},live);
        if (!live()) return false;
        const health = checkedHealth(value);
        if (!health) throw Error('设备返回的检查结果无法识别');
        // Relative times are tied to their original snapshot. An old chart
        // cannot be rebased on a new clock, nor shown under a different range.
        if (!trend || health.trend?.span !== range*60) health.trend = null;
        this.health = health; this.failure = '';
        return true;
      } catch (error) {
        if (!live()) return false;
        // Old readings must not pass for current ones.
        this.health = null;
        this.failure = error?.coreCode === 'denied' || error?.httpStatus === 403 ? '需要所有者账户才能查看'
          : error?.coreCode === 'invalid_request' ? '设备软件版本暂不支持，请更新后重试' : '没有读到检查结果，请刷新重试';
        return false;
      } finally {
        if (epoch === this.epoch) { this.at = Date.now(); this.job = null; if (this.current()) this.render(); }
      }
    });
    this.job = job;
    return job;
  }
  clock(age) {
    if (this.health?.sampledAt == null) return minutes(age)+'前';
    const day = this.window > 360;
    return new Date((this.health.sampledAt-age)*1000).toLocaleString('zh-CN',{...(day ? {month:'numeric',day:'numeric'} : {}),hour:'2-digit',minute:'2-digit',hour12:false});
  }
  render() { this.renderHealth(); this.renderTrend(); this.renderNotices(); }
  issue(row, title = row.name) {
    const node = this.node('li','health-row');
    node.dataset.level = row.level;
    const body = this.node('div'), head = this.node('div','health-row-head');
    head.append(this.node('strong','',title),this.node('span','health-level',LEVEL_NAMES[row.level]));
    body.append(head);
    if (row.text) body.append(this.node('p','',row.text));
    if (row.advice) {
      const advice = this.node('small','',row.advice);
      if (row.manual) advice.append(this.node('em','','需手动操作'));
      body.append(advice);
    }
    node.append(body);
    if (row.href) { const link = this.node('a','text-link','查看'); link.href = '#'+row.href; link.setAttribute('aria-label','查看'+title); node.append(link); }
    return node;
  }
  renderHealth() {
    const {$,health} = this;
    const rows = health?.checks ?? [], bad = rows.filter(row => row.level !== 'ok'), good = rows.filter(row => row.level === 'ok');
    const faults = bad.filter(row => ['critical','warning'].includes(row.level)).length;
    const pill = $('deviceHealthState');
    const summary = systemSummary(health);
    const complete = !!summary && !health?.rating?.loss.length && Object.values(summary).every(item => ['ok','info'].includes(item.tone)) &&
      !bad.some(row => row.level !== 'info');
    pill.textContent = !health ? '待读取' : faults ? `${faults} 项需处理` : complete ? '正常' : '部分未确认';
    pill.classList.toggle('success',complete);
    pill.classList.toggle('neutral',!complete);
    pill.dataset.fault = faults ? 'true' : 'false';
    $('healthRefresh').disabled = !this.current() || !!this.job;
    $('deviceHealthTime').textContent = !health ? this.failure || '登录后读取'
      : health.sampledAt === null ? '设备尚未校时' : '检查于 '+new Date(health.sampledAt*1000).toLocaleString('zh-CN',{hour12:false});
    const signals = $('healthSignals');
    signals.hidden = !summary;
    for (const node of signals.querySelectorAll('[data-signal]')) {
      const signal = summary?.[node.dataset.signal];
      node.dataset.tone = signal?.tone ?? 'unknown';
      node.querySelector('strong').textContent = signal?.label ?? '';
      node.querySelector('small').textContent = signal?.detail ?? '';
    }
    const storage = $('healthStorageBox'), h = health?.system;
    storage.hidden = !h;
    if (!h) storage.open = false;
    $('healthStorageData').replaceChildren(...(h ? [
      ['耗用区间 A',lifeBand(h.life_time_a)],['耗用区间 B',lifeBand(h.life_time_b)],
      ['寿命预警',replacementStatus(h)],['本次开机写入',h.write_mb === null ? '未知' : h.write_mb+' MiB'],
      ['I/O 错误',h.io_errors === null ? '未知' : h.io_errors+' 次'],
      ['报告时间',h.age_seconds+' 秒前']
    ] : []).map(([name,value]) => {
      const field = this.node('div');
      field.append(this.node('dt','',name),this.node('dd','',value));
      return field;
    }));

    const score = $('deviceHealthScore'), rating = health?.rating;
    score.hidden = !rating;
    if (!rating) score.open = false;
    $('healthRating').textContent = rating ? String(rating.score) : '';
    $('healthRatingNote').textContent = rating ? '已观测 '+rating.count+' 项' : '';
    $('healthRatingAction').textContent = rating?.loss.length ? '扣分明细' : '评分说明';
    $('healthRatingRows').replaceChildren(...(rating?.loss || []).map(({name,points}) => {
      const item = this.node('li');
      item.append(this.node('span','',name),this.node('strong','','−'+points));
      return item;
    }));
    const evidence = $('radioEvidence');
    if (evidence) {
      evidence.hidden = !health?.radioFacts?.length;
      evidence.replaceChildren(...(health?.radioFacts || []).map(({title,steps}) => {
        const item = this.node('div','');
        item.append(this.node('strong','',title), ...steps.map(text => this.node('span','',text)));
        return item;
      }));
    }
    $('deviceHealthRows').replaceChildren(...bad.map(row => this.issue(row)));
    const overview = good.length ? good.length+' 项检查正常' : '';
    $('deviceHealthOk').textContent = [overview,health && !summary ? '系统健康报告缺失或已过期，暂时无法确认闪存和启动状态。' : ''].filter(Boolean).join(' · ');
  }
  renderTrend() {
    const {$} = this, trend = this.health?.trend ?? null;
    $('healthExport').disabled = !trend?.points.length || !!this.job || !this.current() || !this.exportCsv;
    $('healthSampleCount').textContent = trend ? trend.samples+' 次采样 · '+trend.points.length+' 个图表点' : '';
    for (const button of $('healthWindows').querySelectorAll('button')) button.setAttribute('aria-pressed',String(Number(button.dataset.healthWindow) === this.window));
    const cursor = $('healthCursor');
    cursor.disabled = !trend?.points.length;
    cursor.max = String(Math.max((trend?.points.length ?? 1)-1,0));
    this.lines = [];
    if (!trend) {
      $('healthCharts').replaceChildren();
      $('healthTrendState').textContent = this.failure || (this.health ? '暂无匹配的趋势数据' : '打开本页后读取');
      $('healthGaps').textContent = '';
      this.renderTable();
      return;
    }
    if (this.cursor === null || this.cursor >= trend.points.length) this.cursor = trend.points.length-1;
    cursor.value = String(this.cursor);
    $('healthCharts').replaceChildren(...CHARTS.map(chart => this.chart(chart,trend)));
    const listed = trend.gaps.slice(-6).map(([from,to]) => this.clock(from)+' 至 '+(to ? this.clock(to) : '现在'));
    $('healthGaps').textContent = trend.gaps.length ? `缺测 ${trend.gaps.length} 段${trend.gaps.length > 6 ? '，最近 6 段' : ''}：${listed.join('；')}` : '所选范围内没有缺测';
    this.move(this.cursor);
    this.renderTable();
  }
  chart(chart, trend) {
    const svg = name => this.document.createElementNS('http://www.w3.org/2000/svg',name);
    const figure = this.node('figure','health-chart'), head = this.node('figcaption');
    const top = chart.max ?? Math.max(1000,...chart.series.map(([column]) => trend.peaks[column] ?? 0));
    const readings = this.node('span','health-readings');
    const values = chart.series.map(([column,label],index) => {
      const item = this.node('span'), value = this.node('b');
      if (label) { const key = this.node('i'); key.dataset.series = String(index+1); item.append(key,label+' '); }
      item.append(value); readings.append(item);
      return {column,value};
    });
    head.append(this.node('strong','',chart.title),readings);
    const empty = chart.series.every(([column]) => trend.points.every(point => point.values[column] === null));
    const plot = this.node('div','health-plot'), graph = svg('svg');
    graph.setAttribute('viewBox','0 0 600 120'); graph.setAttribute('preserveAspectRatio','none'); graph.setAttribute('role','img');
    graph.setAttribute('aria-label',empty ? `${chart.title}，没有读数` : `${chart.title}，最高 `+chart.series.map(([column,label]) => label+chart.format(trend.peaks[column])).join('，'));
    for (const y of [0,60,120]) { const line = svg('path'); line.setAttribute('class','health-grid'); line.setAttribute('d',`M0 ${y}H600`); graph.append(line); }
    for (const [from,to] of trend.gaps) {
      const area = svg('rect');
      area.setAttribute('class','health-gap'); area.setAttribute('x',((1-from/trend.span)*600).toFixed(1)); area.setAttribute('y','0');
      area.setAttribute('width',((from-to)/trend.span*600).toFixed(1)); area.setAttribute('height','120'); graph.append(area);
    }
    chart.series.forEach(([column],index) => {
      const line = svg('path'); line.setAttribute('class','health-line'); line.dataset.series = String(index+1);
      line.setAttribute('d',trendPath(trend,column,top)); graph.append(line);
    });
    const guide = svg('path'); guide.setAttribute('class','health-guide');
    if (!empty) graph.append(guide);
    plot.append(graph);
    if (empty) plot.append(this.node('span','health-empty','没有读数'));
    const point = event => {
      const box = graph.getBoundingClientRect();
      if (!box.width || !trend.points.length) return;
      const age = (1-Math.min(Math.max((event.clientX-box.left)/box.width,0),1))*trend.span;
      let best = 0;
      trend.points.forEach((row,index) => { if (Math.abs(row.age-age) < Math.abs(trend.points[best].age-age)) best = index; });
      this.move(best);
    };
    plot.addEventListener('pointermove',point); plot.addEventListener('pointerdown',point);
    const peak = chart.series.map(([index,label]) => trend.peaks[index] === null ? '' : (label ? label+' ' : '')+chart.format(trend.peaks[index])).filter(Boolean).join(' / ');
    const foot = this.node('small'); foot.append(this.node('span','',this.clock(trend.span)),this.node('span','',!empty && peak ? '峰值 '+peak : ''),this.node('span','','现在'));
    figure.append(head,plot,foot);
    this.lines.push({values,guide,format:chart.format});
    return figure;
  }
  move(index) {
    const trend = this.health?.trend, point = trend?.points[index];
    if (!point) { if (trend) this.$('healthTrendState').textContent = '所选范围内还没有采样'; return; }
    this.cursor = index;
    this.$('healthCursor').value = String(index);
    const x = ((1-point.age/trend.span)*600).toFixed(1);
    for (const {values,guide,format} of this.lines) {
      guide.setAttribute('d',`M${x} 0V120`);
      for (const {column,value} of values) value.textContent = format(point.values[column]);
    }
    const label = `${index === trend.points.length-1 ? '最近采样' : '采样时间'} ${this.clock(point.age)}`;
    this.$('healthTrendState').textContent = label+(trend.point > 60 ? `（${trend.point/60} 分钟平均）` : '');
    this.$('healthCursor').setAttribute('aria-valuetext',label);
  }
  renderTable() {
    const body = this.$('healthTable'), trend = this.health?.trend;
    if (!this.$('healthTableBox').open || !trend) { body.replaceChildren(); return; }
    body.replaceChildren(...[...trend.points].reverse().map(point => {
      const row = this.node('tr');
      row.append(this.node('th','',this.clock(point.age)),...CHARTS.flatMap(chart => chart.series.map(([column]) => this.node('td','',chart.format(point.values[column])))));
      return row;
    }));
  }
  seen() {
    try { const saved = JSON.parse(this.storage?.getItem('rustsimhub-notices-seen') ?? '[]'); return new Set(Array.isArray(saved) ? saved.filter(key => typeof key === 'string') : []); }
    catch { return new Set(); }
  }
  notices() { return this.health ? allNotices(this.health) : []; }
  see(rows) {
    const seen = this.seen();
    for (const row of rows) { seen.delete(row.key); seen.add(row.key); }
    try { this.storage?.setItem('rustsimhub-notices-seen',JSON.stringify([...seen].slice(-128))); } catch {}
  }
  renderNotices() {
    const {$,health} = this, rows = this.notices(), seen = this.seen();
    if (health) {
      // A fault that went away must be announced again when it comes back.
      const present = new Set(rows.map(row => row.key)), kept = [...seen].filter(key => !key.startsWith('check:') || present.has(key));
      if (kept.length !== seen.size) try { this.storage?.setItem('rustsimhub-notices-seen',JSON.stringify(kept)); } catch {}
    }
    const fresh = rows.filter(row => !seen.has(row.key)).length;
    const badge = $('notificationCount');
    badge.hidden = !fresh;
    badge.textContent = fresh > 9 ? '9+' : String(fresh);
    $('notificationButton').setAttribute('aria-label',fresh ? `通知，${fresh} 条未查看` : '通知');
    $('markRead').hidden = !fresh;
    const groups = new Map();
    for (const row of rows) {
      const name = row.line === null ? '设备' : row.line === health.line ? `线路 ${row.line} · 当前 SIM` : `线路 ${row.line} · 以前的 SIM`;
      if (!groups.has(name)) groups.set(name,[]);
      groups.get(name).push(row);
    }
    const blocks = [...groups].map(([name,items]) => {
      const section = this.node('section'), list = this.node('ul','health-list');
      list.append(...items.sort(order).map(row => {
        const item = this.issue({...row,text:row.at ? new Date(row.at*1000).toLocaleString('zh-CN',{hour12:false}) : ''},row.title);
        if (!seen.has(row.key)) item.dataset.fresh = 'true';
        return item;
      }));
      section.append(this.node('h3','',name),list);
      return section;
    });
    const missing = health?.unavailable.map(id => SOURCES[id]) ?? [];
    if (!health || missing.length) blocks.push(this.node('p','empty-note',health ? missing.join('、')+'没有读到，以上可能不完整。' : this.failure || '登录后读取设备通知。'));
    else if (!rows.length) blocks.push(this.node('p','empty-note','设备没有需要处理的通知。'));
    $('deviceNotices').replaceChildren(...blocks);
  }
  async diagnose() {
    const button = this.$('diagnoseRun');
    button.disabled = true;
    this.$('diagnoseState').textContent = '正在读取设备、网络和投递状态…';
    try {
      const done = await this.refresh(true);
      if (!this.current()) return;
      this.diagnosis = done ? this.health : null;
      this.renderDiagnosis();
      if (!done) this.$('diagnoseState').textContent = this.failure || '读取已被新的操作取代，请重试';
    } finally { button.disabled = false; }
  }
  report() {
    if (!this.diagnosis) throw Error('请先运行诊断');
    return JSON.stringify(healthReport(this.diagnosis),null,2);
  }
  renderDiagnosis() {
    const {$} = this, health = this.diagnosis;
    $('diagnoseActions').hidden = !health;
    if (!health) { $('diagnoseResult').replaceChildren(); $('diagnoseState').textContent = '尚未诊断'; return; }
    $('diagnoseState').textContent = '诊断完成。只读取状态，没有修改设置、拨号、发短信或重发通知。';
    $('diagnoseResult').replaceChildren(...diagnose(health).map(({area,state,conclusion,issues}) => {
      const section = this.node('section','diagnose-area'), head = this.node('div','health-row-head');
      section.dataset.level = state;
      head.append(this.node('h4','',AREAS[area]),this.node('span','health-level',LEVEL_NAMES[state]));
      const list = this.node('ul','health-list');
      list.append(...issues.map(row => this.issue(row,row.title ?? row.name)));
      section.append(head,this.node('p','',conclusion),...(issues.length ? [list] : []));
      return section;
    }));
  }
}
