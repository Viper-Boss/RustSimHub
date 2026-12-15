# 预付费卡激活倒计时 · 模拟时间与模拟通道验收说明

对应任务：#297。所有验证均可在无真机、无真实运营商通信、无真实外部推送渠道的前提下离线完成。

## 1. 单元测试直接验收（模拟时钟 + 模拟存储 + 模拟通道）

在 Linux 构建环境执行：

```bash
cargo test -p rustsimhub-core prepaid::tests -- --nocapture
```

已内置覆盖以下核心场景（均使用显式 `now_unix` 模拟时间戳与内存/临时目录存储）：

1. **16 / 15 / 1 / 0 天边界（`boundary_16_15_1_0_days_and_no_inferred_suspension`）**：
   - 距到期 16 天：状态 `ok`，不生成每日提醒。
   - 距到期 15 天：状态 `warning`，生成当天 1 条「预付费卡激活提醒」；同一当地自然日内再次轮询不重复发送。
   - 距到期 1 天：状态 `warning`，生成当天提醒。
   - 距到期 0 天：状态 `expired`（首页显示「已到期 · 需核实」，绝不推断已停机），不再发每日提醒。
2. **换卡隔离与重启恢复（`sim_swap_isolation_reboot_persistence_and_default_off`）**：
   - 使用 `SimFingerprint`（32 字节设备密钥 HMAC）作为键；换入未开启的新卡默认 `enabled = false`；持久化到 `prepaid-activation.json` 重载后换回原卡配置完整恢复。
3. **时区边界与短期断网不补发（`timezone_boundary_and_short_offline_no_backfill`）**：
   - `UTC+08:00` 在 UTC 15:00（当地 23:00，剩 16 天）不发提醒；UTC 16:00（当地次日 00:00，剩 15 天）立即触发提醒。
   - 模拟 6 月 16–18 日离线、6 月 19 日恢复：只生成 6 月 19 日当天 1 条提醒，不补发历史多日提醒。
4. **重计与当日提醒并发 + 事件去重 + 过期事件不倒推（`every_reset_pushes_even_after_daily_reminder_and_dedups_stale_or_duplicate_events`）**：
   - 当天已发过每日提醒后，主动短信发送成功仍立即生成「预付费卡已重新计时」。
   - 相同 `event_id`（多段短信、通话状态重复上报、按钮连点）去重不重复推。
   - 早于 `last_activity_at` 的旧事件不会倒推最新日期。
   - 第二次独立有效事件（如外呼实际接通）再次生成重计推送。
5. **独立硬截止日与无起点提示（`hard_deadline_not_pushed_by_ordinary_sms_and_needs_setup_when_missing_start`）**：
   - 开启但未录入可靠起点时状态为 `needs_setup`，绝不以开机或首次开启时间冒充有效通信时间。
   - 独立设置的 `hard_deadline` 不会被普通外呼或短信推迟，推送文本同时注明本地通信推算日与未顺延的硬截止日。
6. **自然月与套餐截止日模式（`calendar_months_and_plan_expiry_mode`）**：
   - 校验 8 月 31 日 + 6 个自然月正确对齐到平年 2 月 28 日 / 闰年 2 月 29 日。
   - `plan_expiry` 模式下普通短信不自动顺延套餐日期，须手动确认新套餐截止日并推送，且按 `request_id` 防连点重复。

## 2. 转发队列复用与通道失败重试去重验证

- Core 通过 `ForwardingController::enqueue_prepaid_notice` 复用现有转发目标（钉钉、Bark、Webhook、Telegram 等）与 `rustsimhub_forwarder::Queue::enqueue_notice`。
- 每条提醒/重计推送使用确定性 `dedup_key` 写入 `jobs.message_id`，受 SQLite `UNIQUE(message_id, target_id, generation)` 约束：
  - 通道瞬时失败后由既有 forwarder worker 按原有退避/回执机制处理，重试不会产生第二条队列作业。
  - 若转发未启用或无可用目标，Core 返回 `forwarding_disabled` / `target_unavailable`，本地已重计的日期与原因**仍原子持久保留**，并在 `last_notice` 中明确记录失败原因供首页提示。
- 推送载荷仅包含提醒元数据（卡别名/短标签、触发原因、重计时间、预计截止日、下次提醒日、所需操作），不含短信正文、验证码、完整号码或原始 SIM 标识。
