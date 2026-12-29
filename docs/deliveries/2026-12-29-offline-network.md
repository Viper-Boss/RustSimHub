# 网络、远程接入与活跃安装统计离线复核

2026-12-29。基线 `a4db84dc592c8ebafa2d8a091f011f595d552822`，分支 `codex/offline-evidence-38`。按 [动作台账](../progress/progress.json) 的 work、acceptance 和 [A 包范围](../team/OFFLINE-A-PRODUCTION-20261115.md) 核对。复查对象是基线中已合入的成员交付与本次主线补丁，成员原提交和归属不变。

以下 9 项建议按列明范围销项，1 项保留。最终状态由主线统一登记。未执行设备操作、蜂窝流量测试、外网查询、真实签到、签名发布或安装。固定里程碑沿用 81.5%。

## 逐项结论

| 动作 | 建议 | 可核查的证据与边界 |
| --- | --- | --- |
| AP-03 最终保存与回执 | 保留进行中 | `crates/setup-ap/src/station_commit.rs`、`nm/station.rs`、`executor/configuration/tests/commit.rs` 和 `executor/restart/tests.rs` 覆盖先消费确认、持久配置、核实已启用配置、部分保存以及失联后的未知结果。`channel/files/tests/commit.rs` 覆盖重启只收尾元数据、不重放。网页的原操作查询、取消、撤权与旧标签页响应均有隔离测试。本轮新增两个测试，见下文。[应用 60 重启记录](../VALIDATION-APP60-DEPLOY-2026-10-29.md) 只证实原有 Wi-Fi 自动连接，明确将首次热点保存列为未验证。仍须以手机完成首次保存，重启设备后确认 STA 自动重连，再按原操作 ID 查回执。详见[热点交付](2026-12-23-hotspot-provisioning.md)。 |
| NET-01 月结、回拨与重启 | 可销项 | `crates/network-agent/src/accounting_tests.rs` 遍历月结日、短月和跨年，覆盖回拨、冷启动校时、重开、SIM 变化、单向计数回退与溢出。`linux_tests.rs` 的中断写入、原子替换失败和旧账本重开均使用临时文件。读数异常保留检查点，已开限额时计量不确定先阻断。真实账单精度另验。 |
| NET-02 计量源与多接口 | 可销项 | `crates/network-agent/src/linux.rs` 的 `parse_counters`、`counter_rates`、`interface_quota` 与 `lib.rs::rules`，以及下文两项新增测试。按 SIM 和账期维护共享蜂窝额度，Wi-Fi、USB 不进入蜂窝规则。缺计数、计数回退、丢失时间间隔都不能解释为新增可用额度。网页速率切换和空档见 `tools/test-web-workspace-state.mjs`。本次只模拟规则与计量状态，未修改主机的路由或防火墙。 |
| NET-03 缺值和单位 | 可销项 | `crates/edge/src/web/network.js` 的 `servingFrequencies` 仅把信道推算的上下行频率标为“按信道计算”，带宽取独立 MHz 字段。`workspace/integration.js` 的 `renderCellular` 在 SINR 或带宽缺失时显示破折号，信号零值保留。接口、地址、DNS 和 APN 由 `workspace/network-controls.js` 按对应字段显示。网页网络、工作台、连接体检三组均通过。现场读数精度没有据此确认。 |
| REMOTE-01 入口与发现契约 | 可销项 | 下文给出有限入口契约。`crates/nkn-agent/src/routing/tests.rs` 覆盖未知服务、局域网目标、撤权和过期。`crates/core/src/nkn_product/a2_tests.rs` 覆盖全权限客户端与 NAS 仍无法签发 Root 权限。此项仅冻结契约，不声称公网 HTTPS 端到端可用。 |
| NKN-01 固定上游 | 可销项 | [固定清单](../nkn/fixed-upstream.json) 与 `tools/nkn-build/sdk-evaluation/source-manifest.json` 同指 `Viper-Boss/nknguard@c32952d7586676fec10f71a30b22969cb24881f3`。23 和 31 个条目中重叠 4 个，长度、blob 和 SHA-256 一致。原项目 AGPLv3 与两个 Apache-2.0 模块的声明保留。Go SDK 处理 NKN，Rust 负责监督与有限业务路由。成员证明仅用于准入，首版不隐式拉起私有 DHT 或 WireGuard。此轮比对仓内清单，未重新下载上游。 |
| NKN-03 固定 Root 助手 | 按现有限权方案可销项 | [A 包](../team/OFFLINE-A-PRODUCTION-20261115.md) 明确仅核对既有受限 Root。`tools/nkn-engine/rootguard/policy_linux.go` 校验当前启动代次、30 秒内的状态、固定 wlan0 或 usb0 及 DNS，`resources_linux.go` 按 UID 和接口限定出口。`policy_linux_test.go` 覆盖错误接口、错误 DNS、时效和内核调用者身份。[既有隔离验证](../offline-a/nkn-remote-a2-20261117.md) 记录 nft 和 cgroup 清理。信令进程不获得任意 NET_ADMIN，不建立默认路由或 LAN 出口。未验证目标内核 TUN 或 WireGuard 可用性，不将其列为支持功能。 |
| STAT-01 主题、窗口与链参数 | 可销项 | `crates/usage-stats/src/protocol.rs`、`tools/nkn-usage-checkin/main.go` 与 15 份 `tools/nkn-build/usage-vectors/vectors.json` 向量一致。专属主题 `rustsimhub-usage-v1-` 下的 24h、30d、90d 分别使用 8640、133920、393120 个区块。界面统计近期活跃安装估计。已从项目锁定的 NKN 节点源码复核区块周期、分高度上限及订阅校验，见下文。未在真实主网查询或提交。 |
| STAT-02 独立密钥与持久状态 | 可销项 | `crates/usage-stats/tests/persistence.rs` 校验独立域、私有落盘和重开，`tests/check_in.rs` 覆盖默认关闭无调用、未决交易重开只查询、三窗口互斥与撤权。另一个实际 Go 签到程序独立随机生成 32 字节种子，`tools/nkn-usage-checkin/main_test.go` 检查 0600、丢回复、原交易摘要与 nonce。该程序在确认 nonce 尚可用时允许重发完全相同的交易，不生成第二笔并行签到。公钥跨窗口可关联，未验证真实链上交易。 |
| STAT-05 授权与公开说明 | 按独立授权范围可销项 | `crates/edge/src/web/usage-stats.js` 和 `app.js` 的独立授权面板默认关闭。勾选前及确认时均说明统计公钥、主题、订阅有效期、关联性、RPC 出口 IP 与请求时间。工作台 `#nknToolsCounts` 也提供说明。取消只读授权，不保存。测试 `crates/usage-stats/tests/participation.rs` 验证新 Owner 不继承旧授权。`tools/nkn-usage-checkin/main_test.go` 约束空标识和空附加数据。仅有授权回执，`reporting_available` 仍为 false。独立维护定时器默认关闭，启停由维护人员另行处理，网页授权不能直接启停该服务。 |

## AP-03 持久回执与已保存配置

- `crates/setup-ap/src/channel/files/tests/commit.rs` 的 `saved_operation_can_be_queried_by_a_fresh_process_without_resubmitting` 在写入成功终态并释放日志锁后启动独立读者进程。读者通过原意图查回成功凭据，对照同一父操作，验证消费标记、清理标记及错误 Owner 代次拒绝。输入均为临时目录与合成数据。
- `crates/setup-ap/src/nm/tests/commit.rs` 的 `saved_station_profile_survives_a_fresh_manager_without_replaying_activation` 经原提交后端保存，销毁原 D-Bus 会话，仅将保存的配置交给新模拟管理器。检查原 UUID 能匹配，异 UUID 不被认领，没有再次连接或改写。此处模拟管理器重载，未运行物理无线或真实 NetworkManager 守护程序。

## STAT-01 固定节点实现复核

`tools/nkn-usage-checkin/go.mod` 锁定 `github.com/nknorg/nkn/v2@v2.2.1-0.20240509224846-24ade56074a3`。验证脚本从既有 Go 模块缓存读取源码压缩包，重算 h1 与 `go.sum` 对照，再直接读取压缩包内的文件。

- `config/config.go` 的 `ConsensusDuration` 为 20 秒。`MaxSubscribeDuration` 按高度选择，结合 `config/heightdepvar.go` 的首个满足条件的高度规则，245000 之前上限是 65535，自 245000 起是 400000。
- `chain/txvalidator/txvalidator.go` 要求订阅时长大于零且不超过该高度上限，主题需通过对应正则。三个主题均通过两个版本的主题规则，三组区块数均在新上限内。若本机没有已缓存的锁定模块，该项会报告跳过，不能据其余两项推定节点核对成功。
- 本次验证固定版本采用的链规则。没有取得当前公网节点高度、实时出块间隔或实际订阅成功证据，时间窗口仍属估算。

## NET-02 修复与回归

内核拒绝超过限额的最后一个包时，已放行字节账本仍可能有余额。原来切换接口重建规则会再分配这部分余额。现在同一额度已经耗尽时重建双向丢弃规则，后续同额度的零值规则不能因新建内核对象读数归零而重新放行。读取内核额度失败会标为计量不确定并按零额度处理。既有流量授权和普通 APN 入口保持不变。

- `switching_interfaces_never_reopens_an_exhausted_kernel_quota` 用 100 字节额度、90 字节账本，模拟 wwan0 与 wwan1 共用额度后切到 wwan2。验证双向阻断、普通接口拒绝、后续重复采样和新周期边界。
- `failed_quota_read_keeps_the_ledger_and_closes_rebuilt_links` 验证关闭策略无需读取额度、读失败后保留账本，序列化重开仍阻断。

## REMOTE-01 固定入口契约

本地浏览器连接预先核准的 HTTPS Edge 源，只向固定的 `/api/v2` 提交业务请求。设备公钥 pin 由可信 USB 或 CLI 核对，发现结果只用于定位，不能改写 pin 或签发 Owner。远端适配器通过 X2 只携带获准的业务帧，不能用访问者提供的地址、端口或 URL 建立通用 HTTPS 代理。原生网页直连和 X2 的端到端装配须另验。

`crates/nkn-agent/src/routing.rs` 仅接受 CoreAuthV2 和 CallMediaV1。`crates/core/src/nkn_business.rs` 中的信令重新检查原 Core 会话、令牌与权限，媒体另核对许可、票据和租约。断连、撤权或错 pin 终止对应会话，不创建第二套身份或操作队列。参见[认证边界](../edge-and-network.md)、[既有会话测试](member-a-bound-sessions-and-core-routing.md)及[受限 Root 说明](../nkn/managed-root-candidate.md)。

## 本轮实际命令

- 主线 WSL 运行 `cargo test --offline --locked -p rustsimhub-network-agent --all-features`，72 项通过，1 项忽略。主线另运行 `cargo test --offline --locked -p rustsimhub-setup-ap --all-features`，198 项通过、0 项忽略，含两项新增进程与配置重载测试。两条 Rust 结果均由主线回报。
- `rustfmt --edition 2021 --config skip_children=true --check crates/network-agent/src/linux.rs crates/network-agent/src/linux_tests.rs` 通过。
- `python -B tools/test-offline-network-contracts.py -v` 三项通过，零跳过。核对固定节点源码、仓内清单、协议实现和合成向量。
- 在 PowerShell 设置 `$env:TZ='UTC'`，依次运行 `node tools/test-web-<名称>.mjs`，名称为 `ap-wifi`、`wifi`、`wifi-profiles`、`network`、`network-policy`、`nkn-status`、`nkn-product`、`usage-stats`、`usage-participation`、`workspace-state`。十组通过，另有 `node tools/link-check-checks.mjs` 通过。更新公开说明后再次运行统计与授权两组，均通过。
- 本轮没有重新运行 Go SDK、隔离内核编排或设备服务。上表引用的既有交付和测试路径供审核，不计为本轮新执行。

### AP-03 后续复核 · 日志释放

首次并行回归曾在关闭后重开返回 Busy。增加 `journal_drop_releases_its_lock_even_if_a_child_inherited_the_descriptor`，在旧实现保留重复文件描述符可稳定复现。提交 `66ded692` 在 Journal 结束时显式解锁，删除临时测试等待。原持锁者在场时不能抢占，释放后可立即打开，关闭遗留副本不解锁新持有者。`cargo test -p rustsimhub-setup-ap --lib --all-features --offline --locked channel::files::tests -- --test-threads=8` 连跑 12 次，每轮 11 项通过。
