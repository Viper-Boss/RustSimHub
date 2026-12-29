<div align="center">

# RustSimHub

**把 SIM 卡留在 4G 棒子里，在浏览器里收短信、接电话。**

[English](README.en.md)　·　[快速上手与升级 v1.235](docs/release/quick-start.md)　·　[连接设备](#连接设备)　·　[家庭座机](docs/SIP-HOME-PHONES.md)　·　[配对 NAS](#接入-nassimhub)　·　[实机记录](#实机记录)　·　[参与开发](#参与开发)

[![Rust CI](https://github.com/Viper-Boss/RustSimHub/actions/workflows/rust.yml/badge.svg?branch=main)](https://github.com/Viper-Boss/RustSimHub/actions/workflows/rust.yml)
[![License](https://img.shields.io/badge/AGPL--3.0--only-006b62.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/overview-arctic.png">
  <img src="docs/assets/screenshots/overview-porcelain.png" alt="RustSimHub 总览。顶部是预付费卡倒计时，下方显示蜂窝信号、Wi-Fi、转发服务和设备温度" width="100%">
</picture>

<sub>应用 198 · 合成数据与遮罩号码 · <a href="docs/assets/screenshots/overview-porcelain.png">浅色</a> / <a href="docs/assets/screenshots/overview-arctic.png">深色</a> / <a href="docs/assets/screenshots/mobile-overview.png">手机</a></sub>

</div>

RustSimHub 是一套运行在高通 MSM8916 设备上的开源通信固件。已安装的棒子用 USB 数据线连电脑即可打开控制台。连上 Wi-Fi 后，也能用同一局域网内的手机或电脑访问。**收件箱、通话记录和转发规则都留在棒子上。** 关掉浏览器，设备仍能按规则投递新消息。日常使用无需 NAS 或云端账号。

> **[v1.235 下载](https://github.com/Viper-Boss/RustSimHub/releases/tag/v1.235)**　提供 UFI003_MB_V02 和 UFI001C_MB_V01 的签名应用更新包。原厂设备请先看[初装与恢复限制](docs/release/quick-start.md)，本版没有整机刷写包。项目免费开源，官方不售卖激活码。

## 一张备用卡，三种日常用法

总览和硬件状态截图来自应用 198。下方短信、通话和转发示例沿用早期版本的演示数据，具体布局以设备为准。

### 漫游卡收短信，通知走 Wi-Fi

人在国内，境外号码还要收银行或运营商的短信。只要这张卡能在当地网络注册并接收短信，普通蜂窝数据就可以保持关闭。棒子通过移动网络收短信，再通过 Wi-Fi 把通知发往你选的通道。

1. 打开 **短信转发 → 发送通道**，添加钉钉群机器人、Bark 或其他目标。点击 **测试**，核对接收端是否收到合成通知。
2. 在 **转发规则** 里选发件人、关键词和发送内容。群聊可选「仅发送通知」，需要原文时再选「发送完整正文和发送方」。
3. 在 **设置与补发** 开启转发。下一条符合规则的短信到达后，打开 **转发记录** 核对投递结果。

转发默认关闭。**测试按钮是灰色的？** 先看总览中的转发服务状态。设备可以保存通道配置，但实际投递还需要安装并启动转发服务。测试通知只验证通道，真实短信还要匹配已启用的规则。

<table>
  <tr>
    <td width="50%"><a href="docs/assets/screenshots/sms-workspace.png"><img src="docs/assets/screenshots/sms-workspace.png" alt="桌面收件箱，左侧短信列表、中间正文、右侧验证码"></a></td>
    <td width="50%"><a href="docs/assets/screenshots/forwarding-records.png"><img src="docs/assets/screenshots/forwarding-records.png" alt="深色转发记录页，逐条展示事件、目标和投递状态"></a></td>
  </tr>
  <tr>
    <td valign="top"><strong>找到验证码</strong><br>宽屏可同时看列表、原文和验证码。手机上点「验证码」单独查看。误删的短信可从回收站恢复。</td>
    <td valign="top"><strong>查清投递结果</strong><br>每个目标都有独立回执。遇到「结果不明」，先核对接收端和原操作，避免重复发送。</td>
  </tr>
</table>

<details>
<summary><strong>查看全部通知通道和可发送的内容</strong></summary>

| 用途 | 可选通道 |
| --- | --- |
| 个人推送 | Bark、Gotify、Server酱、PushPlus |
| 群聊与机器人 | 钉钉、企业微信、飞书、Telegram |
| 自建服务 | HTTPS Webhook |
| 邮件 | SMTP over TLS，需构建时启用 `smtp-production-candidate` |

短信可仅发通知、发送脱敏正文或完整正文。**未接来电、已接来电、主动拒接、主动呼叫**各有独立选项。通话结束后，选中的通道会收到对方号码和时间。

启用转发后，设备还会向首个可用目标发送免费开源声明。计划时间为首次启用后第 14、60、180 天，此后每 365 天一次。[查看调度逻辑](crates/core/src/opensource_notice.rs)

</details>

### 用电脑耳麦接打电话

在 **电话** 页允许麦克风访问。浏览器通过 WebRTC 传送声音，棒子里的 SIM 卡负责拨号和接听。接通后可用拨号盘操作语音菜单。通话页会分别显示电话接通状态、麦克风和声音播放状态。

**有 4G 信号也可能只能收短信。** 如果一直显示「正在拨号」，先到 **SIM 与调制解调器** 核对驻网状态。VoLTE 通话还取决于运营商开通情况、设备语音配置和 IMS 注册。若已接通却听不到声音，再检查浏览器的播放权限和音频连接。[打开电话页截图](docs/assets/screenshots/phone-workspace.png)

### 给每张预付费卡记住下一个到期日

在 **系统设置 → 预付费卡激活倒计时** 为当前卡单独开启提醒，填入上次有效通信日期，选择已有推送通道。总览顶部会显示剩余天数和预计到期日。到期前 **15 天至 1 天**，每天提醒一次。

按通信周期计时的卡，可在确认短信发送成功、主动呼叫接通或手动重计后更新日期并收到通知。**180 天和 6 个自然月可以分别设置。** 运营商要求充值或续订套餐时，请使用独立截止日。一次免费通话可以重置本地计时，实际有效期仍以运营商为准。[倒计时规则与测试](docs/prepaid-activation-countdown.md)

<details>
<summary><strong>展开手机界面、通话控制、转发规则与网络管理截图</strong></summary>

<p align="center">
  <img src="docs/assets/screenshots/mobile-overview.png" alt="手机总览，白瓷青绿主题" width="36%">
  <img src="docs/assets/screenshots/mobile-messages.png" alt="手机短信列表，浅色主题" width="36%">
</p>

![电话页的拨号盘、音频控制与最近通话](docs/assets/screenshots/phone-workspace.png)

![短信转发总开关与四类通话通知选项](docs/assets/screenshots/forwarding-workspace.png)

![网络页的 Wi-Fi 列表、实时速率与蜂窝流量限额](docs/assets/screenshots/network-workspace.png)

</details>

## 连接设备

**已经装好 RustSimHub** 的设备，可以从 USB 开始。

1. 用数据线连接电脑，等待 USB 网卡出现。按安装时提供的地址打开控制台。通用 USB 配置的默认地址是 `https://10.55.0.2:8443`。
2. 先核对交付记录里的设备证书。首次使用时，用本机设置码创建管理员。已有账号直接登录。
3. 打开 **网络**，选择 Wi-Fi 并试连。确认新地址能访问后保存。回到 **总览**，分别看 SIM 是否驻网、Wi-Fi 是否连通、转发服务是否运行。

想控制用量，可以在 **网络** 页设置月度流量限额和重置日。总览里的 CPU、内存和温度卡片可以点开看趋势，升级前还可检查应用区剩余空间。[网络诊断](docs/network-diagnostics.md) · [硬件监测](docs/VALIDATION-FIRMWARE-HEALTH.md)

**还在用原厂系统** 的设备，请先核对板号、整机备份和恢复入口。同一芯片的不同板型可能使用不同分区和语音配置。请使用与本机匹配的材料。[硬件基线](docs/HARDWARE-BASELINE.md) · [兼容性与恢复方式](docs/release/compatibility.md) · [安装、升级与恢复](docs/release/install-and-recover.md) · [已知限制](docs/release/known-limitations.md) · [安装包说明](docs/generic-flash-pack.md)

## 接入 NasSimHub

一根棒子可以独立运行。想在同一个收件箱里查看多张卡的短信，或在拨号前选择线路，可以把它们接入 [NasSimHub](https://github.com/Viper-Boss/NasSimHub)。每根棒子原有的转发规则仍然保留。

1. 在棒子 **总览** 确认蜂窝已注册、Wi-Fi 已连接。在 **硬件状态** 查看当前版本和应用分区剩余空间。
2. 在可信局域网里打开 NAS 的 **设备 → SIM 节点配对**。核对发现的设备或手动填入地址。支持新版配对且未绑定的棒子可用棒子管理员账号验证。一根棒子同时只授权一台 NAS。
3. 如果只想在 NAS 上看短信，继续由棒子推送，保持 **汇总短信** 开启、**NAS 额外转发** 关闭。发短信和接管电话还可以逐卡选择。

NAS 信号格需要当前已注册 SIM 的有效采样。换卡后先核对线路和号码，再收发消息。请勿向公网开放管理页和 7602 端口。

<details>
<summary><strong>升级前，怎样检查应用分区的可用空间？</strong></summary>

[![硬件状态中的 CPU、内存、温度、分区容量及使用趋势](docs/assets/screenshots/hardware-198.png)](docs/assets/screenshots/hardware-198.png)

检查 **应用分区** 的可用空间。签名应用包必须匹配板型，每台都要等到版本确认后再处理下一台。[查看升级核验](docs/VALIDATION-APPLICATION-198.md)

</details>

## 实机记录

| 想确认什么 | 实测结果 |
| --- | --- |
| 四台升级后都连回 NAS 了吗？ | **4 台全部重新注册**，每条线路均返回号码和信号。逐台核对 43 份网页资源，保留 197 和 196。此次未实拨或发送短信。[应用 198](docs/VALIDATION-APPLICATION-198.md) |
| 真实短信到群里了吗？ | 一台 UFI001C 收到运营商回复后自动转发。设备回执和群聊收件均已核对。[固件 181](docs/VALIDATION-SMS-AND-FORWARDING-181-20261213.md) |
| 电话接通时会漏掉开头吗？ | 一次网页外拨从接通到音频激活约 **0.58 秒**，使用者听全了第一句。长通话和不同运营商仍需复测。[通话记录](docs/VALIDATION-APPLICATION-190.md) |
| 升级后核对了什么？ | 两种板型、三台设备完成签名升级，逐台核对 43 份网页资源并保留三个旧版本。三台转发服务均在运行。[固件 191](docs/VALIDATION-APPLICATION-191.md) |
| 每日提醒验证到哪一步？ | 已用模拟时钟和通道核对换卡、重计、去重与回执。真实套餐到期前的连续推送待实测。[提醒回执](docs/VALIDATION-PREPAID-RECEIPTS.md) |

<details>
<summary><strong>接通后，开头几秒的声音去哪了？</strong></summary>

一次外拨接通后，设备用了 4.28 秒才完成音频激活，其中音频启动本身只占约 145 毫秒。当时浏览器每 4 秒才查询一次通话状态，如果对方刚好在查询后接听，下一次查询前的问候语就可能漏掉。

现在，用户拨号或接听后，持有通话控制权的浏览器会在前 10.5 秒内每 350 毫秒查询一次状态，随后降低频率。上表的 0.58 秒来自改动后的一次实拨。[排查与实现记录](docs/VALIDATION-CALL-ANSWER-20261216.md)

</details>

[完整验收清单](docs/progress/remaining.md) · [里程碑口径](docs/PROGRESS-SCALE.md) · [进度看板](https://viper-boss.github.io/RustSimHub-progress/)

## 参与开发

想改工作台，先在开发机上用 **Node.js 22** 跑三组测试。它们使用模拟数据，无需插卡或连接设备。

```sh
git clone https://github.com/Viper-Boss/RustSimHub.git
cd RustSimHub
node tools/test-web-daily-sms.mjs
node tools/test-web-daily-phone.mjs
node tools/test-web-forwarding.mjs
```

网页资源随 Edge 一起打包，设备端无需运行 Node.js。排查短信转发时，可以从表格前三行的模块入手。

| 环节 | 代码入口 | 重点 |
| --- | --- | --- |
| 浏览器操作 | [工作台](crates/edge/src/web/workspace/) · [Edge](crates/edge/) | 页面状态、HTTPS 请求、会话与权限 |
| 设备收件 | [Core](crates/core/) · [Storage](crates/storage/) | SIM 身份、入库、已读与删除记录 |
| 消息投递 | [Forwarder](crates/forwarder/) | 规则匹配、队列、重试和目标回执 |
| 电话与音频 | [Media](crates/media/) · [ALSA / Opus](native/audio-alsa/) | 通话控制权、WebRTC 与双向音频 |
| 系统维护 | [网络](crates/network-agent/) · [指示灯](crates/status-led/) · [更新](crates/update/) | 链路状态、灯效优先级和签名回退 |

<details>
<summary><strong>Linux 工作区、原生音频和浏览器回归</strong></summary>

使用 [固定的 Rust 工具链](rust-toolchain.toml)，在仓库根目录执行。原生音频测试还需要 `pkg-config`、`libasound2-dev` 和 `libopus-dev`。

```sh
cargo fmt --all -- --check
cargo check -p rustsimhub-core --no-default-features --locked
cargo test --workspace --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --manifest-path native/audio-alsa/Cargo.toml --locked
```

[Linux CI 环境](.github/workflows/rust.yml) · [Chromium 与 Playwright](.github/workflows/console-browser.yml) · [ARM64 交叉编译](docs/local-cross-build.md)

</details>

[短信提交与回执](docs/sms-send.md) · [网页音频](docs/web-media.md) · [状态灯规则](docs/status-led.md) · [NAS 兼容](docs/nas-adapter/README.md) · [接口与权限](docs/security/interface-inventory.md)

## 开源与安全

由 **Viper Boss** 发起，按 [AGPL-3.0-only](LICENSE) 发布。感谢 AirSimHub 和 NasSimHub 的板级适配与通信实践。复用内容及来源见 [NOTICE.md](NOTICE.md)。

发现安全问题请按 [安全政策](SECURITY.md) 私下报告。公开提交前请移除手机号、SIM 标识、短信正文、凭据及原始设备日志。
