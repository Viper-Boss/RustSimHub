# RustSimHub 与 NasSimHub 通信状态联调

2026-12-27 · `codex/communications-32` · [配套 NAS 功能分支](https://github.com/Viper-Boss/NasSimHub/tree/codex/communications-32)

本轮只交付源码和离线验证。基线 `b02357ac0b967556573be4834a68886146968ae4`，本次节点源码 `f3a713c5cf3080023e1c9e05bdee7a0b874a5648`。原始里程碑完成度保持 **81.5%**，NAS 实机联调仍待验收。

## 设备侧的变化

| 范围 | 新证据 | 解释边界 |
| --- | --- | --- |
| 1–3 | Core 按 SIM 代次记录首次观察到 SIM、注册和 IMS 的开机秒数，返回管理状态与注册分类 | 首次观测受进程启动和采样周期影响。LTE 信号、IMS 状态和实际通话承载分别展示 |
| 4–5 | 设备健康服务读取本次和上次启动的有限内核日志，提取 Wi-Fi 关联、调制解调器启动、复位次数、最近原因类别与恢复间隔 | 未发现证据时保留未知。记录已轮转时无法推断历史总数。原日志不经接口传输 |
| 6–8 | 节点控制台展示时间轴和上次启动记录，NAS 负责跨启动事件、持续异常通知和逐项扣分 | 四节点故障演练在配套仓库，用模拟数据验证断网、来电、换卡和升级暂停 |
| 14 | 对照本次 SIM 首次观测、注册状态及新鲜网络样本，附带数据漫游策略 | 设备本地控制数据连接。NAS 不远程开通数据漫游。策略与当前是否计费是两个概念 |
| 28 | 在已授权的已读同步中，可按本页已知短信查询转发队列各状态、时间、渠道类型与规则序号 | 受授权、SIM 代次和配置版本限制。服务商受理不能证明收件终端已读 |

## 混合版本

- `boot_stages`、`radio_boot`、`previous_radio_boot`、`registration` 与 `data_roaming_policy` 都是可选字段。旧系统缺少新的健康服务时，NAS 保留缺项。仅升级应用无法补出内核复位时间。
- `read-sync-v1` 使用原授权和响应认证。只有请求 `include_delivery` 且身份符合要求才返回 `delivery`。限制在既有短信范围内，省略正文、目标、凭据及服务商原始响应。无可校验回执时不显示已投递。
- SMS 同步和节点独立转发各自保留。升级此分支不会替用户启用 NAS 重复转发，也不会调整原有硬件权限。

## 隔离验证

在 Linux 工作副本使用已缓存的依赖执行。WSL 镜像网络下的回环套接字测试单独运行在临时网络命名空间。两次测试合计 **1,967 项通过，32 项忽略，0 项失败**。忽略项不计入通过数。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --offline --all-targets --all-features --locked -- -D warnings
cargo test --workspace --offline --no-fail-fast -- --skip egress::tests
unshare -Urn bash -c 'ip link set lo up && cargo test --offline -p rustsimhub-forwarder --lib egress::tests'
python3 -m unittest discover -s tools/system -p test_device_health.py -v
node tools/test-web-device-health.mjs
```

健康服务脚本另有 8 项隔离测试通过，控制台健康检查通过。Rust 工具链提示上游 `proc-macro-error2 v2.0.1` 存在未来兼容性警告。没有为消除警告修改外部依赖。

## 下一步验收

先核对升级前后的旧客户端和旧健康服务显示，再确认真实新启动的时间轴、换卡隔离、漫游提示及实际通话承载。此次没有签发镜像、写入设备、重启服务、拨打电话、发送短信或操作基带与 NV。

## English summary

This branch adds optional boot observations, bounded reset evidence, a fresh data-roaming policy hint and scoped SMS delivery summaries for a paired NAS. The NAS owns incident retention, alert debounce, scoring and the offline four-stick exercise. Missing evidence remains unknown. An accepted push is not proof of phone delivery. The companion NAS guide covers user workflows and test commands. Device deployment, carrier calls and live roaming remain unverified. The original milestone score stays at 81.5%.
