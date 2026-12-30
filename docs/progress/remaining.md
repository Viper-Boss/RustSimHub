# RustSimHub 完整剩余行动台账

快照：2026-12-30T03:05:43.576357+00:00 · 基线：remaining-v1.1-2026-10-26-dependency

原P0–P7：**81.5%**，剩余 **18.5** 个验收点。新增X1/X2/X3/BLE独立保留，不混入旧分母。

本轮台账：**81/169** 动作已完成，按冻结工时中值加权 **51.0%**；另有9项搁置/按需动作不计入本轮分母。

剩余有效开发工时粗估 **95–232小时**。工时折合天数不含换卡、真人听音、第二设备、服务器及单独BLE授权等待；长测等待可以与其他开发重叠。

看板入口：[GitHub Pages](https://viper-boss.github.io/RustSimHub-progress/) · [单文件HTML](index.html) · [结构化台账](progress.json)

## 使用和更新

完成标准以每项验收为准；源码通过、设备交付、真人验收分开记录。每次完成后附公开脱敏证据，用维护脚本更新，再生成HTML/本清单并随提交发布。

```sh
python tools/progress/update.py complete FWD-03 --evidence docs/验证记录.md --note "实际完成及验收结果" --actual-hours 1.0
python tools/progress/build.py --check
```

## 当前关卡

**SMS-08 · 恢复、换卡与委派视图**：下一动作已选定；按前置和验收推进。卡内短信和基础通讯录管理、首页容量告警、棒子优先存储和按回执清理已通过隔离测试。满七天清理，超过 45 个槽位时提前清理最多 20 条。待实卡验证，未部署。

## FWD · 短信转发 · 独立服务

新增扩展 · 22个动作 · 已完成10个

原生Rust队列与默认OFF已交付，Bark等既有闭环保持。邮件生产候选PR187已合并，关闭并发四阶段本机真实进程验证通过；获准邮箱/其他提供商、棒子关闭与冷启动仍待验收。

代码/资料：`crates/forwarder`、`crates/core/src/forwarding.rs`、`firmware/system/forwarding`、`crates/edge/src/web/forwarding.js`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/FEATURE-EXTENSIONS-2026-10-24.md)

### [x] FWD-01 · 有限安装器与跨平台清单验真

- 状态：已完成
- 动作：完成固定九文件包、UID/GID与NSS冲突拒绝、实际文件回退和Windows LF清单。
- 验收：14项安装器测试、173项系统回归、实际Windows测试及精确提交CI通过。
- 预计有效工时：0.5–1小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-FORWARDING-INSTALLER-X1M.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-INSTALLER-X1M.md)

### [x] FWD-02 · 新鲜备份与设备只读预检

- 状态：已完成
- 动作：持锁停机备份、下载回读；核对已确认epoch47、原身份、空闲通话及全部空目标。
- 验收：数据库完整；原Owner/短信保持；真实设备 --check 通过，尚不创建账户或改变服务。
- 预计有效工时：0.5–1小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-FORWARDING-INSTALLER-X1M.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-INSTALLER-X1M.md)

### [x] FWD-03 · 安装锁定账户与固定Root服务

- 状态：已完成
- 动作：设置有界业务恢复动作；停机后安装983账户、固定单元、polkit、目录及Core管理参数。
- 验收：逐文件摘要/权限、实际启动参数和空能力匹配；原业务恢复，身份不变。
- 预计有效工时：0.5–1.5小时
- 前置：FWD-01、FWD-02
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-FORWARDING-INSTALL-OFF-X1N.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-INSTALL-OFF-X1N.md)

### [x] FWD-04 · 核验默认OFF与真实PID1回执

- 状态：已完成
- 动作：运行有限status/reconcile；检查worker、整个cgroup和timer/socket/path触发源。
- 验收：Root回执新鲜且为off；无worker PID、凭据或启用标记；不影响短信/电话。
- 预计有效工时：0.5–1.5小时
- 前置：FWD-03
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-FORWARDING-INSTALL-OFF-X1N.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-INSTALL-OFF-X1N.md)

### [x] FWD-05 · 验收Owner配置与一键合成测试

- 状态：已完成
- 动作：用真实Owner浏览器保存目标、登录过期、刷新页面和恢复不确定操作；只发标明测试的合成文本。
- 验收：一次点击只递送一次；凭据不回显；页面与Core/Root状态一致。
- 预计有效工时：1–2小时
- 前置：FWD-04
- 配合/条件：用户配合、获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-BARK-ONE-CLICK-END-TO-END-X1Q.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-BARK-ONE-CLICK-END-TO-END-X1Q.md)

### [ ] FWD-06 · Webhook真实递送闭环

- 状态：待做
- 动作：接入获准的HTTPS接收端；核对请求字段、签名/密钥配置与远端回执。
- 验收：合成消息准确到达一次；无凭据日志，超时保留Unknown。
- 预计有效工时：0.5–1.5小时
- 前置：FWD-05
- 配合/条件：获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：回环 HTTPS 确认后任务保持终态。
- 还需验收：获准接收端实收一次与远端回执。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [x] FWD-07 · Bark真实递送闭环

- 状态：已完成
- 动作：核对目标URL、设备key、中文与长度限制；使用合成通知。
- 验收：终端可见通知且回执对应本次任务；HTTP错误不能冒充成功。
- 预计有效工时：0.5–1.5小时
- 前置：FWD-05
- 配合/条件：获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-BARK-ONE-CLICK-END-TO-END-X1Q.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-BARK-ONE-CLICK-END-TO-END-X1Q.md)

### [ ] FWD-08 · Telegram真实递送闭环

- 状态：待做
- 动作：核对bot/chat配置、UTF-8编码、权限失败与429响应。
- 验收：获准目标收到合成文本；重启不重投已确认任务。
- 预计有效工时：0.5–1.5小时
- 前置：FWD-05
- 配合/条件：获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：Telegram 长文本边界与 HTTP 限流错误处理分别通过。
- 还需验收：获准账号实收和重启去重。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] FWD-09 · 补齐邮件发送器

- 状态：进行中
- 动作：加入有限SMTP/TLS配置、凭据私有存储、证书检查、地址/正文大小限制及回执映射。
- 验收：本机TLS邮件夹具与获准邮箱合成递送通过；关闭无邮件连接。
- 预计有效工时：3–6小时
- 前置：无跨动作硬依赖
- 配合/条件：获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：SMTP 队列实际调用发送器，七个命令边界撤权均停止。
- 还需验收：获准邮箱递送和目标机关闭零连接。
- 证据：[member-a-smtp-production-candidate.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-smtp-production-candidate.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [x] FWD-10 · 补齐规则与内容隐私策略

- 状态：已完成
- 动作：逐项核对发送方、正文包含/正则、SIM、时间段、目标组；加入正文/验证码脱敏与显式选择。
- 验收：规则开销有界；默认不外发完整验证码；每个条件都有正反用例。
- 预计有效工时：2–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-FORWARDING-RULES-PRIVACY-X1T.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-RULES-PRIVACY-X1T.md)

### [x] FWD-11 · 关闭期间与重新开启游标

- 状态：已完成
- 动作：明确暂停期间不扫描；再次开启默认从新消息起点；旧代次任务作废。
- 验收：关开多次不自动补发历史，事件游标与规则代次持久一致。
- 预计有效工时：1–2小时
- 前置：FWD-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-FORWARDING-CURSOR-X1U.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-CURSOR-X1U.md)

### [x] FWD-12 · 显式历史补发事务

- 状态：已完成
- 动作：增加范围、数量、目标预览、唯一提交键和独立回执；只在Owner确认后入队。
- 验收：取消无外发；重复提交不加队；Unknown可核对且不自动再投。
- 预计有效工时：2–4小时
- 前置：FWD-11
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-FORWARDING-HISTORY-WEB-X1W.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-HISTORY-WEB-X1W.md)

### [ ] FWD-13 · 并发关闭与迟到响应

- 状态：进行中
- 动作：在新消息、已Claim、DNS、TLS、HTTP已发出等时间点关闭总开关。
- 验收：旧代次不开始新递送；已发请求保留准确结果/Unknown；关闭最终无PID。
- 预计有效工时：1–3小时
- 前置：FWD-04
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：关闭前不提交 HTTP。已发送后迟到的 204 保持未知，重启不重发。
- 还需验收：目标机并发关闭和最终进程退出。
- 证据：[VALIDATION-FORWARDING-CLOSE-RUNTIME-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-CLOSE-RUNTIME-20261102.md)、[2026-12-29-sim-fwd.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-fwd.md)

### [ ] FWD-14 · 断网与固定出口恢复

- 状态：待做
- 动作：覆盖Wi-Fi断连、接口重建、USB断开、DNS失败；恢复后核对租约和源接口。
- 验收：不借默认路由或蜂窝外发；已提交的不确定请求不重发。
- 预计有效工时：1–3小时
- 前置：FWD-06
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：DNS 阶段取消未提交，提交后中断重开未重放。
- 还需验收：实机断网与指定出口恢复，核实无蜂窝旁路。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [x] FWD-15 · 队列满与提供商错误矩阵

- 状态：已完成
- 动作：覆盖队列上限、磁盘满、4xx/5xx/429、响应超长、TLS失败、超时和进程退出。
- 验收：内存/并发有界；确认前失败策略明确；不存在无限重试或丢失Unknown。
- 预计有效工时：2–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-FORWARDING-FAILURES-X1X.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-FORWARDING-FAILURES-X1X.md)

### [ ] FWD-16 · 凭据更新与撤权

- 状态：待做
- 动作：变更目标凭据、Owner授权与规则代次，在每个递送阶段重验。
- 验收：旧凭据不残留在日志/argv；撤权后没有新请求。
- 预计有效工时：1–2小时
- 前置：FWD-04
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：12 组关闭、换密钥、撤权和换卡检查均拒绝旧请求。
- 还需验收：设备进程参数、日志脱敏与实际规则轮换。
- 证据：[2026-12-29-sim-fwd.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-fwd.md)

### [ ] FWD-17 · 换卡与疑似重复隔离

- 状态：待做
- 动作：复核SIM代次、相同正文不同ID、重观察事件和已确认回收站记录。
- 验收：不同SIM不串队；疑似重复不被自动再次通知或按正文猜合并。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：清空回收站后保留副本不重复排队，新卡同内容独立处理。
- 还需验收：实物换卡、双存储重观察与接收记录。
- 证据：[2026-12-29-sim-fwd.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-fwd.md)

### [ ] FWD-18 · 关闭状态冷启动

- 状态：待做
- 动作：在OFF状态备份并普通断电启动，检查所有触发源和网络请求。
- 验收：启动后仍无forwarder PID/轮询/重试，原电话和收件保持。
- 预计有效工时：0.5–1.5小时
- 前置：FWD-04
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：关闭或已运行时停止冷启动轮询，校验 PID、启动触发器和任务状态。
- 还需验收：目标机断电再开机，核实无外发且电话和收件正常。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] FWD-19 · 开启状态冷启动与延迟联网

- 状态：待做
- 动作：保存获准的合成目标后冷启动，覆盖Wi-Fi晚就绪、Core稍晚绑定及短暂网络故障。
- 验收：只恢复一个受限worker；过期能力不复用；联网后按策略恢复。
- 预计有效工时：1–3小时
- 前置：FWD-14
- 配合/条件：用户配合、获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：模拟冷启动等待可用网络，重试受限。
- 还需验收：开启转发后真实断电再启动，确认单一工作进程和恢复投递。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] FWD-20 · 应用/Root配置/outbox兼容回退

- 状态：进行中
- 动作：演练含outbox格式1/2/3的新旧应用选择，明确Root参数与数据保留策略。
- 验收：代码回退不盲目还原短信DB；已发回执及Unknown不丢失。
- 预计有效工时：2–4小时
- 前置：FWD-03
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：三版签名 ARM64 程序在 QEMU 隔离环境通过 18 组队列只读检查、36 组版本组合与 9 组拒绝测试。
- 还需验收：待真实 Root 配置与故障回退核验。
- 证据：[2026-12-29-sim-fwd.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-fwd.md)、[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)

### [ ] FWD-21 · 资源与业务并发

- 状态：待做
- 动作：在合成转发负载下接打电话、收短信、关闭worker，记录CPU/RSS/队列。
- 验收：不挤占PCM与控制租约；关闭释放完整cgroup，资源上限有效。
- 预计有效工时：1–3小时
- 前置：FWD-06
- 配合/条件：用户配合、获准提供商目标
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] FWD-22 · 功能说明与发行组合接线

- 状态：待做
- 动作：更新配置指引、关闭语义、渠道支持表；把Root材料纳入可复现的正式组合流程。
- 验收：新系统安装后默认OFF；文档与实际支持渠道及验收记录一致。
- 预计有效工时：1–2小时
- 前置：FWD-09、FWD-18
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-smtp-production-candidate.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-smtp-production-candidate.md)

## AP · 独立首次配网 · AP→STA

原计划收尾 · 12个动作 · 已完成4个

首次认领与联合Root安装保持；最新设备记录为应用71。PR185修正浏览器存储门禁和完成归档，已合并未部署；真实热点隔离、切网、保存冷启动与无NAS首配继续验收。

代码/资料：`crates/setup-ap`、`crates/core/src/setup_ap_control`、`crates/edge/src/web/ap-wifi.js`、`firmware/system`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-AP-PRIVATE-PREPARE-P4W.md)

### [x] AP-01 · 冻结Core授权与请求契约

- 状态：已完成
- 动作：把已有Owner生产者接至Root试连/取消槽；固定请求ID、代次、最近登录和电话空闲证据。
- 验收：真实授权可通过；旧/伪造/重复请求拒绝；普通USB流程保持。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-SETUP-AP-OWNER-TRIAL-P4M.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-AP-OWNER-TRIAL-P4M.md)

### [x] AP-02 · 接通AP配置网页

- 状态：已完成
- 动作：提供SSID、加密方式、密码输入、试连/确认/取消及同处进度；隐藏复杂调试入口。
- 验收：一次只保留一个事务；刷新可查询，提交不自动重发。
- 预计有效工时：1–3小时
- 前置：AP-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-SETUP-AP-WEB-P4P.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-AP-WEB-P4P.md)

### [ ] AP-03 · 实现最终保存与回执

- 状态：待用户
- 动作：把已验证STA配置提交到持久连接，绑定本次checkpoint与Owner代次。
- 验收：确认成功后重启仍可连接；保存失去确认能按操作ID核对。
- 预计有效工时：2–4小时
- 前置：AP-01
- 配合/条件：用户配合、第二设备
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-SETUP-STORAGE-GUARD-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-STORAGE-GUARD-20261102.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)、[2026-12-29-four-ap.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-four-ap.md)

### [ ] AP-04 · 错误密码与回退矩阵

- 状态：待做
- 动作：覆盖错密码、SSID消失、DHCP超时、取消、浏览器关闭和Root执行中断。
- 验收：限定时间返回原AP及隔离规则；不破坏原Wi-Fi档案或启用数据。
- 预计有效工时：1–3小时
- 前置：AP-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-SETUP-STORAGE-GUARD-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-STORAGE-GUARD-20261102.md)

### [x] AP-05 · 首次认领与已认领设备边界

- 状态：已完成
- 动作：接通初始代码、可信设备pin、首次Owner窗口与已用setup标记。
- 验收：已有Owner不能匿名重领；第一所有者流程可在合成新状态完成。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-SETUP-AP-CLAIM-ADOPTION-P4Q.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-AP-CLAIM-ADOPTION-P4Q.md)

### [x] AP-06 · 同源Root程序与联合安装材料

- 状态：已完成
- 动作：构建生产AP执行程序、Edge材料及有限单元，明确与应用组的版本契约。
- 验收：同源/签名/权限核验通过；不混用旧Root候选或测试夹具。
- 预计有效工时：1–3小时
- 前置：AP-01、AP-05
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-SETUP-AP-PRIVATE-PREPARE-P4W.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-SETUP-AP-PRIVATE-PREPARE-P4W.md)

### [ ] AP-07 · 设备首次热点与隔离实测

- 状态：待做
- 动作：在批准的隔离新状态或第二设备上验证AP、DHCP、DNS、HTTPS及窄网段访问。
- 验收：无NAS也能打开可信配置页；无转发/广域网出口或任意服务暴露。
- 预计有效工时：1–3小时
- 前置：AP-06
- 配合/条件：用户配合、第二设备
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] AP-08 · 真实AP→路由器→网页

- 状态：待做
- 动作：从AP输入测试SSID，完成STA试连、Owner确认和配置页地址交接。
- 验收：保存后可从目标Wi-Fi管理；未确认会回退，证书/身份保持。
- 预计有效工时：1–2小时
- 前置：AP-07
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] AP-09 · USB仅供电与无NAS启动

- 状态：待做
- 动作：断开NAS业务依赖，用普通电源启动已配置系统并访问网页。
- 验收：无需NAS服务或USB网关；短信/电话与保存Wi-Fi独立恢复。
- 预计有效工时：0.5–1.5小时
- 前置：AP-08
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] AP-10 · 其他SSID与网络重命名

- 状态：待做
- 动作：验证另一测试路由器、SSID变化、密码改变及重新配置。
- 验收：原连接集合可恢复；不会因失网清身份或偷偷使用蜂窝数据。
- 预计有效工时：1–2小时
- 前置：AP-08
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] AP-11 · 配置后冷启动和失败恢复

- 状态：待做
- 动作：覆盖首次配置后重启、未确认重启、租约到期及网络服务启动稍晚。
- 验收：只恢复已确认配置；失败回执清晰，电话与旧数据保持。
- 预计有效工时：1–3小时
- 前置：AP-08
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] AP-12 · 独立配网手册与一键检查

- 状态：待做
- 动作：整理设备pin/证书交付、识别地址、失败恢复步骤和测试结果复制。
- 验收：用户只做必要步骤；文档能在无NAS场景独立操作。
- 预计有效工时：0.5–1.5小时
- 前置：AP-09
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## SMS · 短信 · 同步与故障收尾

原计划收尾 · 9个动作 · 已完成5个

真实网页收发及单端回收站已验收。SMS-05沿用负责人公开完成记录，原报告在main缺失，复核说明保留来源缺口；多端一致性、真实分段及完整发送故障矩阵仍待验收。

代码/资料：`crates/storage`、`crates/core/src/observer.rs`、`crates/core/src/sender.rs`、`crates/edge/src/web/sms-management.js`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/REMAINING-2026-10-23.md)

### [ ] SMS-01 · 独立第二客户端同步

- 状态：进行中
- 动作：打开两个独立授权身份，验证分页、详情、删除、恢复和已读事件追赶。
- 验收：两端最终一致；断线端不复活已删记录，不串线路。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：两套身份经 HTTPS 同步 9 条消息和 5 个事件，重启后刷新一致。
- 还需验收：真实浏览器断线重连及自动刷新已读状态。
- 证据：[2026-12-29-sim-sms.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-sms.md)

### [x] SMS-02 · 旧游标、离线追赶与乱序

- 状态：已完成
- 动作：构造过旧游标、重复/乱序事件、列表刷新失败和恢复连接。
- 验收：未成功消费不推进游标；分页无漏项，重复事件不重复副作用。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [x] SMS-03 · 中文/emoji/长短信/二进制

- 状态：已完成
- 动作：补齐分段、编码、截断、大小限制与无效PDU输入矩阵。
- 验收：正文/二进制边界明确，不崩溃、不把缺失内容伪装为完整。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [x] SMS-04 · SIM满与MM对象换代

- 状态：已完成
- 动作：模拟SIM存储满、路径复用、ModemManager重连和信号丢失。
- 验收：已确认短信保留；重建只观察本代次，清理不丢本地记录。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [x] SMS-05 · 疑似重复与跨启动易用性

- 状态：已完成
- 动作：保留不同消息ID及可证明来源，优化候选显示/人工核对及重观察行为。
- 验收：不按正文/号码猜测物理同一短信；已恢复记录可正常查询。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-DASHBOARD-REFRESH-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-DASHBOARD-REFRESH-20261103.md)

### [x] SMS-06 · 提交后断线/退出/磁盘满

- 状态：已完成
- 动作：用故障夹具插入提交前后各边界，覆盖本地事务与MM返回失去确认。
- 验收：唯一尝试、Unknown可核对、无自动重发；发送回执不因回退丢失。
- 预计有效工时：2–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [ ] SMS-07 · 真实发送故障与结果对账

- 状态：待做
- 动作：先取得新的目的地/内容/次数授权，再验证获准的有限实机故障场景。
- 验收：每笔有独立操作与发送次数；网络已发但失去确认时不重复。
- 预计有效工时：1–3小时
- 前置：SMS-06
- 配合/条件：用户配合、新的短信发送授权
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：模拟 SIM 写满保持未知，进程重启查询原请求且不重复发送。
- 还需验收：指定目标和次数获准后做真实发送对账。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] SMS-08 · 恢复、换卡与委派视图

- 状态：待做
- 动作：核对恢复realm、SIM代次、历史只读导入与委派权限，包含删除标记。
- 验收：不恢复旧prepared状态导致重发；历史与当前消息权限区分。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：隔离还原后旧游标、过期授权和草稿重发均被拒绝。
- 还需验收：目标机恢复、换卡及委派网页组合。
- 证据：[2026-12-29-sim-sms.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-sms.md)

### [ ] SMS-09 · 签名候选与双端终验

- 状态：待做
- 动作：部署最终短信修正，验证收发、删除恢复、重启和两个客户端补同步。
- 验收：同一验收报告覆盖真实结果、原数据保持与剩余限制。
- 预计有效工时：1–2小时
- 前置：SMS-01、SMS-07、SMS-08
- 配合/条件：用户配合、新的短信发送授权
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

## CALL · 电话与双向音频

原计划收尾 · 10个动作 · 已完成1个

局域网拨出、来电自动接听及双向讲话既有验收保持。PR192只丢过期音频帧，39项ARM/QEMU及发布回环通过但未部署；拒接/DTMF、竞争、远程与长期稳定仍缺。

代码/资料：`crates/core/src/calls.rs`、`crates/media`、`native/audio-alsa`、`crates/edge/src/web/call-test.js`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/REMAINING-2026-10-23.md)

### [ ] CALL-01 · 来电拒接与双方先挂断

- 状态：待做
- 动作：分别验证响铃时拒接、来电方先挂、接通后任一端挂断。
- 验收：基带/网页结束一致，PCM、麦克风与租约最终释放。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：远端先挂或通话对象消失时立即清理音频，后续通话可获得新许可。
- 还需验收：运营商来电、拒接、双方先挂和实际麦克风释放。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [ ] CALL-02 · DTMF菜单实测

- 状态：进行中
- 动作：用已获准短通话10010测试有效数字/星井、长度与状态门禁。
- 验收：只在活动通话发送正确按键；菜单响应可核实，测试自动挂断。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：连续数字、星井键按序送达模拟后端，重复操作、保持和结束后不再发送。
- 还需验收：实际语音菜单响应与短时挂断。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [ ] CALL-03 · 多浏览器与NAS控制竞争

- 状态：待做
- 动作：同时申请控制、接听和挂断；验证唯一租约及已提交操作核对。
- 验收：只有一个控制者；另一个有明确拒绝；不重复拨号/接听。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：NAS 和浏览器两种权限身份轮流抢先接听与拨号。只有获权方可以挂断。
- 还需验收：真实 NAS、浏览器与设备联调。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [ ] CALL-04 · 撤权、页面关闭与后台挂起

- 状态：进行中
- 动作：覆盖注销、撤销权限、关闭标签、浏览器休眠和媒体确认超时。
- 验收：停止麦克风与声音后有正确状态；电话由有限租约清理。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：本地音频套接字撤权和断开时关闭许可。
- 还需验收：实际浏览器挂起、关页、注销后的声音与租约释放。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] CALL-05 · Core/Media退出与欠载恢复

- 状态：进行中
- 动作：注入Core、媒体进程退出、PCM打开失败和可恢复xrun。
- 验收：无遗留PCM/控制租约；拒绝越权，恢复后下一次合法通话正常。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：持续音频欠载有界退出，断连和复用时旧媒体会话被拒。
- 还需验收：设备上退出 Core 或 Media、PCM 故障与下一通恢复。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] CALL-06 · 跨15分钟会话轮换听音

- 状态：待做
- 动作：用获准的测试对端通话跨会话轮换，覆盖后台/断线/恢复。
- 验收：凭证期限和敏感登录窗口不延长，声音不因正常轮换中断。
- 预计有效工时：1–2小时；另有约0.5小时观测等待
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：会话续期保持原通话租约和媒体绑定。
- 还需验收：实通跨越 15 分钟会话轮换，双向听音。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] CALL-07 · 长通话与质量采样

- 状态：待做
- 动作：使用获准对端进行30–60分钟通话，记录抖动、丢帧、xrun、CPU/RSS和声道。
- 验收：两端可听清，资源不持续增长，结束后全部释放；不长占客服。
- 预计有效工时：1–3小时；另有约1小时观测等待
- 前置：CALL-06
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [x] CALL-08 · 终止Call重观察去重

- 状态：已完成
- 动作：基于可证明的对象代次与身份处理重启后终止对象，不按号码猜合并。
- 验收：历史不会每次重启增加假活动行；原通话记录不丢失。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-media-observation-main.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-media-observation-main.md)、[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [ ] CALL-09 · 远程TURN与切网媒体验收

- 状态：待做
- 动作：远程通道就绪后测试强制TURN、NAT/UDP受阻、切换网络及授权撤销。
- 验收：真实外网双向声音与关闭清理通过，媒体仍绑定设备及控制租约。
- 预计有效工时：2–4小时
- 前置：REMOTE-05
- 配合/条件：用户配合、外网对端
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-AUDIO-STALE-FRAMES-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-AUDIO-STALE-FRAMES-20261103.md)、[2026-12-25-remote-call.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-25-remote-call.md)

### [ ] CALL-10 · 最终电话一键回归与记录

- 状态：待做
- 动作：把拒接、DTMF、双向、竞争及异常清理结果汇总，保留失败样本。
- 验收：一键入口简洁；最终签名组实测通过，限制与参数可追溯。
- 预计有效工时：1–2小时
- 前置：CALL-01、CALL-02、CALL-03、CALL-07、CALL-08、CALL-09
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

## NET · 网络诊断与月流量边界

原计划收尾 · 6个动作 · 已完成3个

移动卡基础数据、月计量与限额阻断已有实测；当前原卡普通数据仍关闭。B线网络展示、诊断和性能材料已提交，不能替代换卡、漫游/计量与切网实测。

代码/资料：`crates/network-agent`、`crates/core/src/network_diagnostics.rs`、`crates/edge/src/web/network.js`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-CELLULAR-NETWORK-P4B.md)

### [x] NET-01 · 月结日、时间回拨与重启

- 状态：已完成
- 动作：覆盖跨月、月份切换、系统时间跳变、计数器归零和持久化失败。
- 验收：账本不负数、不跨月重复累计；失败时限额策略可解释。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-network-display.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-network-display.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] NET-02 · 计量源失效与多接口切换

- 状态：已完成
- 动作：模拟接口重建、读计数失败、Wi-Fi/USB/蜂窝路由切换。
- 验收：统计标明接口/窗口与未知；失败不默许超额，普通APN不自动开启。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-network-display.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-network-display.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] NET-03 · 网络信息缺值与显示核对

- 状态：已完成
- 动作：核对IP/DNS/APN、频段/频率/小区/带宽/速率来源及单位。
- 验收：不提供的带宽或SINR仍显示未知，计算频率标明推导来源。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [ ] NET-04 · 漫游与真实限额边界复验

- 状态：待做
- 动作：换有流量测试卡后，验证明确授权、限额开关、到量断开与拒绝未授权数据。
- 验收：仅普通数据受限，WWAN/IMS及电话保持；结果绑定真实账本。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：换有流量卡
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：漫游确认绑定当前会话，错误 SIM、限额与竞争连接均拒绝。
- 还需验收：流量卡、真实限额和 IMS 同时可用。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] NET-05 · 真实速率/流量/切换和掉电

- 状态：待做
- 动作：安排有界样本及断电账本边界，记录实际链路与耗用；不把短样本当容量基准。
- 验收：网页与接口计数吻合；重启后余额/限额不重置或旁路。
- 预计有效工时：1–3小时
- 前置：NET-01、NET-04
- 配合/条件：换有流量卡、用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：限额边界、单向计数重置及账本重开通过。
- 还需验收：真实流量采样、线路切换和断电。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] NET-06 · 测试后关闭普通数据并恢复原卡

- 状态：待做
- 动作：关闭普通APN及自动连接，换回原卡后核对注册/电话服务与当前账本。
- 验收：无普通数据连接或隐式回退；SIM代次和测试记录完整。
- 预计有效工时：0.5–1小时
- 前置：NET-05
- 配合/条件：换有流量卡、用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

## REMOTE · 远程HTTPS、信令与TURN

原计划收尾 · 7个动作 · 已完成2个

SDK/Root、普通Core/媒体授权桥及PR191候选已合并；D线真实TURN/TLS/中继worker集中PR170，已整合最新main待审核。公开网络、直连/中继及真实声音仍待外部环境和设备验收。

代码/资料：`crates/edge`、`crates/media`、`docs/development-plan.md`、`docs/FEATURE-EXTENSIONS-2026-10-24.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/REMAINING-2026-10-23.md)

### [x] REMOTE-01 · 固定远程入口与发现契约

- 状态：已完成
- 动作：明确HTTPS如何经X2通道到达棒子，区分设备发现、信令和媒体，定义可信设备pin。
- 验收：方案不绕过Core权限、不产生第二Owner或任意LAN出口。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-bound-sessions-and-core-routing.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-bound-sessions-and-core-routing.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [ ] REMOTE-02 · 盘点并配置测试中继

- 状态：待做
- 动作：优先复用已有服务器；准备DNS/证书、TURN账号、端口、限额及清理方案。
- 验收：真实服务可达且凭据私有；需新服务器/费用时先确认。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：测试服务器
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[member-a-bound-sessions-and-core-routing.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-bound-sessions-and-core-routing.md)

### [x] REMOTE-03 · 远程API权限与媒体预授权

- 状态：已完成
- 动作：将真实远程通道加入显式绑定和授权，拒绝仅靠Origin/IP放行。
- 验收：未配对/撤销/过期拒绝；普通隧道连接不自动获得短信/电话权限。
- 预计有效工时：2–4小时
- 前置：REMOTE-01、NKN-06
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-turn-source-admission.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-turn-source-admission.md)、[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-five-remote.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-five-remote.md)

### [ ] REMOTE-04 · NAT、IPv6和TLS-only矩阵

- 状态：待做
- 动作：用实际外网对端覆盖IPv4 NAT、IPv6、UDP受阻和仅TCP/TLS可用场景。
- 验收：状态准确区分直连/中继/不可达，不用loopback代替外网。
- 预计有效工时：1–3小时
- 前置：REMOTE-02、REMOTE-03
- 配合/条件：外网对端
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] REMOTE-05 · 强制TURN媒体与资源预算

- 状态：待做
- 动作：完成受限凭据、ICE/DTLS/Opus及强制中继路径，记录延迟/带宽/CPU。
- 验收：远程两端实际双向声音；到期/撤权关闭，预算有效。
- 预计有效工时：2–5小时
- 前置：REMOTE-02、REMOTE-03
- 配合/条件：外网对端、测试服务器
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：转发媒体会话沿用本地授权检查。
- 还需验收：真实 TURN 中继、双向听音、预算及到期清理。
- 证据：[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-25-remote-call.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-25-remote-call.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] REMOTE-06 · 断线、重连与切网

- 状态：待做
- 动作：覆盖IP变化、中继断开、网络恢复和浏览器重新进入，保留操作ID和媒体租约。
- 验收：不重拨、不重发Unknown；新媒体重新授权，旧会话被清理。
- 预计有效工时：1–3小时
- 前置：REMOTE-04、REMOTE-05
- 配合/条件：外网对端
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：模拟中继断开可释放连接槽位。
- 还需验收：真实外网切换、媒体重新授权与业务防重。
- 证据：[2026-12-25-remote-call.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-25-remote-call.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] REMOTE-07 · 远程一键诊断与支持说明

- 状态：待做
- 动作：给出真实链路类型、延迟和失败原因，整理地址发现与证书交付步骤。
- 验收：用户可复制脱敏诊断；不含凭据、SIM标识或完整短信。
- 预计有效工时：1–2小时
- 前置：REMOTE-06
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## NAS · NasSimHub兼容与迁移

原计划收尾 · 8个动作 · 已完成3个

成员C的只读桥与主线绑定查询、管理面板和回执归档已有代码与离线验证；应用71安装记录保持。原NAS实际控制/声音、迁移和跨版本端到端仍须各自闭环。

代码/资料：`crates/compat`、`crates/core/src/compat_api.rs`、`docs/nas-compat-contract.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/REMAINING-2026-10-23.md)

### [x] NAS-01 · 冻结兼容API与状态含义

- 状态：已完成
- 动作：对照原NasSimHub版本，列出支持的状态、只读、控制及媒体接口。
- 验收：离线指示反映适配状态，不能以旧页面离线推断SIM故障。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[REVIEW-PR-3-751e4a9.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/team/REVIEW-PR-3-751e4a9.md)、[member-c-nas.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-c-nas.md)、[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [ ] NAS-02 · 原NAS页面真实只读回归

- 状态：进行中
- 动作：通过正式桥接读取设备状态、收件箱、详情、通话记录与分页。
- 验收：与v2同一数据/线路权限；原页面可见真实结果。
- 预计有效工时：0.5–1.5小时
- 前置：NAS-01
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：Go 只读适配器四个读取契约和网页绑定状态通过。
- 本轮实机：配对 NAS 就绪及版本接口复测均为 200。设备、消息、会话及通话接口未登录均返回 401。
- 还需验收：仍需已授权的原 NAS 页面核对业务详情、线路权限和分页。
- 证据：[VALIDATION-NAS-MANAGEMENT-PANEL-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-NAS-MANAGEMENT-PANEL-20261102.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)、[2026-12-29-field-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-matrix.md)、[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)

### [ ] NAS-03 · NAS电话控制适配

- 状态：待用户
- 动作：将旧页面拨号/接听/拒接/挂断映射到Core唯一控制者和持久操作。
- 验收：不启动旧硬件控制器；Unknown不重拨，竞争时明确拒绝。
- 预计有效工时：2–4小时
- 前置：NAS-01
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：Go 控制客户端经 HTTPS 与 Core 核验回执丢失、重复提交、只读拒绝和撤权清理。
- 还需验收：原 NAS 页面、真实设备和独立控制者闭环。
- 证据：[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] NAS-04 · NAS PCM/声音适配

- 状态：待用户
- 动作：实现明确的格式、采样率、方向、鉴权与租约转换，复用已验证音频链。
- 验收：两端真实双向听音；退出和断线释放PCM。
- 预计有效工时：2–4小时
- 前置：NAS-03
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [x] NAS-05 · 旧数据导入差异报告

- 状态：已完成
- 动作：整理旧短信/联系人/通话到只读历史视图及迁移映射，报告未知字段和冲突。
- 验收：不覆盖当前身份/SIM记录，差异可审查。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [x] NAS-06 · 重复导入与恢复防重

- 状态：已完成
- 动作：覆盖重复包、部分导入、恢复realm改变及委派权限。
- 验收：重复导入不增副作用；历史不能被当作待发送短信。
- 预计有效工时：1–3小时
- 前置：NAS-05
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-next-auth.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-auth.md)

### [ ] NAS-07 · 授权撤销与NAS重启

- 状态：待做
- 动作：对已配对NAS撤销、重启NAS/桥接服务，再验证签名与持久重放限制。
- 验收：撤销持续有效，不自动扩scope；设备独立电话/收件不受影响。
- 预计有效工时：1–2小时
- 前置：NAS-03
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-NAS-MANAGEMENT-PANEL-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-NAS-MANAGEMENT-PANEL-20261102.md)

### [ ] NAS-08 · 兼容版本与端到端验收

- 状态：待做
- 动作：记录准确NAS版本、全部支持接口、双端听音和已知不支持行为。
- 验收：用户能按简短手册接入；兼容声明与真实矩阵一致。
- 预计有效工时：1–2小时
- 前置：NAS-02、NAS-04、NAS-06、NAS-07
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

## UPD · 签名应用、整机组合与更新

原计划收尾 · 10个动作 · 已完成7个

UPD-01准入和UPD-04失败候选回选已有负责人完成记录；正式只读更新器入口已安装。7c33324同源材料仍未签名/无epoch，不可安装；维护授权、组合契约、掉电与完整镜像仍缺。

代码/资料：`crates/update`、`crates/recovery`、`tools/compose-system-tree.py`、`tools/recovery`、`firmware/system`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/REMAINING-2026-10-23.md)

### [x] UPD-01 · Root与应用版本能力契约

- 状态：已完成
- 动作：固定Core管理参数、forwarder/outbox、AP及Root助手的兼容要求。
- 验收：每个可回选基线均支持其Root配置；不以文件组回退代替数据回退。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-UPD01-FIELD-20261028.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-UPD01-FIELD-20261028.md)

### [x] UPD-02 · 签名维护材料与固定写入表

- 状态：已完成
- 动作：将需要的Root单元/助手纳入受限可复现交付；拒绝任意路径和旧密钥包。
- 验收：签名、来源、目标、权限和恢复材料均可验证。
- 预计有效工时：2–4小时
- 前置：UPD-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [x] UPD-03 · 最新完整系统组合

- 状态：已完成
- 动作：把已验收应用、Root网络/音频/灯控和可选扩展组合到干净rootfs。
- 验收：默认关闭可选服务，镜像不含本设备Owner、短信、Wi-Fi口令或签名私钥。
- 预计有效工时：2–4小时
- 前置：UPD-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-next-system.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-system.md)

### [x] UPD-04 · 候选失败后的真实整组回选

- 状态：已完成
- 动作：在可恢复维护窗口注入候选启动/健康失败，保留候选期间新业务记录。
- 验收：回到精确兼容组；Owner、短信、删除标记和授权保留；恢复次数真实记录。
- 预计有效工时：1–3小时
- 前置：UPD-01
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-UPD04-FIELD-20261028.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-UPD04-FIELD-20261028.md)

### [x] UPD-05 · 自动健康确认

- 状态：已完成
- 动作：用有限、与实际应用绑定的健康证据确认候选；不能仅进程存活即确认。
- 验收：只确认精确版本，失败保留回选；不清预算掩盖失败。
- 预计有效工时：2–4小时
- 前置：UPD-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [x] UPD-06 · 迁移/写满/掉电边界矩阵

- 状态：已完成
- 动作：在暂存、发布、选中、迁移及确认阶段注入退出/磁盘满，模拟fsync边界。
- 验收：无半组运行；恢复后唯一提交/Unknown和备份完整。
- 预计有效工时：2–5小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [x] UPD-07 · 匹配boot/DTB/模块/固件

- 状态：已完成
- 动作：核验固定内核、设备树、681原装模块及固件来源，消除混版组合。
- 验收：制品可重建、哈希/依赖/权限一致；保护基带/NV/校准。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)、[2026-12-29-four-kernel.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-four-kernel.md)

### [ ] UPD-08 · 外部initramfs与新构建启动验证

- 状态：待做
- 动作：准备可审查候选与恢复路径，独立验证外部initramfs和匹配的新构建内核。
- 验收：实际启动、模块和音频/通信健康；与搁置的PMIC实验分开。
- 预计有效工时：2–6小时
- 前置：UPD-07、REC-02
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] UPD-09 · 最终镜像安装与全回读

- 状态：待做
- 动作：使用最新干净组合，明确目标分区、备份及物理恢复窗口后安装。
- 验收：完整回读/GPT与保护区不变/正常启动/原业务保留；不把P6V旧候选当最终包。
- 预计有效工时：2–4小时
- 前置：UPD-03、UPD-08、REC-02
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] UPD-10 · 整机升级支持声明与发布门槛

- 状态：待做
- 动作：根据真实引导/恢复能力确定支持方式，提供签名校验、安装和回退手册。
- 验收：未证实在线整机OTA时仍不开放；正式发行须全项证据通过。
- 预计有效工时：1–2小时
- 前置：UPD-05、UPD-06、UPD-09
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## REC · 备份与完整恢复闭环

原计划收尾 · 5个动作 · 已完成3个

全盘备份与恢复入口既有证据保持；完整镜像回刷、故障演练、掉电后恢复和第二设备不因构建或候选安装材料记完成。

代码/资料：`tools/recovery`、`crates/recovery`、`crates/storage`、`docs/VALIDATION-RESTORE-PLAN-P6O.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/REMAINING-2026-10-23.md)

### [x] REC-01 · 刷新当前恢复资料

- 状态：已完成
- 动作：整理当前新系统、分区映射、不可写保护区、主机身份及原始/一致性备份索引。
- 验收：每项来源和时间清楚，备份可独立读取；秘密只存私有目录。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-REC01-DEVICE-20261028.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-REC01-DEVICE-20261028.md)

### [x] REC-02 · 准备新系统恢复演练包

- 状态：已完成
- 动作：使用已验证的新系统快照，冻结p14/p15写入目标、校验及返回流程。
- 验收：不是要求回刷旧系统；写入前有完整可审查恢复计划和物理窗口。
- 预计有效工时：1–3小时
- 前置：REC-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[VALIDATION-REC02-SNAPSHOT-AND-POWER-20261028.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-REC02-SNAPSHOT-AND-POWER-20261028.md)

### [ ] REC-03 · 完整恢复实际演练

- 状态：待做
- 动作：在批准的现场窗口恢复当前新系统，完整回读并验证保护区。
- 验收：恢复后正常回系统；通信、身份和已确认记录按计划核验。
- 预计有效工时：1–3小时
- 前置：REC-02、UPD-09
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [x] REC-04 · 业务备份与回执恢复矩阵

- 状态：已完成
- 动作：验证主库/WAL、outbox、身份、配置和恢复realm的一致性及交叉版本拒绝。
- 验收：不会通过恢复旧发送状态重复发送；混批和损坏备份明确拒绝。
- 预计有效工时：2–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [ ] REC-05 · 可复用恢复手册与终验

- 状态：待做
- 动作：整理离线步骤、故障诊断、恢复失败分支和当前支持的设备范围。
- 验收：接手者无需猜测运行旧一次性脚本；恢复能力有实机证据。
- 预计有效工时：1–2小时
- 前置：REC-03、REC-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## LED · 状态灯真实事件联动

原计划收尾 · 7个动作 · 已完成1个

正式快照失效修正版已安装，120秒样本CPU约0.84%，旧状态30秒后失效；不等于长测/功耗验收。业务灯效、故障红灯和优先级仍待实际事件与用户确认。

代码/资料：`crates/status-led`、`crates/core/src/status_led.rs`、`docs/status-led.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/status-led.md)

### [ ] LED-01 · 联网原色与断网两种情况

- 状态：待做
- 动作：验证仅Wi-Fi蓝、数据联网绿（含同时Wi-Fi）、无链路/有连接无互联网均黄。
- 验收：每种状态与真实网络一致，未知信息不冒充互联网可用。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合、换有流量卡
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：虚拟时间轴切换无连接、仅 Wi-Fi 和蜂窝在线三种底色。
- 本轮实机：四台均已连接 Wi-Fi，普通蜂窝数据未开启，初始灯控输出均为蓝色。
- 还需验收：目视灯色，换卡后再测蜂窝、双网、离线和无互联网状态。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)、[2026-12-29-field-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-matrix.md)

### [ ] LED-02 · 故障红色与优先级

- 状态：进行中
- 动作：用可恢复的有限服务故障验证红色，再恢复并核对下层颜色。
- 验收：不会被读写/未读动画掩盖；不以破坏内核制造故障。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：注入服务故障和过期采样，均转红，恢复后底色正常。
- 还需验收：可恢复的实机服务故障与灯色。
- 证据：[VALIDATION-LED-SNAPSHOT-EXPIRY-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-LED-SNAPSHOT-EXPIRY-20261102.md)、[VALIDATION-LED-SNAPSHOT-INSTALL-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-LED-SNAPSHOT-INSTALL-20261102.md)、[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [ ] LED-03 · 青色读写与低频闪烁

- 状态：进行中
- 动作：在有界文件读写时观察120ms青色覆盖及最多5秒一次，之后恢复原色。
- 验收：不会因灯控自身日志形成闪烁循环；不高频写sysfs。
- 预计有效工时：0.5–1小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：持续计数变化时青色显示 120 毫秒，两次起点相隔 5 秒。
- 本轮实机：试点 85 秒记录 15 次青色脉冲，持续 110–130 毫秒。同期流量账本同内容重写 14 次，候选已做去重。
- 还需验收：待复测早前短脉冲、指定写入和目视灯色，需独立核实写入来源。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)、[2026-12-29-field-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-matrix.md)、[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)

### [ ] LED-04 · 配置白色租约及退出

- 状态：待做
- 动作：核对USB配置、授权网页配置、保存/退出/关闭和异常断线到期。
- 验收：约6秒慢脉冲；退出后恢复真实下层状态，未授权页面不能改灯。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：配置租约白色慢闪，过期后恢复当前网络状态。
- 还需验收：真实 USB、网页退出、未授权操作与异常断线。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [ ] LED-05 · 短信/未接电话两组跑马灯

- 状态：待用户
- 动作：短信黄→紫→黄→紫1.2秒；未接红→紫→红→紫1.2秒；都有时红→黄→紫→红→黄→紫1.8秒（2026-10-28用户改定配色）。
- 验收：最多每30秒一组；真实查看/确认后停止对应组，高优先级压制有效。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：未读和未接同时出现时按 1.8 秒序列播放，租约到期停止。
- 还需验收：配置过程中白灯压制真实未读提示的现场观察。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [ ] LED-06 · 已验证更新与升级紫色

- 状态：待做
- 动作：通过实际验证候选观察200ms/10秒紫闪，升级时约6秒紫色慢脉冲。
- 验收：只响应已验证包；确认/失败退出后清理，不拿GitHub新提交当可升级固件。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：合成状态下验证升级提示、紫闪时序和过期清理。
- 还需验收：已验签候选在实际升级和失败退出时的指示灯。
- 证据：[2026-12-29-sim-voice.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-voice.md)

### [x] LED-07 · 灯控权限与持久标记复验

- 状态：已完成
- 动作：核对固定sysfs、空能力、Core输入新鲜度、读取标记和换卡范围。
- 验收：不输出正文/号码；不误把旧代次历史当新未读，预算可追溯。
- 预计有效工时：0.5–1.5小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

## WEB · 日常网页与一键测试收尾

原计划收尾 · 7个动作 · 已完成4个

B线32步材料及主线日常/测试、回执和NAS面板保持；PR191补实际NKN状态/控制与配置器装配。Chrome合成验证不替代真实手机、热点、多端与视觉终验。

代码/资料：`crates/edge/src/web`、`tools/test-web-*.mjs`、`docs/frontend-vision.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/frontend-vision.md)

### [x] WEB-01 · 统一日常/测试/调试入口

- 状态：已完成
- 动作：梳理现有按钮和可见条件，首页只保留高频任务，复杂调试默认收起。
- 验收：用户能找到短信、电话、网络和一键测试，不需遍历大量按钮。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-test-center-assembly.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-test-center-assembly.md)、[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [x] WEB-02 · 统一操作回执与旧操作核对

- 状态：已完成
- 动作：覆盖刷新、登录过期、Unknown、只读查询和精确归档，保留操作ID。
- 验收：查询不被误当提交；未知结果不自动重拨/重发或清空记录。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-operation-receipts.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-operation-receipts.md)、[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [ ] WEB-03 · 手机窄屏与长中文布局

- 状态：进行中
- 动作：验证短信详情双栏、回收站、网络表单、虚拟键盘及通话中挂断入口。
- 验收：无横向溢出、正文可读、焦点和触控目标可用。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：四种窄屏、17 个页面、六套主题，长文本、弹窗平移及模拟挂断通过。
- 本轮实机：从试点两入口取得网页，隔离 Edge 回放 10 组布局，长中文及密码交互未见横向溢出。 四种手机宽度、六套主题的模拟页面通过。断线时禁用登录并显示重连按钮。
- 还需验收：仍需真实移动设备键盘、触控和焦点验证。
- 证据：[member-b-configurator.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-configurator.md)、[2026-12-29-sim-web.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-web.md)、[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)、[2026-12-29-382-daily.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-382-daily.md)、[2026-12-30-240-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-30-240-field.md)

### [ ] WEB-04 · 多端配对/撤销与证书交付

- 状态：进行中
- 动作：核对桌面/Android授权、被撤销身份、设备pin和可信HTTPS指引。
- 验收：不会暗中绕过证书；配对失败和设备离线有清晰提示。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：公钥变化、拒绝登录、离线和配对申请路径通过。
- 本轮实机：四台两种板型共 199 份资源与固件匹配。入口身份通过，跨来源均被拒绝。另在隔离回放中验证身份异常阻止登录。 1.240 在两种板型、四台设备确认，逐台核验双入口、身份、跨来源拒绝及 61 个页面资源。
- 还需验收：待真实跨端配对、撤权和证书交付。
- 证据：[2026-12-29-sim-web.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-web.md)、[2026-12-29-field-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-matrix.md)、[2026-12-29-238-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-238-field.md)、[2026-12-29-239-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-239-field.md)、[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)、[2026-12-30-240-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-30-240-field.md)

### [x] WEB-05 · 一键测试错误分支

- 状态：已完成
- 动作：把未注册、权限不足、麦克风拒绝、旧操作未决和停止动作呈现在同处。
- 验收：只有确需真人听音/输入时提示用户；停止最终状态准确。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-test-center-assembly.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-test-center-assembly.md)、[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [x] WEB-06 · 配置保存与服务真实状态

- 状态：已完成
- 动作：逐区核对网络/转发/扩展开关的保存、查询及超时状态。
- 验收：不以保存意图冒充进程已运行/已停止；凭据不回显。
- 预计有效工时：1–2小时
- 前置：FWD-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-offline-communications.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-communications.md)

### [ ] WEB-07 · 网页回归与实际可访问性终验

- 状态：待做
- 动作：覆盖键盘、读屏名称、对比度、缩放、后台恢复及所有现有网页测试。
- 验收：最终签名组网页资源一致；视觉和真实交互均留证据。
- 预计有效工时：1–2小时
- 前置：WEB-01、WEB-02、WEB-03、WEB-04、WEB-05、WEB-06
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

## STAB · 性能与长期稳定

原计划收尾 · 6个动作 · 已完成2个

STAB-03按负责人后来记录沿用用户接受的6.4小时样本，不冒称24小时。灯控资源短测、B线性能工具与跨环境失败诊断分别保留；72小时、等功能对照及整机性能仍缺。

代码/资料：`crates/core`、`crates/media`、`native/audio-alsa`、`docs/development-plan.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/PROGRESS-SCALE.md)

### [x] STAB-01 · 冻结预算与可复现负载

- 状态：已完成
- 动作：列出空闲、收件、通话、转发、远程连接各场景的测量方法与预算。
- 验收：用实际同功能负载比较，记录版本、环境和采样窗口。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-performance-window.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-performance-window.md)、[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [ ] STAB-02 · 启动/RSS/CPU/延迟/功耗基线

- 状态：进行中
- 动作：测当前最终候选的启动时长、空闲/峰值资源和请求/接音延迟，条件允许测功耗。
- 验收：真实样本和设备条件可复查；没有测量的功耗标未知。
- 预计有效工时：1–3小时
- 前置：STAB-01
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 本轮实机：试点网络代理含子进程 67.29 秒空闲短测平均占单核 18.55%。与原版 24.27% 的样本时长不同，保留长期性能验收。
- 还需验收：待最终候选的冷启动、通话峰值、接音延迟和功耗实测。
- 证据：[VALIDATION-LED-BUS-INSTALL-20261102.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-LED-BUS-INSTALL-20261102.md)、[member-b-performance-window.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-performance-window.md)、[2026-12-29-field-perf.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-perf.md)、[2026-12-29-238-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-238-field.md)、[2026-12-29-239-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-239-field.md)、[2026-12-29-382-daily.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-382-daily.md)、[2026-12-30-240-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-30-240-field.md)

### [x] STAB-03 · 24小时初步稳定性

- 状态：已完成
- 动作：运行合成业务/只读负载并保存资源曲线、日志增长、重连和错误计数。
- 验收：无崩溃、持续内存增长或队列失控；不自动发送真实短信。
- 预计有效工时：1–2小时；另有约24小时观测等待
- 前置：无跨动作硬依赖
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 证据：[VALIDATION-STAB03-PARTIAL-20261028.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-STAB03-PARTIAL-20261028.md)、[VALIDATION-DASHBOARD-REFRESH-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/VALIDATION-DASHBOARD-REFRESH-20261103.md)

### [ ] STAB-04 · 72小时组合稳定性

- 状态：进行中
- 动作：在合法测试负载下覆盖网络恢复、定时任务、月计量和可选服务开关。
- 验收：业务持续可用；故障可解释并修复，保留完整观测窗口。
- 预计有效工时：1–3小时；另有约72小时观测等待
- 前置：STAB-03
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 本轮实机：1.239 提前结束观测，约 3 小时 20 分，402 次 HTTPS 探测和 201 次状态采样无漏采。跳过完整 72 小时及跨月验收。
- 还需验收：按要求跳过长测，未验收跨月、长时网络恢复和服务切换。
- 证据：[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)、[2026-12-29-382-daily.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-382-daily.md)、[2026-12-30-240-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-30-240-field.md)

### [ ] STAB-05 · 旧系统等功能性能对照

- 状态：待做
- 动作：使用合法可恢复环境及相同场景对照，不为比较回刷生产旧系统。
- 验收：给出同功能的延迟/RSS/CPU差异，不用语言替代测量。
- 预计有效工时：2–4小时
- 前置：STAB-02
- 配合/条件：第二设备
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] STAB-06 · 资源回归阈值与发布报告

- 状态：待做
- 动作：把可重复的回归阈值接CI/测试工具，记录长测结果及剩余风险。
- 验收：结论只覆盖真实样本；短样本不冒充长期统计。
- 预计有效工时：1–2小时
- 前置：STAB-04、STAB-05
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## SEC · 权限、接口与依赖审查

原计划收尾 · 7个动作 · 已完成5个

核心权限、隔离与失败矩阵已有代码证据；PR191新增候选入口仍默认关闭。完整攻击面、Root/密码协议/依赖审批与最终安全结论保持待审，不以隔离测试替代正式审计。

代码/资料：`crates/auth`、`crates/policy`、`crates/wire`、`firmware/system`、`Cargo.lock`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/development-plan.md)

### [x] SEC-01 · 整理完整攻击面与权限表

- 状态：已完成
- 动作：列出HTTP/IPC/GATT、固定Root动作、身份/密钥、媒体和文件写入路径。
- 验收：每个入口都有实际调用者、scope、资源上限及撤销路径。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-security-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-security-matrix.md)、[2026-12-29-offline-security.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-security.md)

### [x] SEC-02 · 鉴权/跨线路/重放矩阵

- 状态：已完成
- 动作：覆盖Owner/委派/撤销/过期/并发与restore realm、SIM代次及操作重放。
- 验收：所有越权失败路径有测试；不新增绕过Core的管理入口。
- 预计有效工时：2–4小时
- 前置：SEC-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-security-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-security-matrix.md)、[2026-12-29-next-auth.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-auth.md)

### [ ] SEC-03 · Root单元与最小权限复核

- 状态：进行中
- 动作：核对用户、能力、目录、设备、地址族、polkit、credential及整组停止。
- 验收：新服务无多余Root常驻或任意NET_ADMIN；实际进程属性留证。
- 预计有效工时：1–3小时
- 前置：SEC-01
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 本轮实机：试点两轮复核 14 个单元、23 个线程。发现 SIM PIN 服务可写固件目录。候选只读挂载和密钥隔离已通过本地 systemd 测试。 四台的 SIM PIN 服务已更新。试点实机核对固件目录只读及密钥目录隔离，未更改 SIM PIN。
- 还需验收：待实机复查权限、运行目录、物理串口及蓝牙。
- 证据：[2026-12-29-field-sec.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-sec.md)、[2026-12-29-fix-priv.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-fix-priv.md)、[2026-12-29-fix-wifi.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-fix-wifi.md)、[2026-12-29-fix-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-fix-field.md)、[2026-12-29-238-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-238-field.md)、[2026-12-29-maint-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-maint-field.md)、[2026-12-29-239-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-239-field.md)、[2026-12-29-381-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-381-field.md)、[2026-12-30-240-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-30-240-field.md)

### [x] SEC-04 · 秘密与公开产物扫描

- 状态：已完成
- 动作：审查日志、错误、UI、备份索引、Actions产物和发布包。
- 验收：无私钥、Wi-Fi口令、SIM标识、号码或短信原文进入公开产物。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-public-artifact-scan.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-public-artifact-scan.md)、[2026-12-29-offline-security.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-security.md)

### [x] SEC-05 · 依赖、许可证与供应链

- 状态：已完成
- 动作：核对锁定版本、通告、来源、AGPL义务、Go/NKN及Native第三方许可。
- 验收：可追踪SBOM/许可证清单；不能声称依赖已全部Rust重写。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-managed-sdk-engine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-managed-sdk-engine.md)、[2026-12-29-offline-security.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-security.md)、[2026-12-29-four-security.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-four-security.md)

### [x] SEC-06 · 有界输入和协议模糊测试

- 状态：已完成
- 动作：覆盖HTTP/IPC/配置/短信/媒体/蓝牙帧的大小、深度、超时和资源限制。
- 验收：恶意输入不导致无限分配/阻塞或授权旁路；失败可复现。
- 预计有效工时：2–5小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-security.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-security.md)

### [ ] SEC-07 · 最终修复与安全结论

- 状态：待做
- 动作：修复高风险问题，逐项核验真正解决与待接受限制。
- 验收：带精确SHA的报告；未解决重要问题不包装为正式发行通过。
- 预计有效工时：1–3小时
- 前置：SEC-02、SEC-03、SEC-04、SEC-05、SEC-06
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## REL · 第二台与正式发布验收

原计划收尾 · 6个动作 · 已完成2个

main同源13程序和未签名6载荷只是交付材料；精确源码、许可、签名、正式安装、第二设备与完整验收矩阵继续保留，不能将开发系统或构建通过写成通用发行。

代码/资料：`docs/development-plan.md`、`docs/HANDOFF.md`、`tools/recovery`、`firmware/system`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/development-plan.md)

### [x] REL-01 · 冻结支持矩阵与发行候选

- 状态：已完成
- 动作：明确板型、运营商、SIM、网络方式和已交付扩展，固定候选SHA。
- 验收：每个声明有证据，未知/不支持明确标出；手机原生App不在首版范围。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-release.md)

### [ ] REL-02 · 第二根同型号首次安装

- 状态：待做
- 动作：在另一根设备上验证刷写、首次认领、配网、收件和电话/音频。
- 验收：无本机私有依赖或预置Owner；恢复路径可用。
- 预计有效工时：2–4小时
- 前置：UPD-09、AP-11
- 配合/条件：第二设备、用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] REL-03 · 第二设备恢复复验

- 状态：待做
- 动作：使用对应设备备份和相同恢复工具，核对唯一身份和保护区。
- 验收：不交叉恢复设备秘密；完整恢复与正常返回留证。
- 预计有效工时：1–3小时
- 前置：REL-02、REC-05
- 配合/条件：第二设备、用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] REL-04 · 逐项最终验收与缺陷收口

- 状态：待做
- 动作：对开发计划13.2/13.3、扩展清单和本台账逐项审计，不以全绿CI代替实机。
- 验收：每项有实现/交付/验收证据，未通过项保持未完成。
- 预计有效工时：2–4小时
- 前置：CALL-10、SMS-09、NAS-08、UPD-10、SEC-07、STAB-06
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [x] REL-05 · 用户/维护/升级手册与发行包

- 状态：已完成
- 动作：整理单页入门、故障排查、签名核验、刷写/恢复和升级限制及许可证。
- 验收：可下载产物可验证，普通用户步骤明确，不需翻私有一次性脚本。
- 预计有效工时：1–3小时
- 前置：REL-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-next-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-release.md)

### [ ] REL-06 · 最终100%审计与交接

- 状态：待做
- 动作：核对原P0–P7及X1/X2/X3/BLE，保存准确版本、范围、测试与接手入口。
- 验收：全部明确范围有实际证据；不能因用尽预算、写了计划或阶段完成宣称100%。
- 预计有效工时：1–2小时
- 前置：REL-03、REL-04、REL-05、FWD-22、NKN-11、STAT-09、BLE6-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## NKN · NKNGuard原生远程接入

新增扩展 · 11个动作 · 已完成8个

实际Go SDK引擎和固定Root候选PR184、有限Core/媒体桥PR178已合并；PR191的真实状态/控制及隔离组合已由负责人合并。默认关闭，ARM交叉构建不等于ARM运行，公开网络与正式安装未验收。

代码/资料：`docs/FEATURE-EXTENSIONS-2026-10-24.md`、`crates/compat`、`firmware/system`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/FEATURE-EXTENSIONS-2026-10-24.md)

### [x] NKN-01 · 冻结上游与最小接入契约

- 状态：已完成
- 动作：核对c32952d源码/许可/配置，圈定需要的NKN、DHT、成员与WireGuard功能。
- 验收：区分复用Go引擎与Rust实现；接口无任意shell/路由控制。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-managed-sdk-engine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-managed-sdk-engine.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] NKN-02 · ARM64离线构建与依赖清单

- 状态：已完成
- 动作：固定Go/NKN依赖，构建受限Linux程序并验证元数据、ELF和许可证。
- 验收：可复现构建，无NAS/Android依赖，不混入上游私有密钥。
- 预计有效工时：2–4小时
- 前置：NKN-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-managed-sdk-engine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-managed-sdk-engine.md)、[2026-12-29-next-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-nkn.md)

### [x] NKN-03 · TUN/WireGuard与固定Root助手

- 状态：已完成
- 动作：离线核对内核/用户态能力，设计固定接口、地址、路由和过滤动作。
- 验收：普通信令进程无任意NET_ADMIN；默认不改默认路由或充当LAN出口。
- 预计有效工时：2–5小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-managed-root-provider.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-managed-root-provider.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] NKN-04 · Rust监督与独立开关

- 状态：已完成
- 动作：加入低权限进程、资源预算、启动/停止回执、有限重连和空闲关闭。
- 验收：关闭真停完整进程组；转发/统计三个开关不隐式互相启用。
- 预计有效工时：2–4小时
- 前置：NKN-02、NKN-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-managed-root-provider.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-managed-root-provider.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-six-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-nkn.md)

### [x] NKN-05 · 成员证明、配对与撤销

- 状态：已完成
- 动作：复用签名成员证明并映射到现有Core权限，不创建第二Owner库。
- 验收：仅建隧道不授予业务权限，撤销与重放失败路径可验证。
- 预计有效工时：2–4小时
- 前置：NKN-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-bound-sessions-and-core-routing.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-bound-sessions-and-core-routing.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-next-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-nkn.md)

### [x] NKN-06 · 仅路由获准设备服务

- 状态：已完成
- 动作：把远程HTTPS/必要信令接到明确虚拟地址及端口，保持设备pin。
- 验收：不允许任意LAN/客户端转发，不因失败启用普通蜂窝APN。
- 预计有效工时：1–3小时
- 前置：NKN-03、NKN-05
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-bound-sessions-and-core-routing.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-bound-sessions-and-core-routing.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-six-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-nkn.md)

### [x] NKN-07 · 状态、延迟与一键诊断页

- 状态：已完成
- 动作：展示直连/中继/DHT/不可达、收发量、延迟及有限错误。
- 验收：状态来自真实引擎；本地邻居数不冒充用户数。
- 预计有效工时：1–3小时
- 前置：NKN-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-five-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-five-nkn.md)

### [ ] NKN-08 · 真实外网直连与中继

- 状态：待做
- 动作：在获准外网对端验证连接、认证、NKN中继与DHT路径及撤销。
- 验收：对端真实互通；不同路径分开验收，不以本机loopback代替。
- 预计有效工时：2–4小时
- 前置：NKN-06、NKN-07
- 配合/条件：外网对端
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] NKN-09 · 弱设备并发与断线恢复

- 状态：待做
- 动作：在棒子上记录长连接CPU/RSS、路由恢复和电话并发。
- 验收：资源上限有效；电话/短信不被后台连接挤占。
- 预计有效工时：1–3小时
- 前置：NKN-08
- 配合/条件：代理实机
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [x] NKN-10 · 签名交付与故障回选

- 状态：已完成
- 动作：将引擎、Rust适配和有限Root材料纳入现有可信交付流程。
- 验收：无第二套无签名更新器或管理后门；失败可回到兼容组。
- 预计有效工时：2–4小时
- 前置：NKN-04、UPD-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-five-release.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-five-release.md)

### [ ] NKN-11 · 用户流程及终验

- 状态：待做
- 动作：整理如何开启/关闭、加入获准成员、复制诊断和远程权限解释。
- 验收：真实外网与资源/撤销测试有证据，明确Go组件来源和支持边界。
- 预计有效工时：1–2小时
- 前置：NKN-08、NKN-09、NKN-10
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## STAT · NKN近期活跃安装统计

新增扩展 · 9个动作 · 已完成8个

独立统计身份、持久单提交状态机和关闭引用管理已有交付；PR191补真实SDK/共享Root组合候选。默认关闭，公开主题/授权、链上实际提交/确认与真实关闭无PID仍须验收。

代码/资料：`docs/FEATURE-EXTENSIONS-2026-10-24.md`、`upstream:pkg/usagestats`、`upstream:internal/app/usage.go`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/FEATURE-EXTENSIONS-2026-10-24.md)

### [x] STAT-01 · 协议/主题/窗口冻结

- 状态：已完成
- 动作：核对24小时/30天/90天窗口及真实链参数，定义RustSimHub独立主题。
- 验收：不混用nknguard/NasSimHub主题；显示近期活跃安装估计，不称自然人数。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] STAT-02 · 独立统计密钥与持久状态

- 状态：已完成
- 动作：做域分离密钥和重启状态；与Owner/SIM/通信主密钥隔离。
- 验收：不公开主身份；说明假名化关联性，恢复/重启不重复签到。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] STAT-03 · 链上订阅与确认实现

- 状态：已完成
- 动作：复用经审查的参考逻辑，加入超时、确认、退避和时间回拨处理。
- 验收：确认后才记成功；超时/失败有准确状态，不无限提交。
- 预计有效工时：2–4小时
- 前置：STAT-01、STAT-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-next-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-nkn.md)

### [x] STAT-04 · 人数查询与缓存

- 状态：已完成
- 动作：实现有限RPC读取、最近成功时间、缓存和离线未知状态。
- 验收：错误不显示0；查询不要求常驻信令会话。
- 预计有效工时：1–2小时
- 前置：STAT-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[2026-12-29-next-nkn.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-nkn.md)

### [x] STAT-05 · 独立隐私开关与公开字段说明

- 状态：已完成
- 动作：Owner开启前说明统计公钥/主题/时间及RPC出口可见性，默认关闭。
- 验收：不上传短信、号码、联系人、SIM/硬件标识、SSID或个人流量。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[2026-12-29-offline-network.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-network.md)

### [x] STAT-06 · 关闭后的任务/共享引擎管理

- 状态：已完成
- 动作：停止签到和自动查询；没有其他使用者时释放相关后台进程。
- 验收：与X1/X2解耦；停用不承诺立即删除仍在链上有效的历史订阅。
- 预计有效工时：1–3小时
- 前置：STAT-03、STAT-04、STAT-05
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-six-stats.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-stats.md)、[2026-12-29-six-control.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-control.md)

### [x] STAT-07 · 失败、到期和隔离测试

- 状态：已完成
- 动作：覆盖主题串用、密钥串用、重启、确认失败、过期、离线与时间变化。
- 验收：无隐式AlwaysEnabled或普通数据探测；失败结果准确。
- 预计有效工时：1–3小时
- 前置：STAT-06
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-stats-state-machine.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-a-stats-state-machine.md)、[2026-12-29-five-stats.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-five-stats.md)

### [x] STAT-08 · 获准后的真实NKN试验

- 状态：已完成
- 动作：在说明公开字段后取得Owner实际开启，测试有限签到、确认和计数。
- 验收：实际链上确认可核实；不把本地模拟当真实人数，未授权不先签到。
- 预计有效工时：1–2小时
- 前置：STAT-07
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 模拟已测：模拟跨日重组后重新打开，仅查询原周期和摘要。
- 本轮实机：4 台 1.237 设备的 12 笔订阅交易均在 NKN 主网核对入块，三窗口有效订阅数为 6、8、8。
- 证据：[2026-12-29-field-stat.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-stat.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] STAT-09 · 统计页面、关闭验收与文档

- 状态：进行中
- 动作：展示窗口/更新时间/未知/开关，并验证关闭后不新增签到。
- 验收：用户清楚统计含义与公开性；原通信功能不受影响。
- 预计有效工时：1–2小时
- 前置：STAT-08
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件
- 本轮实机：实机 NKN 正常查询 10/10 成功，均为官方节点，耗时 2.781–3.328 秒，未见 503。 定时器在新 Core 启动后自然执行成功。
- 还需验收：尚需经真实所有者关闭参与，跨续订周期验证无新增签到并复核通信。
- 证据：[2026-12-29-field-stat.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-field-stat.md)、[2026-12-29-fix-count.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-fix-count.md)、[2026-12-29-fix-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-fix-field.md)、[2026-12-29-238-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-238-field.md)、[2026-12-29-maint-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-maint-field.md)、[2026-12-29-239-field.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-239-field.md)

## BLE0 · BLE · 板级可行性

新增扩展 · 4个动作 · 已完成2个

本板HCI、外设广播和GATT能力仍需独立硬件授权核验；已有软件候选和同家族规格均不代表本棒子可用。

代码/资料：`docs/ble`、`tools/rootfs/kernel`、`firmware/system`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [x] BLE0-01 · 离线能力矩阵

- 状态：已完成
- 动作：核对固定内核/DTB/固件/BlueZ来源及启动记录。
- 验收：HCI、LE Peripheral、Advertising、GATT、RF逐项有来源，未知保留未知。
- 预计有效工时：1–2小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-ble.md)

### [x] BLE0-02 · 准备只读硬件检查清单

- 状态：已完成
- 动作：列清具体查询、授权边界、备份与失败退出，不加载驱动或修改NV。
- 验收：可供用户审核，未单独授权前不为BLE访问生产设备。
- 预计有效工时：0.5–1小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-ble.md)

### [ ] BLE0-03 · 获准后的HCI/GATT/RF核验

- 状态：待做
- 动作：单独授权后检查真实能力与必要外设测试。
- 验收：真实广播/GATT可验证；不支持时提交明确技术决策，不伪称已实现。
- 预计有效工时：1–3小时
- 前置：BLE0-01、BLE0-02
- 配合/条件：单独BLE授权
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] BLE0-04 · 固定支持矩阵与降级入口

- 状态：待做
- 动作：确定Windows/Android支持方式，记录不支持的平台和硬件前提。
- 验收：不把iPhone Web Bluetooth或未验证天线能力写成可用。
- 预计有效工时：0.5–1小时
- 前置：BLE0-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## BLE1 · BLE · 加密GATT协议

新增扩展 · 4个动作 · 已完成4个

有限帧、pin与安全绑定已有离线代码；PR191补实际Noise/WASM应用候选互操作。正式协议/密码审核和蓝牙真机仍缺，不开放通用命令、短信/电话或OTA。

代码/资料：`docs/ble`、`planned:crates/ble`、`planned:configurator`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [x] BLE1-01 · UUID、帧和资源限制

- 状态：已完成
- 动作：固定版本化GATT UUID、消息类型、分片/重组、长度、单会话和超时。
- 验收：恶意/超长/乱序帧有确定失败，不无限缓存。
- 预计有效工时：1–3小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-ble.md)

### [x] BLE1-02 · 标准密钥协商与身份签名

- 状态：已完成
- 动作：选择可互操作的ECDH/HKDF/AEAD，绑定设备pin、会话转录和恢复公钥。
- 验收：不发明密码原语；密钥域、nonce与重放处理可审查。
- 预计有效工时：2–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-offline-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-ble.md)

### [x] BLE1-03 · Rust/浏览器跨语言向量

- 状态：已完成
- 动作：实现双方加解密、签名验证和失败向量。
- 验收：固定向量互操作；篡改、旧会话、错误设备pin拒绝。
- 预计有效工时：2–4小时
- 前置：BLE1-01、BLE1-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-next-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-ble.md)

### [x] BLE1-04 · 协议审查与版本文档

- 状态：已完成
- 动作：冻结允许命令及升级兼容，不开放任意配置或业务读取。
- 验收：所有入口有权限/状态/大小限制，附互操作证据。
- 预计有效工时：1–2小时
- 前置：BLE1-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[2026-12-29-six-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-ble.md)

## BLE2 · BLE · Core恢复授权

新增扩展 · 4个动作 · 已完成2个

原恢复身份/撤销、schema9与Core有限事务保持；PR191新增同Auth/Store的恢复listener及真实UID查询。匿名不能接管；原D恢复actor准入竞争仍单独待修，真实无USB切网未验收。

代码/资料：`crates/auth`、`crates/policy`、`crates/wire`、`crates/core/src/network_trial`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [x] BLE2-01 · 恢复公钥注册与撤销

- 状态：已完成
- 动作：增加最近Owner授权、独立wifi.recovery能力、generation和撤销。
- 验收：不导出Owner私钥，不复用匿名首次认领窗口。
- 预计有效工时：2–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-core-recovery-t5-results.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-core-recovery-t5-results.md)、[2026-12-29-offline-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-offline-ble.md)

### [x] BLE2-02 · 强类型可信BLE通道

- 状态：已完成
- 动作：新增受限IPC/SO_PEERCRED和类型化来源，绑定恢复会话与请求。
- 验收：不是前端传channel=ble即可绕过USB栅栏；普通USB逻辑不变。
- 预计有效工时：2–4小时
- 前置：BLE2-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-core-recovery-t5-results.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-core-recovery-t5-results.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-next-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-next-ble.md)

### [ ] BLE2-03 · 无USB Wi-Fi事务接线

- 状态：待做
- 动作：在开始/确认/保存均复核授权、网络锁、电话状态和回退记录。
- 验收：合法恢复身份无USB通过；未认证/过期/撤销全部拒绝。
- 预计有效工时：2–4小时
- 前置：BLE2-02、AP-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 模拟已测：复验断连或撤权前后的确认与补偿，公共入口仍保持关闭。
- 还需验收：AP-03 完成后核验无 USB 恢复接入和过期拒绝。
- 证据：[member-d-core-recovery-t5-results.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-core-recovery-t5-results.md)、[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] BLE2-04 · 恢复与并发失败矩阵

- 状态：待做
- 动作：覆盖撤销、重放、断连、Core退出、Wi-Fi错误密码和并发网页配置。
- 验收：同一Core唯一事务；Unknown先查，不能创建第二业务库。
- 预计有效工时：1–3小时
- 前置：BLE2-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 模拟已测：竞争事务只能认领一次，重开后查询未知结果不再提交。
- 还需验收：BLE2-03 完成后按实际恢复入口验证同一事务及取消矩阵。
- 证据：[member-d-core-recovery-t5-results.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-core-recovery-t5-results.md)、[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

## BLE3 · BLE · 低权限设备服务

新增扩展 · 4个动作 · 已完成4个

D线GATT/service、真实UID Core端口及安全恢复整合集中PR170；162已被其完整包含并关闭。既有PR191候选入口保留，各自固定路径及默认关闭；真实射频、正式Root装配和完整生产预算未验收。

代码/资料：`planned:crates/ble`、`firmware/system`、`docs/ble`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [x] BLE3-01 · BlueZ GATT/广播适配

- 状态：已完成
- 动作：实现有限BlueZ D-Bus注册/撤销、连接生命周期和单会话预算。
- 验收：Mock BlueZ可复现成功/失败/重启，错误不拖垮Core。
- 预计有效工时：2–5小时
- 前置：BLE1-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-bluez-gatt-callbacks.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-bluez-gatt-callbacks.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-five-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-five-ble.md)

### [x] BLE3-02 · 限权IPC与Core绑定

- 状态：已完成
- 动作：把经过认证的有限恢复命令接到Core，核对真实UID和会话。
- 验收：不能读取短信/电话/identity seed，不能任意调用网络或文件API。
- 预计有效工时：2–4小时
- 前置：BLE2-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-bluez-gatt-callbacks.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-bluez-gatt-callbacks.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-six-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-ble.md)

### [x] BLE3-03 · 服务单元与开关预算

- 状态：已完成
- 动作：设置低权限用户、资源/设备/地址族限制与缺硬件降级。
- 验收：关闭清理广播/会话，无任意Root常驻；缺BLE时Core可正常启动。
- 预计有效工时：1–3小时
- 前置：BLE3-01、BLE3-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-four-ble.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-four-ble.md)

### [x] BLE3-04 · 恶意帧/断连/崩溃测试

- 状态：已完成
- 动作：覆盖帧洪泛、连接抢占、服务退出及BlueZ重启。
- 验收：资源有界、凭据不泄露、旧会话不可复用，Wi-Fi事务按约定回退。
- 预计有效工时：1–3小时
- 前置：BLE3-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-d-pr170-main-sync-20261103.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-d-pr170-main-sync-20261103.md)、[2026-12-29-ble04-gatt.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-ble04-gatt.md)、[2026-12-29-ble04-frames.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-ble04-frames.md)、[2026-12-29-ble04-process.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-ble04-process.md)、[2026-12-29-ble04-wifi.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-ble04-wifi.md)

## BLE4 · BLE · 网页与离线PWA

新增扩展 · 4个动作 · 已完成1个

静态配置器、确认/取消、缓存和布局已有B线材料；PR191补实际WASM/安全backend及限定CSP/PWA装配。Chromium隔离互操作通过，不代表Windows/Android真实蓝牙或Wi-Fi验收。

代码/资料：`planned:configurator`、`docs/ble`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [x] BLE4-01 · 连接与可信设备pin界面

- 状态：已完成
- 动作：实现原生设备选择、pin核验、独立非导出恢复密钥和明确的平台提示。
- 验收：网页不存Owner私钥；未提前绑定的浏览器不能成为Owner。
- 预计有效工时：2–4小时
- 前置：BLE1-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-b-configurator.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-configurator.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-six-web.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-six-web.md)

### [ ] BLE4-02 · 状态与Wi-Fi确认/取消

- 状态：待做
- 动作：加入有限状态、输入、试连、保存、取消与结果不明查询。
- 验收：只发有限协议命令；重复点击/刷新/断连不自动重提配置。
- 预计有效工时：2–4小时
- 前置：BLE4-01、BLE2-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 模拟已测：配置器模拟取消、确认、刷新和迟到回执，不自动重交。
- 还需验收：BLE2-03 后联调完整接入与重连。
- 证据：[member-b-configurator.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/member-b-configurator.md)、[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] BLE4-03 · PWA静态缓存与离线升级

- 状态：待做
- 动作：首次联网缓存静态公开资源，验证相对路径、版本切换和离线打开。
- 验收：缓存不含口令/会话秘密；升级不破坏设备pin与恢复身份。
- 预计有效工时：1–3小时
- 前置：BLE4-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 模拟已测：配置器更新准入测试覆盖旧会话、并发点击和存储变化。
- 还需验收：BLE4-02 后核对实际离线缓存和升级时身份保留。
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)、[2026-12-29-sim-matrix.md](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/deliveries/2026-12-29-sim-matrix.md)

### [ ] BLE4-04 · Windows/Android模拟接线与布局

- 状态：待做
- 动作：用合成GATT测试加密/分片/权限失败，检查手机和键盘可用性。
- 验收：无真实蓝牙也可重现全流程；平台不支持时准确说明。
- 预计有效工时：1–3小时
- 前置：BLE4-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)

## BLE5 · BLE · 配置器公开发布

新增扩展 · 3个动作 · 已完成0个

实际公开看板位于RustSimHub-progress仓库。配置器冻结的RustSimHub/configurator路径与发布组合仍须主线统一审核；PR191只有离线静态候选，本轮不发布或改变配置器基路径。

代码/资料：`planned:configurator`、`.github/workflows/progress-pages.yml`、`docs/ble`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [ ] BLE5-01 · 独立路由与构建契约

- 状态：待做
- 动作：固定/configurator/路径及静态产物列表，保留进度看板和现有Rust CI。
- 验收：同仓库Pages不被另一条发布流覆盖；不发布私有材料。
- 预计有效工时：1–2小时
- 前置：BLE4-04
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告
- 证据：[member-a-product-providers-complete.md](https://github.com/Viper-Boss/RustSimHub/blob/29ba539f0ea38418970526394372e80e4a5d38b1/docs/deliveries/member-a-product-providers-complete.md)

### [ ] BLE5-02 · 真实Pages配置器部署

- 状态：待做
- 动作：扩展统一Pages产物，发布HTTPS配置页并核对实际Actions结果。
- 验收：真实URL可打开才算上线；GitHub不充当设备后端。
- 预计有效工时：0.5–1.5小时
- 前置：BLE5-01
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] BLE5-03 · 发布/离线手册

- 状态：待做
- 动作：整理提前绑定恢复身份、缓存PWA、权限及失败恢复步骤。
- 验收：Windows/Android用户可按步骤使用，限制与实际支持一致。
- 预计有效工时：0.5–1.5小时
- 前置：BLE5-02
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## BLE6 · BLE · 真机互操作与恢复

新增扩展 · 4个动作 · 已完成0个

真实BLE与无USB/Wi-Fi中断恢复仍待单独授权及目标板/手机矩阵；已有隔离组合不替代射频、现场恢复或人工验收，不改NV/分区/旧所有权。

代码/资料：`docs/ble`、`planned:crates/ble`、`planned:configurator`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/ble/README.md)

### [ ] BLE6-01 · 单独授权与恢复窗口

- 状态：待做
- 动作：准备明确的广播/GATT/配网步骤、备份、原业务核对和退出方案。
- 验收：获授权后才操作生产BLE；不把旧广泛调试许可当本项批准。
- 预计有效工时：0.5–1小时
- 前置：BLE0-04、BLE3-04
- 配合/条件：单独BLE授权
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] BLE6-02 · Windows与Android真实互操作

- 状态：待做
- 动作：核验两类浏览器的选择器、身份、加密会话、分片和Wi-Fi事务。
- 验收：实际两平台能完成授权配网；不是模拟接口的截图。
- 预计有效工时：1–3小时
- 前置：BLE6-01、BLE5-03
- 配合/条件：单独BLE授权、用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] BLE6-03 · 无USB/断网恢复与失败回退

- 状态：待做
- 动作：覆盖错误密码、断连、撤销及冲突事务，保留当前Owner/证书/短信/电话。
- 验收：恢复后回到HTTPS管理；失败不接管设备、不激活蜂窝数据。
- 预计有效工时：1–3小时
- 前置：BLE6-02
- 配合/条件：单独BLE授权、用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

### [ ] BLE6-04 · BLE完整证据与交接

- 状态：待做
- 动作：汇总HCI/RF、加密、权限、Windows/Android和PWA/Pages证据。
- 验收：各层独立通过；未知能力不填支持，原核心功能回归正常。
- 预计有效工时：1–2小时
- 前置：BLE6-03
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## POWER · 已搁置 · 关机/PMIC/SMD

搁置 / 按需 · 3个动作 · 已完成0个

按用户要求暂时搁置，不自动恢复内核/PMIC实验；保留后续研究动作。

代码/资料：`docs/POWEROFF-SHAREABLE-BRIEF-2026-10-23.md`、`tools/rootfs/kernel`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/POWEROFF-SHAREABLE-BRIEF-2026-10-23.md)

### [ ] POWER-01 · 匹配vmlinux与SMD崩溃定位

- 状态：已搁置
- 动作：以后恢复研究时用匹配DWARF还原确切循环和调用栈，区分假设与证据。
- 验收：不以加NULL判断或不再复现当UAF修复证据。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] POWER-02 · PON原因只读与准确boot归属

- 状态：已搁置
- 动作：审查模块真实内核编译、引用/寄存器副作用，准备正确那次boot的记录。
- 验收：未授权前不加载；不把人工拔插后的原因当关机返回原因。
- 预计有效工时：2–6小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] POWER-03 · 安全关机验证与内核修复

- 状态：已搁置
- 动作：待独立维护计划后再做一次关机/USB供电/看门狗/SMD对照。
- 验收：真实停机/恢复证据齐全后才称修复，不干扰当前功能交付。
- 预计有效工时：3–10小时
- 前置：无跨动作硬依赖
- 配合/条件：用户配合
- Claude离线接手：可协助代码审查；本动作完整验收含实机/外部条件

## LATER · 按需扩展 · 更多转发渠道

搁置 / 按需 · 6个动作 · 已完成0个

首批Webhook/Bark/Telegram/邮件之后，以下按需求排期；不在当前首批交付分母中。

代码/资料：`crates/forwarder`、`docs/FEATURE-EXTENSIONS-2026-10-24.md`

[范围来源](https://github.com/Viper-Boss/RustSimHub/blob/main/docs/FEATURE-EXTENSIONS-2026-10-24.md)

### [ ] LATER-01 · 钉钉适配与验收

- 状态：已搁置
- 动作：明确配置与机器人签名、时间戳、请求大小及错误回执；先做夹具，再使用获准目标合成验收。
- 验收：开关独立、关闭无对应请求；不绕过总开关或Unknown防重。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] LATER-02 · 企业微信适配与验收

- 状态：已搁置
- 动作：明确配置与Webhook或获准应用接口、消息编码和错误回执；先做夹具，再使用获准目标合成验收。
- 验收：开关独立、关闭无对应请求；不绕过总开关或Unknown防重。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] LATER-03 · 飞书适配与验收

- 状态：已搁置
- 动作：明确配置与机器人签名、消息结构及频率限制；先做夹具，再使用获准目标合成验收。
- 验收：开关独立、关闭无对应请求；不绕过总开关或Unknown防重。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] LATER-04 · Server酱适配与验收

- 状态：已搁置
- 动作：明确配置与有限API、凭据存储及回执含义；先做夹具，再使用获准目标合成验收。
- 验收：开关独立、关闭无对应请求；不绕过总开关或Unknown防重。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] LATER-05 · PushPlus适配与验收

- 状态：已搁置
- 动作：明确配置与token、主题配置、错误映射及有界请求；先做夹具，再使用获准目标合成验收。
- 验收：开关独立、关闭无对应请求；不绕过总开关或Unknown防重。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

### [ ] LATER-06 · 短信再转发到手机号适配与验收

- 状态：已搁置
- 动作：明确配置与独立开关、唯一SMS提交、次数预算和环路防护；先做夹具，再使用获准目标合成验收。
- 验收：开关独立、关闭无对应请求；不绕过总开关或Unknown防重。
- 预计有效工时：1–4小时
- 前置：无跨动作硬依赖
- 配合/条件：可由代理继续离线推进
- Claude离线接手：可以；仍须提供SHA与本地验证报告

## 估算口径与当前约束

每动作最少/最多有效工时相加；台账加权率按冻结的工时中值计算，完成才计入。原固件81.5%按固定P0–P7里程碑，不与新增范围混算。

首次粗估，完成更多动作后按实耗校准

- 原卡普通数据保持关闭；需要蜂窝实测时先换卡。
- 短信发送授权已消费，新增真实发送需另获号码、内容和次数。
- 真人听音、拔插、第二设备及BLE单独授权按对应任务通知。
- 关机/PMIC/SMD继续搁置；手机原生App不在首版范围。
