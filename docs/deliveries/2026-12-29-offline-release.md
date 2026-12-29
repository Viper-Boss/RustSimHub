# 2026-12-29 发行、恢复和 NAS 离线核验

工作起点 `a4db84dc592c8ebafa2d8a091f011f595d552822`，冻结候选 [2285f2546684f90e8fd0f7de499af39a7835d626](https://github.com/Viper-Boss/RustSimHub/commit/2285f2546684f90e8fd0f7de499af39a7835d626)。两者的 Git tree 均为 `0a4632041244d3a4a4393350d2ab8bc587cc9b9c`。只读核对既有成员交付，新增固定版本的历史字段差异检查。未签发、未接触生产密钥或设备，未导入用户数据。固定里程碑保持 81.5%。

本次依据 `docs/progress/progress.json` 各条目的工作与验收条件核对。[通信工作台基线](2026-12-29-communications-desk.md) 的隔离命令为 `cargo test --locked --offline --workspace --all-features --no-fail-fast`，已执行 2,248 项通过，44 项默认忽略。下文区分基线回归、单独补跑和历史记录。

## UPD-02 固定维护材料

**离线通过。** [固定目标表](../../crates/update/src/product_materials/targets.rs)限定 profile、角色、写入目标和权限。[包检查器](../../crates/update/src/product_materials/package.rs)使用外部信任与预期绑定，拒绝旧签名域、错误签名、附加文件、任意路径、权限或摘要不符。[安装与回滚](../../crates/update/tests/product_materials_executor.rs)覆盖保留签名原件、暂存后重开、替换及日志中断、恢复旧字节和后续写入保护。

基线测试见 `crates/update/tests/product_materials_{package,rootio,executor}.rs` 和 [系统补丁测试](../../crates/update/src/system_patch.rs)。另跑 `python3 -B tools/release-audit/test_audit.py`，18 项通过。已安装系统另用[受限补丁流程](ab-health-system-patch.md)，多文件补丁断电后可能需要原包续装。未验证本候选的生产签发、实际密钥轮换或真实机器写入。

## UPD-05 自动健康确认

**离线通过。** [实际确认入口](../../crates/update/src/runtime_observation/confirmation.rs)收集运行版本、回退版本和 Core 证据，网页试运行还核对请求与清单。提交前再次验证，由[更新账本](../../crates/update/src/store/inspection/confirmation.rs)持锁发布。[Core 负例](../../crates/core/src/update_health/tests.rs)覆盖业务未就绪、无所有者、错误进程、重放、数据文件替换、代次变化和超时。失败后仍消耗尝试额度，见 `failure_matrix.rs` 的 p03、p04、p05。

另跑 `node tools/test-web-update-package.mjs` 通过。只把确认判断与回退逻辑列入此次结论。[历史 NAS 试点](2026-12-25-nas-pilot.md)有真实确认失败后回退记录，不能据此认定本候选已在板上自动确认。

## UPD-06 更新中断矩阵

**离线矩阵通过。** 对当前候选重跑更新器 24 项、业务库 22 项、转发 7 项、[failure_matrix](../../crates/update/tests/failure_matrix.rs) 7 项、[crash_matrix](../../crates/update/tests/crash_matrix.rs) 4 项，合计 64 项通过。该结果与全工作区基线重叠，不重复计数。crash_matrix 的另两项默认忽略，主线在独立 2 MiB tmpfs 补跑 `c14_tmpfs_enospc` 通过，`c14_process_worker` 由父测试调用。另在 16 MiB tmpfs 补跑 [actual_enospc_at_five_send_boundaries_preserves_original_id_and_permits](../../crates/storage/src/outgoing_recovery_tests/enospc.rs) 通过。

| 边界 | 有效证据 | 保留项 |
| --- | --- | --- |
| 暂存、发布 | p01、p02、C14 暂存后 SIGKILL，`product_materials_executor.rs` 恢复替换和日志中断 | 暂存孤件不能自行进入账本 |
| 选中、确认 | p03 至 p07、C14 未确认回退、`crates/update/src/store.rs` 的 `atomic_state_interruption_and_slot_corruption_never_select_bad_payload` | 失败不能清尝试次数或选坏槽 |
| 业务库 6→7→9 | [迁移子进程测试](../../tools/product-upgrade/tests.rs)对准备完毕、第一次数据库提交后写日志前、已写第一步日志、第二次数据库提交后写日志前分别注入返回错误。核对状态依次为 not_started、unknown、grants_committed、unknown，受保护行不变，拒绝重提 | 这里是四处错误注入，真实 SIGKILL 由暂存与选中测试覆盖 |
| 迁移写满和备份 | [业务库测试](../../crates/storage/src/recovery_execution/tests.rs)在 schema 7 备份后限制页数，真实 SQLite Full 使建表回滚。检查版本仍为 7，未留半套执行表，备份可恢复 | SQLite 页数限制与独立 tmpfs 写满分开验证 |
| 转发队列 3→4 | [转发迁移](../../crates/forwarder/src/queue/migration.rs)验证提交回执缺失时回滚、旧终态 ID 与 Unknown 保留。[协调器](../../crates/update/src/product_admission/coordinator.rs)重开执行中日志保留 Unknown，不自动再提交 | 模拟 HTTPS 回环只收到一次请求，重开后不重发，无真实发送 |

WSL 普通用户从上述候选的 `target/debug/deps` 复用已有全特性测试程序，不写共享构建缓存。首次测试关闭了隔离环境的回环设备，额外的本地 HTTPS 用例未收到成功回执。另建独立用户和网络命名空间，确认网络命名空间不同且仅有 lo，启用该回环后丢弃全部能力，再确认 UID 1000、CapEff 为零。以下命令使用本次测试文件名，重新构建后后缀可能不同。

```sh
d="$CARGO_TARGET_DIR/debug/deps"
"$d/rustsimhub_update-553d464e9b5385b9" --test-threads=1 product_recovery_child::tests:: product_admission::coordinator::tests:: admission::web_backup::tests:: admission::web_trial::tests:: store::inspection::confirmation::tests:: store::tests::atomic_state_interruption_and_slot_corruption_never_select_bad_payload
"$d/rustsimhub_storage-a50cf7e519c2bd65" --test-threads=1 recovery_execution::tests:: recovery_grants::tests::explicit_migration recovery_grants::tests::failed_backup tests::interrupted_restore_cannot_revive_a_previously_sent_operation
"$d/rustsimhub_forwarder-c1fb1464370ce768" --test-threads=1 queue::migration::tests:: delivery::tests::interrupted_worker_after_submit_does_not_replay_sms_on_reopen
"$d/failure_matrix-3363ea54561f58b8" --test-threads=1
"$d/crash_matrix-2ae8ceb93ea53f71" --test-threads=1 --skip c14_process_worker --skip c14_tmpfs_enospc
```

原始证据可按以下边界复查。

- [维护链验证表](web4-production-wiring-20261104.md)记录真实安装进程 SIGKILL、独立 1 MiB tmpfs 的写满与只读拒绝、健康确认在暂存文件 fsync 后以 91 退出。该处 state.next 未发布、旧账本保持。更新后的业务写入保留，旧备份不能覆盖新库。
- [迁移矩阵](web4-product-data-compat-20261104.md)执行 `python3 tools/product-upgrade/run-matrices.py --inputs OWNED_SYNTHETIC_INPUT_DIRECTORY`。当时恢复 16 项、守卫 1 项、邮件 9 项通过，覆盖业务库 6→7→9 及 outbox 3→4、提交前后留痕、旧 worker 拒绝新队列、重复调用及 Unknown 不自动重提。[转发写满专项](member-a-smtp-production-candidate.md)还覆盖独立 2 MiB tmpfs 保持 Unknown、游标，恢复一次。
- 本轮补跑的两项 Rust 测试均在满足各自挂载和隔离约束后给对应测试 ELF 传入 `--ignored --exact c14_tmpfs_enospc --nocapture` 或 `--ignored --exact outgoing_recovery_tests::enospc::actual_enospc_at_five_send_boundaries_preserves_original_id_and_permits --nocapture`。不能在普通磁盘执行。

本轮组合覆盖各阶段的关键故障边界。历史真实服务链的固定版本验证另列，不声称已对每个 fsync 注入所有故障。物理断电、整机恢复和板上升级仍需独立验收。

## UPD-07 内核、设备树和固件

**部分通过。** [来源锁](../../firmware/kernel/upstream-source.lock.json)与 [P6T](../VALIDATION-FULL-KERNEL-P6T.md)记录基础 Image、Image.gz、681 个去调试符号原装模块逐字节重建。当前 [系统锁](../../firmware/base-system.lock.json) 指定 `6.12.49-msm8916-g93a71ee9468d`。本轮执行以下核查。

- `python3 -B tools/kernel-artifact-audit/test_audit.py` 22 项通过。`python3 -B tools/kernel-artifact-audit/run_matrix.py --run` 22 个合成用例全部符合预期，包含错板、混版、模块依赖和许可缺失。输出 `real_artifacts_verified=false`。
- `python3 -B tools/kernel-artifact-audit/test-source-examples.py --run` 对当前目录拒绝。31 份锁定文件中 5 份已改变，涉及两份任务书、设备固件加载器、音频模块工具和其测试。按 [source-index.json](../kernel-artifact-audit/source-index.json) 从原提交 `6b5de5f3ca5ff706adacd8f25ed7f638546739a9` 取出原始 Git 对象，在独立目录重跑 5 项通过。未修改历史锁。
- `python3 -B -m unittest discover -s tools/system -p test_NAME.py`。NAME 分别为 audio_dtb_source、audio_modules、base_kernel_build、boot_recipe、device_firmware、firmware_extract、kernel_source_tree、ab_boot_candidate。普通用户合计 26 项通过、29 项跳过。以 `unshare -Urn` 隔离重跑 audio_modules 和 device_firmware，分别 9、14 项全过。剩余 10 项需隔离挂载环境、4 项需已构建选择器。

另只读检查本机既有的系统镜像清单。5 份历史镜像清单均为构建通过、未包含私有固件、未声明独立内核重建验证、未声明可发行。没有把旧镜像清单与后续单独重建的模块拼成一批。[制品检查边界](member-c-nas.md)也说明，固定 24 件映射只覆盖 Image、音频 DTB 和 22 个音频模块。原装模块完整依赖、两板 DTB、厂商固件来源和许可仍需同批实物核对。未读取私有日志、基带、NV、校准或设备私有固件。

## REC-04 业务、身份和备份恢复

**受支持的离线恢复路径通过。** 基线 [offline_business_matrix](../../crates/recovery/tests/offline_business_matrix.rs) 的单个入口实际执行 `python3 tools/test-business-recovery-matrix.py --run`，强制断言 15 项真实 Rust 库测试通过。[测试输入](../../tools/fixtures/backup-recovery/)覆盖 WAL 已提交内容、备份损坏和过新版本、身份不匹配、恢复后更换 realm、旧 outbox 被拒、未知提交不可再次发送。

底层 `Store::restore` 仅消费业务库，`same_device_mixed_batches_have_no_product_wide_consistency_proof` 明确记录它无法检查旁放文件。正式[整机数据包](../../crates/recovery/src/device.rs)在写锁下把身份、业务及所列设置放入同一加密文件，校验身份、格式、摘要、计数与 realm。[包级测试](../../crates/recovery/src/device_tests.rs)拒绝错误版本、混合身份、错误域、配置损坏与已有目标。转发历史、在途 outbox 和旧授权不随恢复包复活。结论限于这一受支持路径，不保证任意散文件组合可恢复，不承诺恢复未完成的转发或跨设备实测。

## NAS-01 兼容接口与离线含义

**契约核对通过。** 固定 [NasSimHub 3e338be0](https://github.com/Viper-Boss/NasSimHub/commit/3e338be0ca5852db2f4e83a1c1522e7a48924fe0)，版本 `v1.15.0-hub.20261219.8` 见[四线路记录](../VALIDATION-APPLICATION-198.md)。本轮从本地 Git 读取该提交的 `docs/RUSTSIMHUB-MANAGED.md`、`docs/rustsimhub-multitransport.md`、`web/src/components/RustSimHubTransport.vue` 与 `web/src/views/MessagesView.vue`。另跑 `node tools/test-web-nas-bridge.mjs` 通过。

| 入口 | 支持与限制 |
| --- | --- |
| 旧签名与只读 | [旧协议 1.5 向量](../nas-compat-contract.md)源自 ea019485。经批准的 NAS 使用 `POST /compat/v1/read`，adapter_api 1、data_format 2，只含状态、短信列表、短信详情和通话列表，单页至多 16 条。 |
| 在线显示 | NAS 管理页分别读 online、registered、in_call 和资源。适配器未启用、版本不兼容、权限拒绝、传输失败必须分别呈现。旧页离线不能推出 SIM 故障。ready 不保证注册，absent、locked 也不表示设备失联。详见[错误表](../nas-adapter/README.md)。 |
| 控制与媒体 | NAS 管理入口 `/api/v1/nodes/rustsimhub-transport` 有独立配对和 sync_sms、send_sms、calls、forward_sms 策略。[普通控制客户端](../../tools/nas-adapter/control/README.md)经获批身份调用 /api/v2，准备、提交、查询、取消和续租均需相应授权。旧只读身份不能控制电话或取得媒体。WebRTC 仍需独立会话和媒体授权。 |

本次核对静态接口和有限读取边界。真实旧页面、配对、双向声音和控制端到端各自保留验收。

## NAS-05 历史导入差异

**差异报告通过，完整旧库不满足直接导入条件。** 新增 [固定版本检查器](../../tools/check-nas-history-contract.py)，运行 `python -B tools/check-nas-history-contract.py ../n`。从上述 NAS 提交取 schema，SHA-256 为 `fbd232e5d137f7bc14e9a25ef0fbf9dead1603cb4192dbdb2ff216390e1ef17b`，与 [Rust 列投影](../../crates/compat/src/history.rs)在内存中比较。10 张表、95 个所需字段齐全，另有 24 列未映射。排除管理凭据表和 SQLite 内部表后，还有 37 张业务契约外的表。

| 表 | 差异 |
| --- | --- |
| sms | 多 9 列，含投递报告、消息引用、失败原因和节点信息 |
| call_history | 多 12 列，含音频参数、承载、状态原因与节点信息 |
| modemdeck_lines | 多 3 列，涉及投递报告支持、开关和消息策略版本 |
| 其他 7 张投影表 | 联系人、联系人号码、短信线程、两张用户状态表、两张线路映射表均未发现列差异 |

[实际预检](../../crates/compat/src/history/preflight.rs)遇到多余列或表明确拒绝。新检查器不授予导入许可。记录按来源、实体、旧主键定位，同键不同内容整批拒绝，未给目标时无法判断冲突。[CLI 测试](../../crates/compat/src/preflight_cli_tests.rs)核验拒绝时不回显正文、号码或冲突值。只进入独立只读历史库，旧权限和 SIM 状态不继承。[旧库历史验收](../VALIDATION-HISTORY-P5C.md)未含真实联系人，本轮也没有用真实用户库。

## STAB-01 同输入负载与预算

**离线负载、对照方法及预算已冻结。** 对照版 `47b6c1d5ba014b348635ff22c7489fb8cac6ea9d`，候选为上文 2285f254。两个独立干净 Git 工作目录，WSL Linux x86_64，Python 3.14.4，Node v22.22.1，时钟每秒 100 tick。运行 `python3 -B tools/performance/check-workloads.py OLD_TREE NEW_TREE`。脚本检查两端提交、工作区和五个负载文件的摘要，逐组交替执行。各版本每组预热 1 次、记录 3 次，每次最多 20 秒，任何超时、断言失败或来源变化都中止。两端各 20 次全部通过。

| 场景与本地夹具 | 对照版三次耗时 ms | 候选三次耗时 ms | 约束与测量边界 |
| --- | --- | --- | --- |
| 空闲控制台 workspace-state | 616.0 / 566.0 / 565.5 | 719.8 / 565.7 / 565.6 | 其中两空闲拨号页模拟 60 秒，合计普通请求低于 114 次，包含其他界面状态断言 |
| 收件 sms-management | 114.8 / 114.9 / 114.5 | 114.5 / 114.6 / 114.6 | 固定短信管理输入，无真实运营商投递 |
| 通话 call-test | 114.4 / 114.6 / 164.6 | 114.5 / 114.7 / 114.5 | 固定通话状态及失败路径，无真实拨号 |
| 转发 forwarding | 214.6 / 264.8 / 214.8 | 265.0 / 264.9 / 214.7 | 固定转发规则及回执输入，无外发 |
| 远程连接状态 nkn-product | 114.5 / 114.4 / 114.3 | 114.5 / 114.4 / 114.6 | 远程引擎状态与迟到响应，模拟服务，不连接公网 |

表内为完整 Node 进程启动、功能断言和回收墙钟时间。样本很短，不按此声称设备提速或计算业务延迟 p95。

资源量另按[原工具](../performance/offline-tools.md)复核。首次在 Windows 挂载目录中运行 `python3 -B tools/performance/test_measure.py`，Git 状态查询超过 3 秒，2 项报错。改在 WSL 原生临时工作区重跑，11 项通过。采样命令如下。

```sh
python3 -B tools/performance/measure.py --run PROFILE --seconds 5 --warmup 0.5 --interval 0.1 --output NEW_REPORT
python3 -B tools/performance/compare.py OLD_REPORT NEW_REPORT --old-sha OLD_SHA --new-sha NEW_SHA --output NEW_COMPARISON
```

短信、通话、转发各 5 秒，两端均 50 个采样。媒体首轮 5 秒内没有完整迭代，两端统一改为 18 秒后各完成 2 次，分别获得 177、179 个采样。四组比较均确认相同负载字节，采样进程已回收。

| PROFILE | 完整迭代，旧 / 新 | 进程树平均单核 CPU %，旧 / 新 | 采样峰值 RSS 字节，旧 / 新 |
| --- | --- | --- | --- |
| sms | 48 / 48 | 81.62 / 83.65 | 92,151,808 / 91,799,552 |
| call | 48 / 46 | 77.59 / 86.68 | 93,384,704 / 93,380,608 |
| forwarding | 23 / 24 | 102.06 / 98.26 | 116,879,360 / 117,006,336 |
| media | 2 / 2 | 4.29 / 1.83 | 94,896,128 / 95,023,104 |

设备目标沿用[计划第 10 节](../development-plan.md)。空闲 60 秒单核 CPU 平均不高于 3%，待机服务 PSS 目标 64 MiB，单路通话 128 MiB，峰值预留 160 MiB。双向 Opus 初步目标不超过一核，收件、呼叫、转发及远程的本地处理开销单列，已就绪时 p95 目标 300 ms，不含运营商或公网延迟。后续同一板、同一 SIM、网络及音频格式下测旧 Go 系统与 Rust 实际服务，保留样本缺口。此处 RSS 包含 Node 启动，不能替代设备 PSS、功耗、真实远程连接或长稳验收。

## REL-01 候选版本支持矩阵

**候选源码与支持边界已冻结。** 本文开头的提交为 1.235 后续未签发候选。来源构建见[通信工作台](2026-12-29-communications-desk.md)，两个板型共 8 个未签名 AArch64 程序完成构建和摘要复核，隔离 QEMU 通过 6 组。另跑 `python3 -B tools/release/test_release.py`，23 项通过，需提供真实更新器路径的 1 项跳过。

| 维度 | 有证据的范围 | 不作支持声明的范围 |
| --- | --- | --- |
| 板号与容量 | [板型表](../release/compatibility.md)记录 UFI003_MB_V02 的 4 GB 双槽，8 GB 部分实测。UFI001C_MB_V01 的 4 GB 部分实测，两板使用不同应用包 | 001C 的 8 GB、其他版本及本候选整机首装均未验收 |
| 运营商与 SIM | [电信记录](2026-12-22-telecom-volte.md)仅证明一台 UFI003 在特定电信卡和配置下注册 IMS、收短信、接通来电。001C 旧版有短信转发记录 | 其他运营商和 SIM 组合、本候选双向声音、普通蜂窝数据均未核实 |
| 接入 | [USB 状态](../VALIDATION-NASSIMHUB-USB-STATUS-20261209.md)、[Wi-Fi 与蓝牙](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md)有历史证据。首次设置优先 USB | 手机热点、全板型蓝牙与跨传输无缝切换未验收 |
| 扩展 | [家庭座机和多设备控制台](2026-12-27-reliable-console.md)、[通信工作台](2026-12-29-communications-desk.md)有离线及模拟回归。NAS 可选 | 实物座机、真实通信、生产更新及恢复仍有独立门槛。手机原生 App 不在首版范围 |

本次只冻结候选和声明边界，不变更正式发行版本、支持承诺或部署状态。

### UPD-06 后续复核 · 并行进程的锁生命周期

PR #370 首轮 `37aa92df` 的一份云端测试在 `crash_matrix.rs` 检查旧版数据库拒绝结果时失败，另一份通过。该断言没有打印实际错误，不能只凭日志断定竞态。增加 `inspection_release_survives_a_duplicated_descriptor`，用一份重复描述符模拟子进程继承。原版在检查结束后重开返回 Busy，修复后正常。只读检查与队列写入共用 WriterLock，先结束 SQLite 读事务再显式释放原打开描述的锁。持锁时仍拒绝第二位写入者，关闭旧副本不影响新持锁者。未对 Forbidden 或 Busy 放宽判断。

在 `66ded692` 上运行 `cargo test -p rustsimhub-forwarder --lib --locked --offline --all-features inspection::tests` 通过 10 项，`cargo test -p rustsimhub-update --test crash_matrix --all-features --locked --offline -- --test-threads=4` 连跑 15 次，每次通过 4 项，2 项按夹具设计忽略。
