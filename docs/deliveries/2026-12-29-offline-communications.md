# 通信、灯控与网页的 10 项离线验收

日期为 2026-12-29。核对依据为 `docs/progress/progress.json` 的 work 和 acceptance，以及 `docs/team/roster.json`、`docs/team/offline-ownership.json` 和 B、D、离线 A 任务书。逐项核对已有交付和当前集成结果，本次建议 10 项按原离线条件销项。真实运营商、设备和用户体验验收仍按各自任务记录。固定里程碑维持 **81.5%**。

开始核对时的提交为 `a4db84dc592c8ebafa2d8a091f011f595d552822`。切分支后的基线为 `2285f2546684f90e8fd0f7de499af39a7835d626`。用 `git rev-parse '<提交>^{tree}'` 核对，两者的树均为 `0a4632041244d3a4a4393350d2ab8bc587cc9b9c`。本轮新增网页修正和测试，Rust 与灯控单元的结果对应上述基线。

## 短信、电话与灯控

| 动作 | 已核实的实现与失败路径 | 建议和边界 |
|---|---|---|
| SMS-02 | `crates/storage/src/inbox_recovery_tests.rs` 覆盖墓碑跳页、外库或无效游标、失败后重开和原 ID。前端 `crates/edge/src/web/event-sync.js` 先校验顺序，刷新视图成功后才提交游标。event-sync 和 workspace-events 用例覆盖重复或乱序、断线重取、刷新失败、旧异步回复、跨页 37 条和每批 256 条。 | 销项。短信和电话权限、游标独立。未进行真实设备长期离线测试。 |
| SMS-03 | `crates/core/src/observer/checks/content.rs` 向实际 MM 属性解码器传入中文、组合字符、表情、空正文、二进制、4096 和 4097 字节、未完成状态、非法 PduType、混合及缺失或错型属性。异常不写入部分正文，也不推进事件头。`crates/storage/src/inbox_content_tests.rs` 和 `crates/core/src/authenticated/tests/a3_sms_views.rs` 覆盖重开与 IPC 视图。 | 销项。按 D-05，分片重组和原始 PDU 解码由 ModemManager 负责。本项目只验其暴露的状态、PDU 类型和解码后字段。前端分段为估算，真实空口分片和计费未测。 |
| SMS-04 | `crates/core/src/observer/checks/a3_sms.rs` 在私有 D-Bus 的 Create 和 Send 分别返回 MemoryFull，重复核对时 Create 共一次，Send 分别为零次或一次。`observer/checks/lifecycle.rs`、`observer/checks.rs` 和 `observer/sources.rs` 覆盖失联、列表失败、路径复用、旧读取迟到、代次恢复与已确认行保留。 | 销项。未写满真实 SIM，未访问系统总线。 |
| SMS-06 | `crates/storage/src/outgoing_recovery_tests.rs` 验证事务失败、六处子进程退出、恢复后隔离旧 prepared、已提交回执保留。`crates/core/src/observer/checks/sender_recovery.rs` 用原操作 ID 核对 Unknown，禁止再次创建或发送。另跑 `crates/storage/src/outgoing_recovery_tests/enospc.rs`，在准备、开始、绑定、发放许可、确认五处验证 SQLite Full、游标、原 ID 与许可唯一性。 | 销项。实际磁盘满只发生在隔离的临时文件系统。没有设备断电或运营商发送。 |
| CALL-08 | `crates/storage/src/calls.rs` 与 `call_reobserve_tests.rs` 按来源和代次识别对象。同一终止对象并发观察保留同一 ID。掉线及重开后重观察一次，事件数从 2 到 3，重复四次仍为 3。不同后端实例或 SIM 保留独立历史。`crates/core/src/calls_checks.rs` 核实无关短信信号不影响通话身份，已退役对象重建后不按号码合并。 | 销项。历史与实时目录分开，未实际拨号。 |
| LED-07 | `firmware/system/overlay/etc/systemd/system/rustsimhub-status-led.service` 仅放行两种板型的固定 LED 路径，能力集为空。`crates/core/src/status_led.rs` 的 Hint 只含到期时间与四个布尔值，发布期限 10 秒。`crates/storage/src/indicator.rs` 限定当前卡和代次。核对 `status_led_flow_tests.rs`、`status_led_input_tests.rs`、`crates/status-led/src/linux_input_boundary_tests.rs` 和 `crates/status-led/tests/offline_policy.rs` 的过期、换卡、持久已读、拒绝非普通文件及闪烁预算。 | 销项。预算见 `docs/status-led.md`，两类提醒共 1.8 秒，每 30 秒至多一组。未观察实体 LED。 |

## 网页

下列源码路径相对 `crates/edge/src/web/`。测试名称对应下节 Node 命令。

| 动作 | 已核实的实现与失败路径 | 建议和边界 |
|---|---|---|
| WEB-01 | `workspace/index.html` 的首页保留写短信，日常短信、电话和网络有独立入口。工具页包含五种手动测试。新增 communication-actions 直接读取当前 HTML 和 `workspace/feature-finder.js`，核对四类搜索目的地、手动电话和诊断详情默认折叠。 | 销项。验证入口与默认状态，未代替用户易用性评价。 |
| WEB-02 | `workspace/integration.js` 以原 ID 和线路核对短信，归档后才关闭，Unknown 和已开始提交的 prepared 不能直接清除。`call-test.js` 仅在原通话 ID、结束证据和空闲目录匹配时归档不确定呼叫。daily-sms、daily-phone、session、operation-receipt、call-test 覆盖旧会话、迟到、查询失败、丢回执与归档失败。 | 销项。查询不产生新提交，未执行真实呼叫或短信。 |
| WEB-05 | 修正 `workspace/integration.js` 的一键测试入口，未注册、仅短信、只读或音频不可用时显示原因。点击前和恢复持久回执后均核对旧操作。`call-test.js` 只补充内存结果，沿用已有停止和挂断流程。communication-actions 覆盖麦克风拒绝、预检时停止、等待权限时停止，以及已提交但挂断未确认时保留“待核对”。 | 销项。确认框继续保留，未改变发送协议、次数、租约或权限。未进行真人听音。 |
| WEB-06 | `configuration-state.js` 和 `workspace/integration.js` 的配置查询在超时或样本过旧后回到未确认。`forwarding.js` 独立检查保存意图和进程验证字段。network-policy、wifi、ap-wifi 覆盖保存、查询、迟到和口令不入回执。nkn-product、nkn-status、nas-bridge 核对状态时效、拒绝越权、原请求回执和公开字段范围。 | 销项。配置面板的进程证明只适用于其明确支持的来源，其他服务由各自面板核对。未启动外部提供商或使用蜂窝数据。 |

## 复核命令与结果

Windows 工作区的 28 个 Node 文件逐一退出 0。单独执行 `node --test tools/test-web-communication-actions.mjs` 时最终 6 项通过，另有 `node --test tools/compose-tools-checks.mjs` 10 项通过。重复执行不累计。灯控单元静态检查 `python -B tools/system/test_status_led_delivery.py StatusLedUnitContractTests` 通过 1 项。网页修正后 `git diff --check -- crates/edge/src/web/call-test.js crates/edge/src/web/workspace/integration.js` 通过。

```powershell
$targets = 'event-sync workspace-events sms-management daily-sms daily-phone operation-receipt session test-center-component test-center call-test incoming-call-test configuration-state workspace-state forwarding forwarding-history network network-policy nkn-status nkn-product nas-bridge wifi ap-wifi clients diagnostics console-fencing console indicator communication-actions'.Split(' ')
foreach ($name in $targets) {
    node "tools/test-web-$name.mjs"
    if ($LASTEXITCODE -ne 0) { throw $name }
}
```

主线在 WSL 隔离网络中执行 `cargo test --locked --offline --workspace --all-features --no-fail-fast`，基线 2,248 项通过、44 项默认忽略。另执行 `python3 -B tools/system/test_status_led_delivery.py`，5 项通过。磁盘满用例默认忽略，主线另在独立用户、挂载和网络命名空间内运行以下 Storage 测试，使用专用 16 MiB tmpfs。首次目录权限检查拒绝，设置 `umask 077` 后 1 项通过，覆盖五个边界。此命令仅供已满足夹具隔离条件的环境复核。

```sh
"$STORAGE_TEST_ELF" --ignored --exact outgoing_recovery_tests::enospc::actual_enospc_at_five_send_boundaries_preserves_original_id_and_permits --nocapture
```

这些结果不包含本轮修正后的全套浏览器回归、发布、签名、刷机或真实通信。主线可在合并后复核浏览器页面，保留真实设备和用户参与事项。
