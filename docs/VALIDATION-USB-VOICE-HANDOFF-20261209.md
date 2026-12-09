# USB 通话交接的模式和记录边界

RustSimHub「设置 → USB 通话」可读取和保存管理员选定的模式。保存时核对当前 USB 绑定代次及上次读取的选择。换绑时恢复默认的独立运行偏好。仅向当前绑定的 NAS 签名公开模式偏好。

此阶段 NasSimHub 仍只读取 USB 绑定和遥测。选择 NasSimHub 时，固件显示等待通话链路就绪，实际模式保持独立。现有 USB 状态服务还未把棒子注册为拨号线路。

通话存储已实现供通话控制器接线的内存日志。该路径保留同一套通话状态、操作回执和幂等检查，通话号码和操作正文不写入本地 SQLite 主库、WAL 或备份。既有独立历史继续使用主库，托管通话标识也不进入本地来电指示记录。通话活跃或存在结果未确认的操作时，日志切换拒绝执行。

待接入 NasSimHub 的线路、已绑定 USB 对端的呼叫控制、通话租约和双向 PCM。实际切换前需验证旧通话已结束，切回后需验证同一笔已结束通话不会进入本地历史。真实呼叫和两端录音检查需要装有可拨号 SIM 的测试棒。

## 验证

- `cargo +1.98.0 test --offline --locked -p rustsimhub-storage call` 执行 15 项通话回归，覆盖旧记录保留、状态未确认拒绝切换及内存记录不进入备份。
- USB 授权专项验证允许所有者保存当前绑定的设置，拒绝未绑定及旧代次写入，并在更换 NAS 后复位。NasSimHub 继续接受未返回模式字段的固件。
- RustSimHub [0cb350bd](https://github.com/Viper-Boss/RustSimHub/commit/0cb350bd7388c1d17413c232f512cfc323528553) 的固定源码通过 ARM64 发布构建，Core、Edge、转发器、控制工具及 USB 供网二进制的 ELF 架构均校验通过。NasSimHub [ab0759f](https://github.com/Viper-Boss/NasSimHub/commit/ab0759f3213adf000839d58e08c5c6ef55fcb3da) 通过 Go USB 测试、网页类型检查和两项页面回归。
- 本轮在开发环境验证，未写入测试棒或实际发起通话。P0–P7 整体验收 **81.5%**。
