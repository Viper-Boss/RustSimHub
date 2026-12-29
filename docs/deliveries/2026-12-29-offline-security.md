# 离线复核 · 入口、公开产物、依赖与输入边界

以合并后主线 `2285f2546684f90e8fd0f7de499af39a7835d626` 和产品改动 `e0948c7b1a319064983be6e891d65b4148433081` 为准。本次未签发或部署，后续文件锁修复另见文末复核。

## SEC-01 入口和权限

[生成清单](../security/entrypoints-20261229.md)覆盖 175 个 Core 命令、43 个 Edge 路由和 47 份服务单元。运行 `python3 tools/security-matrix/entrypoints.py` 比较源文件和清单，新增路由、命令、服务或分组变化须复核。清单列出声明，授权由实现决定。沿用[逐接口矩阵](../security/interface-inventory.md)中的调用者与撤销检查，补齐以下边界。

| 调用路径 | 权限及限额 | 失效与拒绝 |
|---|---|---|
| 浏览器 GET 页面、工作台资源、媒体能力 | 静态读取及能力发现不签发业务会话。HTTPS 同时 24 个连接，握手和读头各 3 秒，32 个头、16 KiB 缓冲，连接最多 90 秒 | Host、来源或内容不符即拒绝，获取页面无权调用设备 |
| 浏览器 POST /api/v2，经 Edge 进入 Core | 每个命令按清单核对权限，IPC 核对真实对端，8 个并发、65,536 字节、15 秒。NAS 旧适配只经 session 和 read 两个入口，按绑定授权 | 换线、撤权、会话或代次失效即重新鉴权，超时保留原操作号 |
| 更新预览、提交、自动更新 | 管理员预览与提交分别授权。包限 24 MiB，另计封装，上传限 45 秒。自动更新按 UpdatePreferences 读写 | 请求、包摘要、版本和目标绑定，拒绝旧授权。固定写入目标见[更新复核](2026-12-29-offline-release.md) |
| 网络测试、活跃估计 | 诊断按获准接口执行，15 秒。统计查询只走 Wi-Fi，9 秒期限、5 秒节流，参与和查询分离 | 没有可用接口不回退到蜂窝，不从查询启用签到 |
| 声音代理与业务租约 | 受限本地媒体入口，授权与控制分离。请求 24,576 字节、SDP 16,384 字节 | 先验来源，租约、线路或控制权变化即失效 |
| GATT 配网与恢复 | [蓝牙矩阵](2026-12-29-offline-ble.md)约束恢复能力、会话和 generation。队列 4，分片上限 256，帧上限 2,048 字节，15 秒硬期限 | 过期不续、撤销不复用，蓝牙能力不授予通用管理权限 |
| 服务、设备文件与密钥 | 逐单元复核 User、CapabilityBoundingSet、ReadWritePaths。密钥按用途隔离，见[统计与网络复核](2026-12-29-offline-network.md) | 程序按固定目标操作，不能用请求指定命令。未声明字段仍需结合系统默认值和覆盖单元判断 |

## SEC-04 公开候选检查

- 以 [扫描范围](../security/public-artifact-scan.md) 为准，分批检查 2,216 份候选文本，151 个模式命中逐类复核。两个生成页面或样式的超长行用相同规则单独补扫。私钥标记位于两个扫描器的合成测试，未见真实凭据。只保留类别和数量，不发布原始输出。
- 复核公开页面、错误消息和日志脱敏、备份索引与发布夹具。安全清单、发布审计和依赖工具测试分别通过 18、18、6 项。当前 CI 工作流未发现上传制品步骤。没有把外部历史版本或尚不存在的签名包列为本次受检对象。
- 八个本地 ARM64 未签名 ELF 经私钥块、令牌、主机路径和标识模式复核，未命中。两个板型的隔离控制台测试通过 6 组。只按本次源码和产物销项，今后发布仍须对实际包重验。模式扫描不能证明任意编码的内容均无敏感信息。

## SEC-05 依赖与许可仍在进行

运行 `python3 tools/dependencies/arm_inventory.py` 离线重算[锁定清单](../dependencies/arm64-inventory.json)。使用 Python 3.11 以上、Cargo 本地缓存和 Go 本地工具链。两个 Cargo 入口的 ARM64 默认元数据共 349 个包，逐项记录声明许可和来源校验值。四份 Go 模块声明合计 38 个不同依赖条目，记录 go.sum 校验值或本地替换。保留 AGPL 源码交付要求、Go/NKN 独立实现声明、上游通知及 Opus 许可摘要。

本机缺少可用于当前版本的离线通告库，未取得全部目标的缓存和实际链接清单。后续需对照通告、Go 与系统动态库的实际链接和许可文本。清单仅供复算，未判定供应链审核通过。

## SEC-06 有界输入

`cargo test --locked --offline --all-features -p rustsimhub-wire` 通过 44 项。新增 [帧合同测试](../../crates/wire/tests/frame_contract.rs) 覆盖长度声明边界、截断、连续帧、逐字节编码错误、深度和恰好达到上限的有效请求。使用内存中的固定样本，长度越界时必须在读取正文前拒绝。

全工作区隔离回归同时覆盖以下失败路径。可在相同环境用 `cargo test --workspace --all-features --offline --locked` 加测试名复跑。

- HTTP 与媒体：`invalid_http_inputs_are_rejected_before_fence_or_connection`、`media_api_rejects_non_local_peer_before_json_parse_and_rejects_malformed_payloads`。
- 配置、短信与 IPC：`network_settings_reject_paths_invalid_limits_and_missing_authority`、`sms_management_is_bounded_and_cannot_override_owner_or_modem_actions`、`routing_and_worker_protocol_reject_confused_roles_unbounded_frames_and_fields`。
- 蓝牙：`deadline_is_hard_not_extended_by_fragments_and_expires_without_new_input`、`unknown_magic_version_kind_empty_and_oversized_frames_are_rejected`。

本轮为可重复的有限输入变体和拒绝路径测试，未开展长期随机压力测试，也未对真实设备发送测试帧。

## 文件锁修复后的复核

提交 `66ded692` 增加配网日志和转发检查锁生命周期修复。全特性工作区 2,256 项通过、44 项默认忽略。已重建八个 ARM64 未签名程序，摘要回读和前述敏感标记检查通过，QEMU 六组通过。后续台账和说明更新不改产品源码。
