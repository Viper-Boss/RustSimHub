# 89 项待验收动作的模拟核对表

基线 `110998190c227c06dbe8f162ec714f0a4fdc21f5`，本批源码 [3251883f](https://github.com/Viper-Boss/RustSimHub/commit/3251883fc5069a2e2fa88a83878b75f5ed7bbf52)。范围为合并 #375 后的 89 项。18 项有新增模拟场景或独立复验入口，20 项复跑已有自动化用例。一个任务可以只验证部分条件。模拟记录不改变验收状态或估时权重。

在 WSL 网络命名空间内只开回环，执行 `cargo test --offline --workspace --locked --all-features --no-fail-fast`，2311 项通过，47 项默认忽略。下表用例名均核对本次成功输出。另行启动的隔离夹具、浏览器和重复轮次没有加进该总数。

## 交叉验证

- NAS-02 用仓库自带的合成向量复跑 Go 只读适配器和网页绑定，未连真实 NAS。首次未设置 RSH_GOLDEN_FILE 导致签名向量文件找不到，按 README 指定后通过。
- NAS-03 新增[隔离脚本](../../tools/test-nas-edge-control.sh)，针对当前检出构建原 Go 控制客户端、Rust HTTPS Edge 和 Core，使用独立网络空间与模拟语音后端。回执丢失后按原编号查回，重复提交未重拨，只读 NAS 不能提权。创建、拨出、按键、收尾的实际模拟计数分别为 1、1、0、1。
- BLE4-02/03 用 Node 复验配置器命令、取消、失联查询与离线更新准入，未开启无线或验证生产 GATT。

```sh
export RSH_GOLDEN_FILE="$PWD/crates/compat/src/legacy-golden.json"
export GOPROXY=off GOWORK=off
go -C tools/nas-adapter test -count=1 ./...
bash tools/test-nas-edge-control.sh
node tools/test-web-nas-bridge.mjs
node tools/test-ble-configurator.mjs
```

## 已核对的 38 项

| 动作 | 模拟验证 | 尚需确认 | 用例或报告 |
|---|---|---|---|
| FWD-06 | 回环 HTTPS 确认后任务保持终态。 | 获准接收端实收一次与远端回执。 | `real_authority_queue_and_https_ack_commit_once_and_remain_terminal` |
| FWD-08 | Telegram 长文本边界与 HTTP 限流错误处理分别通过。 | 获准账号实收和重启去重。 | `maximum_telegram_body_remains_complete_and_disables_link_previews`、`client_errors_rate_limits_and_gateway_errors_with_retry_after_are_single_unknown_attempts` |
| FWD-09 | SMTP 队列实际调用发送器，七个命令边界撤权均停止。 | 获准邮箱递送和目标机关闭零连接。 | `actual_queue_claim_dispatches_original_smtp_sender_and_seven_real_claim_fences`、`each_product_fence_can_revoke_before_its_command_without_reconnect_or_body` |
| FWD-13 | 关闭前不提交 HTTP。已发送后迟到的 204 保持未知，重启不重发。 | 目标机并发关闭和最终进程退出。 | [专项报告](2026-12-29-sim-fwd.md) |
| FWD-14 | DNS 阶段取消未提交，提交后中断重开未重放。 | 实机断网与指定出口恢复，核实无蜂窝旁路。 | `cancellation_during_dns_is_not_submitted_and_drops_the_resolver`、`interrupted_worker_after_submit_does_not_replay_sms_on_reopen` |
| FWD-16 | 12 组关闭、换密钥、撤权和换卡检查均拒绝旧请求。 | 设备进程参数、日志脱敏与实际规则轮换。 | [专项报告](2026-12-29-sim-fwd.md) |
| FWD-17 | 清空回收站后保留副本不重复排队，新卡同内容独立处理。 | 实物换卡、双存储重观察与接收记录。 | [专项报告](2026-12-29-sim-fwd.md) |
| FWD-18 | 关闭或已运行时停止冷启动轮询，校验 PID、启动触发器和任务状态。 | 目标机断电再开机，核实无外发且电话和收件正常。 | `cold_start_stops_polling_when_disabled_or_already_running`、`status_needs_inactive_no_pid_no_job_and_no_start_trigger` |
| FWD-19 | 模拟冷启动等待可用网络，重试受限。 | 开启转发后真实断电再启动，确认单一工作进程和恢复投递。 | `cold_start_waits_for_valid_network_but_never_retries_forever` |
| FWD-20 | 模拟三种队列格式和两次重开，保留已确认和未知回执。 | 原发行包与 Root 配置实机回退。 | [专项报告](2026-12-29-sim-fwd.md) |
| SMS-01 | 两套身份经 HTTPS 同步 9 条消息和 5 个事件，重启后刷新一致。 | 真实浏览器断线重连及自动刷新已读状态。 | [专项报告](2026-12-29-sim-sms.md) |
| SMS-07 | 模拟 SIM 写满保持未知，进程重启查询原请求且不重复发送。 | 指定目标和次数获准后做真实发送对账。 | `actual_named_sim_memory_full_at_create_or_send_keeps_unknown_and_never_retries`、`restarted_sender_queries_original_unknown_and_positive_proof_without_repeating_create_or_send` |
| SMS-08 | 隔离还原后旧游标、过期授权和草稿重发均被拒绝。 | 目标机恢复、换卡及委派网页组合。 | [专项报告](2026-12-29-sim-sms.md) |
| CALL-01 | 远端先挂或通话对象消失时立即清理音频，后续通话可获得新许可。 | 运营商来电、拒接、双方先挂和实际麦克风释放。 | [专项报告](2026-12-29-sim-voice.md) |
| CALL-02 | 连续数字、星井键按序送达模拟后端，重复操作、保持和结束后不再发送。 | 实际语音菜单响应与短时挂断。 | [专项报告](2026-12-29-sim-voice.md) |
| CALL-03 | NAS 和浏览器两种权限身份轮流抢先接听与拨号。只有获权方可以挂断。 | 真实 NAS、浏览器与设备联调。 | [专项报告](2026-12-29-sim-voice.md) |
| CALL-04 | 本地音频套接字撤权和断开时关闭许可。 | 实际浏览器挂起、关页、注销后的声音与租约释放。 | `media_local_socket_redeems_once_and_revoke_or_disconnect_closes_permit` |
| CALL-05 | 持续音频欠载有界退出，断连和复用时旧媒体会话被拒。 | 设备上退出 Core 或 Media、PCM 故障与下一通恢复。 | `persistent_xrun_is_bounded_and_invalid_counts_close_device`、`media_session_cannot_continue_after_hold_reuse_binding_loss_or_disconnect` |
| CALL-06 | 会话续期保持原通话租约和媒体绑定。 | 实通跨越 15 分钟会话轮换，双向听音。 | `session_continuation_preserves_live_call_lease_and_media_binding` |
| NET-04 | 漫游确认绑定当前会话，错误 SIM、限额与竞争连接均拒绝。 | 流量卡、真实限额和 IMS 同时可用。 | `roaming_confirmation_is_required_current_and_session_bound`、`wrong_sim_home_registration_quota_or_competing_bearer_never_get_a_command` |
| NET-05 | 限额边界、单向计数重置及账本重开通过。 | 真实流量采样、线路切换和断电。 | `exact_quota_single_byte_over_and_directional_deltas_survive_reopen`、`each_direction_counter_reset_preserves_checkpoint_and_blocks_enabled_quota` |
| REMOTE-05 | 转发媒体会话沿用本地授权检查。 | 真实 TURN 中继、双向听音、预算及到期清理。 | `a_relayed_session_passes_every_check_of_a_local_one` |
| REMOTE-06 | 模拟中继断开可释放连接槽位。 | 真实外网切换、媒体重新授权与业务防重。 | `a_lost_relay_connection_frees_the_slot_and_shutdown_ends_it` |
| NAS-02 | Go 只读适配器四个读取契约和网页绑定状态通过。 | 原 NAS 页面直连目标机，核对权限、分页和线路。 | 见交叉验证 |
| NAS-03 | Go 控制客户端经 HTTPS 与 Core 核验回执丢失、重复提交、只读拒绝和撤权清理。 | 原 NAS 页面、真实设备和独立控制者闭环。 | 见交叉验证 |
| LED-01 | 虚拟时间轴切换无连接、仅 Wi-Fi 和蜂窝在线三种底色。 | 实际网络连通性与灯色。 | [专项报告](2026-12-29-sim-voice.md) |
| LED-02 | 注入服务故障和过期采样，均转红，恢复后底色正常。 | 可恢复的实机服务故障与灯色。 | [专项报告](2026-12-29-sim-voice.md) |
| LED-03 | 持续计数变化时青色显示 120 毫秒，两次起点相隔 5 秒。 | 实机有限读写与静置基线、日志核查。 | [专项报告](2026-12-29-sim-voice.md) |
| LED-04 | 配置租约白色慢闪，过期后恢复当前网络状态。 | 真实 USB、网页退出、未授权操作与异常断线。 | [专项报告](2026-12-29-sim-voice.md) |
| LED-05 | 未读和未接同时出现时按 1.8 秒序列播放，租约到期停止。 | 配置过程中白灯压制真实未读提示的现场观察。 | [专项报告](2026-12-29-sim-voice.md) |
| LED-06 | 合成状态下验证升级提示、紫闪时序和过期清理。 | 已验签候选在实际升级和失败退出时的指示灯。 | [专项报告](2026-12-29-sim-voice.md) |
| WEB-03 | 四种窄屏、17 个页面、六套主题，长文本、弹窗平移及模拟挂断通过。 | 手机输入法和实际通话触控。 | [专项报告](2026-12-29-sim-web.md) |
| WEB-04 | 公钥变化、拒绝登录、离线和配对申请路径通过。 | 桌面与 Android 实际授权、撤销及证书交付。 | [专项报告](2026-12-29-sim-web.md) |
| STAT-08 | 模拟跨日重组后重新打开，仅查询原周期和摘要。 | 单独授权后再验证真实链上确认。 | `cross_day_reorg_and_reopen_queries_only_original_period_and_digest` |
| BLE2-03 | 复验断连或撤权前后的确认与补偿，公共入口仍保持关闭。 | AP-03 完成后核验无 USB 恢复接入和过期拒绝。 | `disconnected_or_revoked_before_confirm_rolls_back_on_the_original_gate`、`post_commit_disconnect_or_revoke_never_reports_saved_and_compensates` |
| BLE2-04 | 竞争事务只能认领一次，重开后查询未知结果不再提交。 | BLE2-03 完成后按实际恢复入口验证同一事务及取消矩阵。 | `competing_handle_claims_commit_exactly_one_trial`、`real_auth_and_store_reopen_report_unknown_and_refuse_to_redispatch` |
| BLE4-02 | 配置器模拟取消、确认、刷新和迟到回执，不自动重交。 | BLE2-03 后联调完整接入与重连。 | 见交叉验证 |
| BLE4-03 | 配置器更新准入测试覆盖旧会话、并发点击和存储变化。 | BLE4-02 后核对实际离线缓存和升级时身份保留。 | 见交叉验证 |

## 等待实机、人员或外部环境 · 9 项

按本轮是否取得模拟证据分组。此组未追加模拟结论。已完成的前置不重复列出。

- AP-03 实现最终保存与回执（user、second_device）
- AP-07 设备首次热点与隔离实测（user、second_device）
- REMOTE-02 盘点并配置测试中继（server）
- UPD-08 外部initramfs与新构建启动验证（user）
- STAB-02 启动/RSS/CPU/延迟/功耗基线（device）
- STAB-04 72小时组合稳定性（device）
- SEC-03 Root单元与最小权限复核（device）
- NKN-08 真实外网直连与中继（remote_peer）
- BLE0-03 获准后的HCI/GATT/RF核验（ble_authorization）

## 前置任务未完成 · 42 项

按本轮是否取得模拟证据分组。此组未追加模拟结论。已完成的前置不重复列出。

- FWD-21 资源与业务并发（FWD-06）
- FWD-22 功能说明与发行组合接线（FWD-09、FWD-18）
- AP-04 错误密码与回退矩阵（AP-03）
- AP-08 真实AP→路由器→网页（AP-07）
- AP-09 USB仅供电与无NAS启动（AP-08）
- AP-10 其他SSID与网络重命名（AP-08）
- AP-11 配置后冷启动和失败恢复（AP-08）
- AP-12 独立配网手册与一键检查（AP-09）
- SMS-09 签名候选与双端终验（SMS-01、SMS-07、SMS-08）
- CALL-07 长通话与质量采样（CALL-06）
- CALL-09 远程TURN与切网媒体验收（REMOTE-05）
- CALL-10 最终电话一键回归与记录（CALL-01、CALL-02、CALL-03、CALL-07、CALL-09）
- NET-06 测试后关闭普通数据并恢复原卡（NET-05）
- REMOTE-04 NAT、IPv6和TLS-only矩阵（REMOTE-02）
- REMOTE-07 远程一键诊断与支持说明（REMOTE-06）
- NAS-04 NAS PCM/声音适配（NAS-03）
- NAS-07 授权撤销与NAS重启（NAS-03）
- NAS-08 兼容版本与端到端验收（NAS-02、NAS-04、NAS-07）
- UPD-09 最终镜像安装与全回读（UPD-08）
- UPD-10 整机升级支持声明与发布门槛（UPD-09）
- REC-03 完整恢复实际演练（UPD-09）
- REC-05 可复用恢复手册与终验（REC-03）
- WEB-07 网页回归与实际可访问性终验（WEB-03、WEB-04）
- STAB-05 旧系统等功能性能对照（STAB-02）
- STAB-06 资源回归阈值与发布报告（STAB-04、STAB-05）
- SEC-07 最终修复与安全结论（SEC-03）
- REL-02 第二根同型号首次安装（UPD-09、AP-11）
- REL-03 第二设备恢复复验（REL-02、REC-05）
- REL-04 逐项最终验收与缺陷收口（CALL-10、SMS-09、NAS-08、UPD-10、SEC-07、STAB-06）
- REL-06 最终100%审计与交接（REL-03、REL-04、FWD-22、NKN-11、STAT-09、BLE6-04）
- NKN-09 弱设备并发与断线恢复（NKN-08）
- NKN-11 用户流程及终验（NKN-08、NKN-09）
- STAT-09 统计页面、关闭验收与文档（STAT-08）
- BLE0-04 固定支持矩阵与降级入口（BLE0-03）
- BLE4-04 Windows/Android模拟接线与布局（BLE4-03）
- BLE5-01 独立路由与构建契约（BLE4-04）
- BLE5-02 真实Pages配置器部署（BLE5-01）
- BLE5-03 发布/离线手册（BLE5-02）
- BLE6-01 单独授权与恢复窗口（BLE0-04）
- BLE6-02 Windows与Android真实互操作（BLE6-01、BLE5-03）
- BLE6-03 无USB/断网恢复与失败回退（BLE6-02）
- BLE6-04 BLE完整证据与交接（BLE6-03）

[动作验收条件与人员安排](../progress/remaining.md)按原口径保留。自动化通过不能说明实机拨号、真实投递、手机使用或外网中继成功。
