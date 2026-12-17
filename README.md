<div align="center">

<a href="README.md">
  <img src="docs/assets/hero.svg" alt="RustSimHub — 面向 MSM8916 4G 设备棒的独立开源通信系统" width="100%">
</a>

<p>
  <strong>简体中文</strong> · <a href="README.en.md">English</a> · <a href="https://viper-boss.github.io/RustSimHub-progress/">实时进度看板</a> · <a href="#界面实景">界面实景</a> · <a href="#系统架构">系统架构</a> · <a href="#本地开发与测试">快速验证</a>
</p>

<p>
  <a href="https://github.com/Viper-Boss/RustSimHub/actions/workflows/rust.yml"><img src="https://github.com/Viper-Boss/RustSimHub/actions/workflows/rust.yml/badge.svg" alt="Rust CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-AGPL--3.0--only-0d9488?style=flat-square" alt="License AGPL-3.0-only"></a>
  <img src="https://img.shields.io/badge/Hardware-MSM8916%20%C2%B7%20UFI003%20%2F%20UFI001C-1d4ed8?style=flat-square" alt="Hardware MSM8916 UFI003 / UFI001C">
  <img src="https://img.shields.io/badge/Rust-23%20Crates%20%C2%B7%20forbid(unsafe__code)-ea580c?style=flat-square" alt="23 Crates forbid(unsafe_code)">
  <a href="docs/PROGRESS.md"><img src="https://img.shields.io/badge/Milestone-P0--P7%20%C2%B7%2081.5%25-0f766e?style=flat-square" alt="Milestone 81.5%"></a>
  <a href="https://viper-boss.github.io/RustSimHub-progress/"><img src="https://img.shields.io/badge/Dashboard-Live%20Progress-0891b2?style=flat-square" alt="Live Progress Dashboard"></a>
</p>

<p>
  <strong>把插着 SIM 卡的 4G 随身 Wi-Fi 棒变成完全由你掌控的独立通信中枢。</strong><br>
  运行于 Qualcomm Snapdragon 410 (MSM8916) · Debian ARM64 与纯 Rust 用户态 · 短信 · 网页语音通话 · 10 通道转发 · 预付费保号倒计时
</p>

</div>

---

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/overview-arctic.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/screenshots/overview-porcelain.png">
  <img src="docs/assets/screenshots/overview-porcelain.png" alt="RustSimHub 工作空间控制台真实界面" width="94%">
</picture>

<p><sub>▲ 基于仓库真实前端资产（<code>crates/edge/src/web/workspace/</code>）在本地浏览器采集的高清实景截图；展示内容全部为<strong>100% 合成演示数据</strong>（无真实号码、IMSI/ICCID、短信或凭据）。会根据 GitHub 亮/暗色主题自动切换预览。</sub></p>

</div>

> [!NOTE]
> **完全免费开源声明（反倒卖提示）**：RustSimHub 由 **Viper Boss** 免费制作并以 **AGPL-3.0-only** 协议开源于 [Viper-Boss/RustSimHub](https://github.com/Viper-Boss/RustSimHub)。本软件没有任何付费授权、激活码或闭源收费版；如果您是付费购买获得此固件或软件，请警惕欺诈。短信转发内置定时开源声明提醒（默认在开启后 2 周、2 个月、6 个月及此后每年推送一次）。

---

## 为什么选择 RustSimHub？

| 设计支柱 | 核心实现与安全边界 |
| :--- | :--- |
| **🔒 本地优先与主权可控** | 首任所有者通过 USB 可信通道或临时设置码完成本地认领；浏览器会话基于 **Ed25519** 签名验证，私钥仅留存本机。所有消息、通话记录与配置均保存在设备 SQLite 中，不强制绑定任何第三方云账户。 |
| **🦀 安全内存边界** | 核心 23 个 Rust Crate 全局强制 `#![forbid(unsafe_code)]`；仅在独立的 `native/audio-alsa/` 音频进程中与 ALSA / Opus C 库交互，并通过故障隔离防止单模块影响整机通信。 |
| **🛡️ 显式操作护栏** | 短信提交遇到弱网断开或回执丢失时**拒绝盲目自动重发**（显式标记 `Unknown` 等待人工核对）；短信转发**默认关闭**且仅以只读方式读取消息；蜂窝数据开关与数据漫游启用均有显式确认与等待窗口，严防误跑流量。 |
| **🔌 双板适配与零依赖前端** | 同时覆盖 **UFI003_MB_V02** 与 **UFI001C**（包括双板声卡路由、冷启动语音同步及状态 LED 控制）；Web 工作台直接由 `rustsimhub-edge` 原生静态内嵌提供服务，设备端**无需 Node.js**，支持 6 套亮暗配色与桌面/移动端自适应。 |

---

## 界面实景

以下截图全部直接采集自仓库当前 `crates/edge/src/web/workspace/` 真实网页源码（由本地无头 Chromium + 合成演示 API 渲染，不包含任何真实通信信息）：

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/overview-porcelain.png" alt="工作空间总览（浅色 Porcelain 主题）" width="100%"><br>
      <strong>总览工作台（Porcelain 浅色主题）</strong><br>
      <sub>顶栏集成预付费倒计时、NKN 只读活跃统计、本机号与蜂窝开关；卡片展示 4G LTE 信号仪表、温度曲线与实时连接路径。</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/overview-arctic.png" alt="工作空间总览（深色 Arctic 主题）" width="100%"><br>
      <strong>总览工作台（Arctic 深色主题）</strong><br>
      <sub>内置 Porcelain、Arctic、Ember、Violet、Rose 等多套高对比度主题，适配夜间或随身管理场景。</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/sms-workspace.png" alt="短信收件箱、详情与验证码专栏" width="100%"><br>
      <strong>短信中心 · 验证码专栏 · 回收站</strong><br>
      <sub>三栏式布局集成了收件箱筛选、正文一键复制/回复、相似度对比核查、独立验证码卡片及本地回收站保护。</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/phone-workspace.png" alt="语音拨号盘、通话控制与最近通话" width="100%"><br>
      <strong>语音拨号与网页双向音频</strong><br>
      <sub>支持完整 DTMF 键盘、手动准备/提交防误触护栏、WebRTC 双向实时通话（Alsa/Opus），兼容 UFI003 与 UFI001C。</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/forwarding-workspace.png" alt="短信与通话通知转发设置" width="100%"><br>
      <strong>10 通道转发与 4 类通话通知</strong><br>
      <sub>支持服务中断主动恢复与退避自愈（15s / 60s / 180s）、未接/已接/拒接/呼出通话通知、以及分批确认的历史短信补发。</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/forwarding-records.png" alt="转发投递回执记录（深色主题）" width="100%"><br>
      <strong>转发回执审计与失败重试</strong><br>
      <sub>每条短信、通话与系统提醒的投递状态（Queued / In-flight / Confirmed / Failed / Unknown）独立落盘可追溯。</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <img src="docs/assets/screenshots/network-workspace.png" alt="网络管理、Wi-Fi 扫描与蜂窝月流量限额" width="82%"><br>
      <strong>网络管理 · Wi-Fi 试连回滚 · 蜂窝月度流量配额</strong><br>
      <sub>支持可安全回滚的 Wi-Fi 试连、实时无线速率监控、以及不依赖运营商接口的本机蜂窝流量计量与超限断网策略。</sub>
    </td>
  </tr>
</table>

<details>
<summary><strong>📱 查看移动端自适应布局截图（390×844 手机视口）</strong></summary>
<br>
<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/mobile-overview.png" alt="移动端总览（Arctic 主题）" width="320"><br>
      <strong>移动端 · 总览（Arctic）</strong>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/mobile-messages.png" alt="移动端短信收件箱（Porcelain 主题）" width="320"><br>
      <strong>移动端 · 短信（Porcelain）</strong>
    </td>
  </tr>
</table>
</details>

---

## 核心能力矩阵

- **工作空间 Web 控制台 (`crates/edge/src/web/workspace/`)**
  - 覆盖 14 个功能页：**总览、短信、电话、网络、硬件状态、SIM 与调制解调器、蓝牙与配网、GNSS 定位、短信转发、访问与安全、进程管理、事件记录、工具与诊断、系统设置**。
  - **7 域健康汇总、并发轮询合并与离线退避**，实时采集 CPU、内存、温度、系统盘、数据区与 `app` 升级预留空间（含 32 MiB 安全线预警）。
  - **无依赖架构**：全部 HTML/CSS/ESM 直接随 Rust 二进制静态内嵌，通过严格的 Content-Security-Policy (CSP) 响应头防护。

- **短信与验证码管理**
  - 支持收件箱分页、未读/验证码过滤、一键标为已读、单条/批量软删除至本地回收站、恢复与永久清理（带**软删除抑制防回流**，防止调制解调器重新同步已删短信）。
  - 发出短信采用**一次提交 + 操作回执 (`Unknown` 围栏)**：弱网丢失响应时保留操作记录供查询，绝不静默重发扣费短信。

- **语音通话与浏览器双向音频**
  - 支持呼出拨号、来电接听/拒接、挂断、A–D 扩展 DTMF 按键与手动准备两段式操作；挂断与重启均有**状态机边界保护**，防止刷新网页后丧失控制权。
  - 通过隔离进程 `native/audio-alsa/`（Opus 编解码 + ALSA PCM）经 WebRTC 与浏览器实时传输音频；已针对 **UFI003** 与 **UFI001C**（含冷启动 VoLTE/QMI 竞态修复）完成双机音频适配。

- **10 通道短信与通话转发 (`crates/forwarder`)**
  - **原生 Rust 独立投递守护进程**：默认关闭；支持 **Webhook、Bark、Telegram、钉钉群机器人、企业微信群机器人、飞书群机器人、Server酱、PushPlus、Gotify、邮件（SMTP TLS）**。
  - **精细规则引擎**：支持发送方、关键词、正则匹配、指定 SIM 代次、UTC 时段窗口、内容脱敏/全文/仅提醒 3 档隐私级别，以及 **4 类独立通话事件通知**（未接、已接、拒接、主动呼出）。
  - **高可靠自愈**：支持服务端异常自动恢复（15s / 60s / 180s 有界退避）、断网补齐、历史批次可控补发、以及失败任务原地安全重试。

- **预付费 SIM 卡激活/保号倒计时 (`#297`)**
  - 按 SIM 卡身份独立追踪保号周期（预设天数 / 按月 / 套餐到期日 + 独立硬截止日），到期前 **15 天每日提醒**；检测到主动呼出或手动发送短信等有效激活行为时自动重新计时并经既有转发通道推送回执。

- **网络控制、硬件与可选扩展**
  - **Wi-Fi / USB 局域网 HTTPS 访问**，支持 Wi-Fi 扫描、安全试连自动回滚与独立无屏 Setup AP 首次配网。
  - **蜂窝数据与漫游护栏**：开关均需显式二次确认与硬件状态等待窗口，配套月度流量上限策略与自动断网保护。
  - **硬件精细控制**：SIM PIN 解锁/自动解锁、双主板状态指示灯控制器 (`crates/status-led`)、GNSS 卫星定位只读能力检查、签名应用包上传与版本保留回滚 (`crates/update`)。
  - **可选扩展通道**：支持与 **AirSIM**（蓝牙/本地配对）、只读 **NAS 兼容桥接** (`crates/compat`)、以及独立受控的 **NKNGuard** 远程访问与匿名活跃安装统计集成。

---

## 系统架构

### 连接与使用模式

```mermaid
flowchart LR
    subgraph User["用户端 (桌面 / 手机浏览器)"]
        B["Web 工作台<br/>Ed25519 签名会话"]
        A["AirSIM 客户端<br/>局域网语音/短信"]
    end

    subgraph Dongle["MSM8916 4G 设备棒 (UFI003 / UFI001C)"]
        EDGE["rustsimhub-edge<br/>HTTPS / WebRTC / CSP"]
        CORE["rustsimhub-core<br/>状态机 · 策略 · 审计"]
    end

    subgraph Outbound["可选外发与扩展"]
        FW["10 通道转发队列<br/>TG / Bark / 钉钉 / 企业微信 / 飞书 / SMTP / Webhook ..."]
        NAS["NasSimHub 兼容桥<br/>只读读取短信与通话记录"]
        NKN["NKNGuard (按需)<br/>加密远程隧道"]
    end

    B <-->|"USB 网卡 / 局域网 Wi-Fi HTTPS"| EDGE
    A <-->|"局域网直连 / BLE 配对"| EDGE
    EDGE <--> CORE
    CORE -->|"默认关闭 · 显式授权"| FW
    CORE -.->|"只读兼容"| NAS
    CORE -.->|"独立监督"| NKN
```

### 设备端分层与 23-Crate 工作区布局

```mermaid
flowchart TB
    WEB["静态前端 crates/edge/src/web/<br/>工作空间 HTML/CSS/ESM · 零 Node.js"] --> EDGE["rustsimhub-edge<br/>API v2 · Auth · Media · Compat"]
    CLI["rustsimhub-ctl<br/>本机管理 CLI"] --> CORE
    EDGE <--> CORE["rustsimhub-core<br/>核心状态机与总线调度"]
    CORE <--> DB[("SQLite 持久化<br/>rustsimhub-storage")]
    CORE --> FW["rustsimhub-forwarder<br/>独立进程 · 系统凭据隔离"]
    CORE --> AUDIO["native/audio-alsa<br/>独立 ALSA / Opus PCM 进程"]
    CORE --> LED["rustsimhub-status-led<br/>UFI003 / UFI001C 双板灯控"]
    CORE --> NET["ModemManager / NetworkManager<br/>rustsimhub-network-agent"]
    UPD["rustsimhub-update / recovery<br/>签名升级 · 回滚 · 恢复会话"] -.-> CORE
```

<details>
<summary><strong>📦 查看全部 23 个 Rust 工作区 Crates 与 Native 模块分工</strong></summary>

| 层级 | Crate / 模块 | 职责摘要 |
| :--- | :--- | :--- |
| **领域与协议** | `domain`, `wire`, `policy`, `auth` | 核心通信模型、线协议解析、`Unknown` 边界策略、Ed25519 挑战-响应与权限范围控制 |
| **核心与存储** | `core`, `core-launcher`, `storage`, `ctl` | 主通信状态机、服务进程启动器、SQLite 持久化（含软删除抑制与预付费状态）、本机 CLI |
| **边缘与接入** | `edge`, `media`, `compat`, `airsim`, `ble`, `mdns` | HTTPS 控制台与 WebRTC 信令、媒体控制、NAS 只读兼容层、AirSIM 与蓝牙配对、mDNS 发现 |
| **守护与外设** | `forwarder`, `network-agent`, `status-led`, `setup-ap` | 独立进程 10 通道转发器、NM/流量策略代理、UFI003/UFI001C 双板灯控、无网首次配网 AP |
| **更新与扩展** | `update`, `recovery`, `recovery-session`, `nkn-agent`, `usage-stats` | 签名应用升级与保留回滚、备份/恢复流程、可选 NKN 隧道代理与匿名计数统计 |
| **C-FFI 隔离区** | `native/audio-alsa` *(独立 manifest)* | 唯一允许与系统 `libasound2` / `libopus` 交互的隔离音频守护进程 |

</details>

---

## 硬件基线、工程进度与安全边界

当前代码库面向 **Qualcomm Snapdragon 410 (MSM8916)** ARM64 Linux 设备开发，主要验证目标板型为 **UFI003_MB_V02** 与 **UFI001C**（详见 [硬件基线文档](docs/HARDWARE-BASELINE.md)）。

> [!WARNING]
> **当前发布边界与刷机安全提示**：
> 1. 仓库代码和全部 16 项自动化 CI（含 Rust 工作区、浏览器集成、隔离提权集成与 CodeQL）持续在主线验证；**目前尚未宣布通用面向普通用户的正式发行固件镜像**，多机协同实网长测与部分扩展项仍在推进验收（详见 [进度总览](docs/PROGRESS.md) 与 [剩余清单](docs/progress/remaining.md)）。
> 2. 在任何实机上刷写系统或内核前，请**务必先通过 EDL 模式做完整整机备份**，并仔细核对主板型号（`UFI003` 与 `UFI001C` 请勿混刷专用镜像/灯控配置）。

### 原定 P0–P7 里程碑进度（**81.5% 已完成**，基准数据同步自 [`docs/progress/progress.json`](docs/progress/progress.json)）

| 里程碑 | 模块领域 | 已完成 / 权重 | 完成率 | 关键交付与当前注记 |
| :--- | :--- | :---: | :---: | :--- |
| **P0** | 硬件与恢复 | `7.0 / 8` | 87.5% | 已固定内核/Rootfs 工具链与 EDL 恢复基线，待多机实装回归收尾 |
| **P1** | 身份与核心 | `15.0 / 15` | **100%** | 首任所有者认领、Ed25519 会话签名、客户端配对与撤销全量闭环 |
| **P2** | 短信 | `16.0 / 17` | 94.1% | 收发、OTP 专栏、回收站、10 通道转发与补发完整上线，待实机终验 |
| **P3** | 电话与媒体 | `15.5 / 20` | 77.5% | 网页双向 WebRTC 通话、DTMF、UFI003/UFI001C 音频适配就绪，待实网长时间通话复测 |
| **P4** | 网络与远程 | `8.5 / 12` | 70.8% | Wi-Fi 试连回滚、流量限额与漫游护栏就绪，Setup AP / 远程扩展持续验证 |
| **P5** | NAS 兼容 | `5.0 / 8` | 62.5% | 只读兼容桥接已可用，待与 N1 端完成最终切换指针联调 |
| **P6** | 系统与更新 | `10.0 / 12` | 83.3% | 签名应用升级保留/回滚、双板状态灯、预付费倒计时已就绪，待实机发布演练 |
| **P7** | 发布质量 | `4.5 / 8` | 56.3% | CodeQL 扫描、浏览器自动化、隔离进程测试持续完善，待多卡长稳验收 |
| **总计** | **P0–P7 固定里程碑** | **`81.5 / 100`** | **81.5%** | 👉 更多细项与实时活动记录请访问 [**在线进度看板**](https://viper-boss.github.io/RustSimHub-progress/) |

---

## 本地开发与测试

在开发机（已安装 Rust 1.98+、Node.js 20+、Python 3.9+）可运行以下命令验证本地变更（完整清单见 [`.github/workflows/rust.yml`](.github/workflows/rust.yml)）：

```bash
# 1. Rust 工作区全部单元测试（启用全部特性）
cargo test --workspace --all-features --locked

# 2. 验证核心生产精简特性集可编译
cargo check -p rustsimhub-core --no-default-features --locked

# 3. 严格静态检查与格式校验
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# 4. 隔离音频进程测试（Linux 需安装 libasound2-dev libopus-dev pkg-config）
cargo test --manifest-path native/audio-alsa/Cargo.toml --locked

# 5. 源代码隐私与凭据模式审计
python3 tools/audit-source.py --revision HEAD

# 6. 前端控制台与安全边界测试（合成 API + 浏览器契约测试）
node tools/test-web-indicator.mjs
node tools/test-web-forwarding.mjs
node tools/test-web-daily-phone.mjs
```

---

## 文档导航

| 文档主题 | 链接 | 说明 |
| :--- | :--- | :--- |
| **硬件基线** | [`docs/HARDWARE-BASELINE.md`](docs/HARDWARE-BASELINE.md) | MSM8916、UFI003_MB_V02 与 UFI001C 分区、引脚及串口参考 |
| **进度与剩余工作** | [`docs/PROGRESS.md`](docs/PROGRESS.md) · [`docs/progress/remaining.md`](docs/progress/remaining.md) | 里程碑追踪、扩展台账与各模块待验收清单 |
| **安全政策与接口清单** | [`SECURITY.md`](SECURITY.md) · [`docs/security/interface-inventory.md`](docs/security/interface-inventory.md) | 漏洞私密报告通道、权限矩阵与外部接口边界 |
| **短信收发与存储机制** | [`docs/sim-inbox.md`](docs/sim-inbox.md) · [`docs/sms-send.md`](docs/sms-send.md) · [`docs/storage.md`](docs/storage.md) | `Unknown` 回执围栏、回收站与 SQLite 持久化设计 |
| **网页音频与预付费倒计时** | [`docs/web-media.md`](docs/web-media.md) · [`docs/prepaid-activation-countdown.md`](docs/prepaid-activation-countdown.md) | WebRTC 音频隔离架构、预付费保号提醒与自动重计 |
| **无线配网与双板灯控** | [`docs/wifi-provisioning.md`](docs/wifi-provisioning.md) · [`docs/status-led.md`](docs/status-led.md) | Setup AP 配网、Wi-Fi 试连回滚与 UFI003/UFI001C 指示灯状态机 |
| **平台运行时与恢复指南** | [`docs/platform-runtime.md`](docs/platform-runtime.md) · [`docs/recovery-clients.md`](docs/recovery-clients.md) | 系统服务、NAS 客户端兼容性与异常恢复方案 |

---

## 安全披露与开源协议

- **安全漏洞披露**：发现潜在安全问题或疑似凭据泄漏，请严格遵循 [`SECURITY.md`](SECURITY.md)，**切勿在公开 Issue 中粘贴原始扫描堆栈、设备密钥或测试凭据**。
- **开源协议**：本项目采用 **`AGPL-3.0-only`** 协议发布（详见 [`LICENSE`](LICENSE) 与 [`NOTICE.md`](NOTICE.md)）。如您修改、分发或通过网络向他人提供本软件服务，请遵守 AGPL-3.0 的相应源码公开义务。
- **致谢与参考生态**：由 **Viper Boss** 发起并维护；在协议设计与生态兼容性方面借鉴并致谢 **AirSimHub** 与 **NasSimHub** 的既有实践。
