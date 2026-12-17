<div align="center">

<a href="README.en.md">
  <img src="docs/assets/hero-en.svg" alt="RustSimHub — Independent Open-Source SIM Communication System for MSM8916" width="100%">
</a>

<p>
  <a href="README.md">简体中文</a> · <strong>English</strong> · <a href="https://viper-boss.github.io/RustSimHub-progress/">Live Progress Dashboard</a> · <a href="#real-interface-gallery">Screenshots</a> · <a href="#system-architecture">Architecture</a> · <a href="#local-development--verification">Quickstart</a>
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
  <strong>Turn a Qualcomm 4G USB dongle with a SIM card into an independent communication hub 100% under your control.</strong><br>
  Powered by Snapdragon 410 (MSM8916) · Debian ARM64 &amp; Safe Rust · SMS · Browser WebRTC Voice · 10-Channel Forwarding · Prepaid Guard
</p>

</div>

---

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/overview-arctic.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/screenshots/overview-porcelain.png">
  <img src="docs/assets/screenshots/overview-porcelain.png" alt="RustSimHub Workspace Console Real UI" width="94%">
</picture>

<p><sub>▲ High-DPI screenshots captured directly from the actual frontend assets (<code>crates/edge/src/web/workspace/</code>) running in headless Chromium with <strong>100% synthetic demo data</strong> (zero real phone numbers, IMSI/ICCIDs, SMS content, or credentials). Automatically adapts to GitHub's light/dark theme. <em>(Note: built-in workspace UI strings are currently localized in Simplified Chinese.)</em></sub></p>

</div>

> [!NOTE]
> **100% Free & Open-Source Notice**: RustSimHub is freely created by **Viper Boss** and open-sourced under **AGPL-3.0-only** at [Viper-Boss/RustSimHub](https://github.com/Viper-Boss/RustSimHub). There is no paid license, activation key, or commercial edition — if you were charged to purchase this software, you were scammed. When SMS forwarding is enabled, a built-in bilingual open-source notice is scheduled by default at 2 weeks, 2 months, 6 months, and annually thereafter.

---

## Why RustSimHub?

| Design Pillar | Implementation & Safety Guarantees |
| :--- | :--- |
| **🔒 Local-First Ownership** | First-owner enrollment runs over trusted USB or a one-time setup code. Browser sessions authenticate via **Ed25519** signatures with private keys kept locally on the client. Messages, call history, and policies stay in on-device SQLite with zero mandatory cloud dependency. |
| **🦀 Memory-Safe Core** | All 23 workspace Rust crates enforce `#![forbid(unsafe_code)]`. Only the isolated `native/audio-alsa/` worker links C libraries (`ALSA` / `Opus`), preventing audio driver faults from affecting core modem operations. |
| **🛡️ Explicit Operation Fences** | Outbound SMS never silently retries on uncertain receipts (explicit `Unknown` state awaits operator verification). Message forwarding ships **disabled by default** with read-only inbox access. Cellular data and roaming toggles require explicit confirmation and state-settle guards to prevent unintended data usage. |
| **🔌 Dual-Board & Zero-Node UI** | Supports both **UFI003_MB_V02** and **UFI001C** (including dual-board voice audio routing, cold-boot VoLTE synchronization, and LED status control). The Web Console is statically embedded into `rustsimhub-edge` — **no Node.js runtime on device**, featuring 6 responsive themes for desktop and mobile. |

---

## Real Interface Gallery

Every screenshot below was captured directly from the live `crates/edge/src/web/workspace/` implementation rendered with synthetic demo fixtures:

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/overview-porcelain.png" alt="Workspace Overview (Porcelain Light Theme)" width="100%"><br>
      <strong>Workspace Overview (Porcelain Light)</strong><br>
      <sub>Top bar with prepaid SIM countdown, read-only NKN active counts, local line number, and cellular data switch; cards track LTE signal gauge, temperature sparklines, and live link paths.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/overview-arctic.png" alt="Workspace Overview (Arctic Dark Theme)" width="100%"><br>
      <strong>Workspace Overview (Arctic Dark)</strong><br>
      <sub>Ships with multiple curated color systems (Porcelain, Arctic, Ember, Violet, Rose, Dark) across desktop and mobile viewports.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/sms-workspace.png" alt="SMS Inbox, Detail View, and Dedicated OTP Column" width="100%"><br>
      <strong>SMS Inbox · OTP Column · Recycle Bin</strong><br>
      <sub>Three-pane workspace with unread/OTP filtering, one-click copy/reply, duplicate-candidate comparison, dedicated OTP panel, and local soft-delete recycle bin.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/phone-workspace.png" alt="Voice Dialpad, Call Controls, and Call History" width="100%"><br>
      <strong>Dialer &amp; Two-Way Browser Audio</strong><br>
      <sub>Full DTMF keypad, prepare/submit fencing against accidental dials, WebRTC two-way audio (ALSA + Opus), and dual-board UFI003 / UFI001C voice support.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/forwarding-workspace.png" alt="SMS and Call Notification Forwarding Settings" width="100%"><br>
      <strong>10-Channel Forwarding &amp; Call Alerts</strong><br>
      <sub>Supports explicit outage recovery + bounded 15s / 60s / 180s auto-recovery, 4 independent call alert rules (missed/answered/rejected/outgoing), and batched history backfill.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/forwarding-records.png" alt="Forwarding Delivery Audit Log (Arctic Dark)" width="100%"><br>
      <strong>Delivery Receipts &amp; In-Place Retry</strong><br>
      <sub>Every SMS, call notification, and system alert delivery state (Queued / In-flight / Confirmed / Failed / Unknown) is durably logged and auditable.</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <img src="docs/assets/screenshots/network-workspace.png" alt="Network Management, Wi-Fi Scan, and Cellular Monthly Quota" width="82%"><br>
      <strong>Network Control · Safe Wi-Fi Trial Rollback · Monthly Quota</strong><br>
      <sub>Wi-Fi scanning with rollback-protected trial connections, live throughput meters, and on-device cellular byte accounting with automatic cap enforcement.</sub>
    </td>
  </tr>
</table>

<details>
<summary><strong>📱 View Responsive Mobile Screenshots (390×844 Mobile Viewport)</strong></summary>
<br>
<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/mobile-overview.png" alt="Mobile Overview (Arctic Theme)" width="320"><br>
      <strong>Mobile · Overview (Arctic)</strong>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/screenshots/mobile-messages.png" alt="Mobile SMS Inbox (Porcelain Theme)" width="320"><br>
      <strong>Mobile · Messages (Porcelain)</strong>
    </td>
  </tr>
</table>
</details>

---

## Core Capabilities

- **Workspace Web Console (`crates/edge/src/web/workspace/`)**
  - 14 integrated pages: **Overview, Messages, Phone, Network, Hardware, SIM & Modem, Bluetooth & Provisioning, GNSS, Forwarding, Access & Security, Processes, Events, Tools & Diagnostics, and Settings**.
  - **7-domain health summary, coalesced polling, and offline backoff**, monitoring CPU, memory, thermal readings, system storage, data partition, and the application update partition (with a 32 MiB upgrade reserve guard).
  - **Zero-dependency serving**: HTML/CSS/ESM bundles are embedded directly into the Rust binary with strict `Content-Security-Policy` headers.

- **SMS & OTP Management**
  - Paginated inbox, unread/OTP filters, mark-all-read, single/batch move-to-trash, restore, and purge with **soft-delete suppression** so deleted items do not reappear on modem re-sync.
  - **One-shot durable submission (`Unknown` receipt fencing)**: network drops during submission preserve the pending operation receipt for inspection rather than blindly resending paid SMS.

- **Voice Calls & Two-Way Browser Audio**
  - Dial, answer, reject, hang up, send extended `A–D` DTMF tones, and execute two-step prepare/commit calls with full state-machine fencing across page refreshes.
  - Streams two-way WebRTC audio through the isolated `native/audio-alsa/` Opus/ALSA worker, supporting both **UFI003** and **UFI001C** (including cold-boot VoLTE/QMI race mitigation).

- **10-Channel SMS & Call Forwarding (`crates/forwarder`)**
  - **Isolated native Rust delivery worker** (disabled by default): **Webhook, Bark, Telegram, DingTalk, WeCom, Feishu, ServerChan, PushPlus, Gotify, and SMTP TLS Email**.
  - **Granular rules**: match by sender, substring, regex, SIM generation, UTC time window, and 3 sharing modes (full text, masked text, or notice-only), plus **4 independent call notification rules** (missed, answered, rejected, outgoing).
  - **Resilient recovery**: explicit outage recovery plus bounded 15s / 60s / 180s auto-recovery, controlled historical backfill, in-place retry for failed jobs, and the scheduled bilingual open-source notice.

- **Prepaid SIM Activation Countdown (`#297`)**
  - Tracks per-SIM keep-alive windows (days / months / plan expiry + optional hard deadline) with **daily alerts starting 15 days before expiry**. Valid outbound SMS or calls automatically reset the countdown and push a receipt through configured channels.

- **Network, Hardware & Optional Extensions**
  - **Wi-Fi / USB LAN HTTPS access**, Wi-Fi scan & rollback-safe connection trials, standalone Setup AP onboarding, explicit cellular data & roaming guards, monthly quota cap, SIM PIN & auto-unlock, dual-board status LEDs (`crates/status-led`), GNSS capability inspection, signed app updates with rollback (`crates/update`), **AirSIM** Bluetooth/LAN pairing, optional read-only **NAS compatibility bridge** (`crates/compat`), and optional **NKNGuard** remote access.

---

## System Architecture

### Connection Topologies

```mermaid
flowchart LR
    subgraph Client["User Client (Desktop / Mobile Browser)"]
        B["Workspace Console<br/>Ed25519 Signed Session"]
        A["AirSIM Client<br/>LAN Voice & SMS"]
    end

    subgraph Dongle["MSM8916 4G Dongle (UFI003 / UFI001C)"]
        EDGE["rustsimhub-edge<br/>HTTPS / WebRTC / CSP"]
        CORE["rustsimhub-core<br/>State Machines · Policy · Audit"]
    end

    subgraph Integrations["Optional Integrations"]
        FW["10-Channel Outbox<br/>TG / Bark / DingTalk / WeCom / Feishu / SMTP / Webhook ..."]
        NAS["NasSimHub Bridge<br/>Read-Only SMS & Call Sync"]
        NKN["NKNGuard (On-Demand)<br/>Encrypted Remote Tunnel"]
    end

    B <-->|"USB RNDIS/ECM or Wi-Fi HTTPS"| EDGE
    A <-->|"LAN Direct / BLE Pairing"| EDGE
    EDGE <--> CORE
    CORE -->|"Default OFF · Explicit Opt-In"| FW
    CORE -.->|"Read-Only Compat"| NAS
    CORE -.->|"Isolated Supervisor"| NKN
```

### On-Device Layers & 23-Crate Workspace Map

```mermaid
flowchart TB
    WEB["Static Web UI crates/edge/src/web/<br/>HTML/CSS/ESM · Zero Node.js"] --> EDGE["rustsimhub-edge<br/>API v2 · Auth · Media · Compat"]
    CLI["rustsimhub-ctl<br/>On-Device CLI"] --> CORE
    EDGE <--> CORE["rustsimhub-core<br/>Core Orchestration & Fencing"]
    CORE <--> DB[("SQLite Storage<br/>rustsimhub-storage")]
    CORE --> FW["rustsimhub-forwarder<br/>Isolated Worker · Systemd Credentials"]
    CORE --> AUDIO["native/audio-alsa<br/>Isolated ALSA / Opus PCM Worker"]
    CORE --> LED["rustsimhub-status-led<br/>UFI003 / UFI001C Dual-Board LEDs"]
    CORE --> NET["ModemManager / NetworkManager<br/>rustsimhub-network-agent"]
    UPD["rustsimhub-update / recovery<br/>Signed Updates · Rollback · Recovery"] -.-> CORE
```

<details>
<summary><strong>📦 View All 23 Rust Workspace Crates &amp; Native Module</strong></summary>

| Layer | Crates / Module | Responsibility |
| :--- | :--- | :--- |
| **Domain & Wire** | `domain`, `wire`, `policy`, `auth` | Core communication types, protocol parsers, `Unknown` fencing policies, Ed25519 auth & scopes |
| **Core & Storage** | `core`, `core-launcher`, `storage`, `ctl` | Primary orchestrator, privileged service launcher, SQLite persistence (soft-delete & prepaid state), CLI |
| **Edge & Bridges** | `edge`, `media`, `compat`, `airsim`, `ble`, `mdns` | HTTPS console & WebRTC signaling, media control, read-only NAS bridge, AirSIM/BLE pairing, mDNS |
| **Daemons & I/O** | `forwarder`, `network-agent`, `status-led`, `setup-ap` | Isolated 10-channel forwarder, NM/quota policy agent, dual-board LED driver, first-setup AP |
| **Updates & Ops** | `update`, `recovery`, `recovery-session`, `nkn-agent`, `usage-stats` | Signed app upgrades & retention rollback, EDL/recovery flows, optional NKN tunnel & anonymous counts |
| **Isolated C-FFI** | `native/audio-alsa` *(separate manifest)* | Standalone process bridging WebRTC Opus streams with hardware ALSA PCM devices |

</details>

---

## Hardware Baseline, Milestone Progress & Safety Boundaries

RustSimHub targets **Qualcomm Snapdragon 410 (MSM8916)** ARM64 Debian devices, primarily **UFI003_MB_V02** and **UFI001C** (see [Hardware Baseline](docs/HARDWARE-BASELINE.md)).

> [!WARNING]
> **Release Scope & Flashing Safety**:
> 1. All 16 automated CI jobs (Rust workspace tests, browser contract suites, privileged Linux namespace/integration tests, and CodeQL) continuously verify `main`. However, **general-purpose end-user release images are not yet published**, and multi-device long-run hardware acceptance is still underway (see [Progress](docs/PROGRESS.md) and [Remaining Work](docs/progress/remaining.md)).
> 2. Before flashing any stick, **always perform a full EDL backup first**, and confirm your board revision (`UFI003` vs. `UFI001C` use distinct audio/LED hardware configurations).

### Original P0–P7 Milestone Progress (**81.5% Complete**, mirrored from [`docs/progress/progress.json`](docs/progress/progress.json))

| Milestone | Domain | Done / Weight | Completion | Current Highlights & Notes |
| :--- | :--- | :---: | :---: | :--- |
| **P0** | Hardware & Recovery | `7.0 / 8` | 87.5% | Kernel provenance, rootfs tooling, and EDL recovery baseline established |
| **P1** | Identity & Core | `15.0 / 15` | **100%** | First-owner claim, Ed25519 signed sessions, pairing approval & revocation complete |
| **P2** | SMS & Messaging | `16.0 / 17` | 94.1% | Inbox, OTP folder, trash suppression, 10-channel forwarding & backfill implemented |
| **P3** | Voice & Media | `15.5 / 20` | 77.5% | Two-way WebRTC audio, DTMF, and UFI003/UFI001C dual-board voice ready; long-call field soaking pending |
| **P4** | Network & Remote | `8.5 / 12` | 70.8% | Wi-Fi trial rollback, cellular quota & roaming guards implemented; Setup AP & remote extensions in validation |
| **P5** | NAS Compatibility | `5.0 / 8` | 62.5% | Read-only NAS bridge ready; awaiting final release switch alignment with N1 host |
| **P6** | System & Updates | `10.0 / 12` | 83.3% | Signed app upgrades/rollback, dual-board LEDs & prepaid countdown implemented; device rollout drill pending |
| **P7** | Release Quality | `4.5 / 8` | 56.3% | CodeQL scanning, browser suites & isolated process integration active; multi-SIM endurance acceptance pending |
| **Total** | **P0–P7 Fixed Baseline** | **`81.5 / 100`** | **81.5%** | 👉 Explore granular module breakdowns on the [**Live Progress Dashboard**](https://viper-boss.github.io/RustSimHub-progress/) |

---

## Local Development & Verification

With Rust 1.98+, Node.js 20+, and Python 3.9+ installed (see [`.github/workflows/rust.yml`](.github/workflows/rust.yml) for the full CI matrix):

```bash
# 1. Full Rust workspace test suite
cargo test --workspace --all-features --locked

# 2. Production minimal feature-set check
cargo check -p rustsimhub-core --no-default-features --locked

# 3. Formatting & strict Clippy lints
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# 4. Isolated ALSA/Opus audio worker (Linux requires libasound2-dev libopus-dev pkg-config)
cargo test --manifest-path native/audio-alsa/Cargo.toml --locked

# 5. Source privacy & credential pattern audit
python3 tools/audit-source.py --revision HEAD

# 6. Web Console & safety contract tests (synthetic loopback fixtures)
node tools/test-web-indicator.mjs
node tools/test-web-forwarding.mjs
node tools/test-web-daily-phone.mjs
```

---

## Documentation Index

| Topic | Path | Description |
| :--- | :--- | :--- |
| **Hardware Baseline** | [`docs/HARDWARE-BASELINE.md`](docs/HARDWARE-BASELINE.md) | MSM8916, UFI003_MB_V02 & UFI001C partitions, pins, and serial notes |
| **Progress & Remaining** | [`docs/PROGRESS.md`](docs/PROGRESS.md) · [`docs/progress/remaining.md`](docs/progress/remaining.md) | Milestone tracking, action ledger, and remaining acceptance gates |
| **Security & Interfaces** | [`SECURITY.md`](SECURITY.md) · [`docs/security/interface-inventory.md`](docs/security/interface-inventory.md) | Private vulnerability disclosure, privilege boundaries & API inventory |
| **SMS & Persistence** | [`docs/sim-inbox.md`](docs/sim-inbox.md) · [`docs/sms-send.md`](docs/sms-send.md) · [`docs/storage.md`](docs/storage.md) | `Unknown` receipt fencing, soft-delete suppression & SQLite schema |
| **Web Audio & Prepaid** | [`docs/web-media.md`](docs/web-media.md) · [`docs/prepaid-activation-countdown.md`](docs/prepaid-activation-countdown.md) | WebRTC worker isolation & prepaid SIM activation countdown |
| **Wi-Fi & Status LEDs** | [`docs/wifi-provisioning.md`](docs/wifi-provisioning.md) · [`docs/status-led.md`](docs/status-led.md) | Setup AP onboarding, Wi-Fi trial rollback & UFI003/UFI001C LED states |
| **Runtime & Recovery** | [`docs/platform-runtime.md`](docs/platform-runtime.md) · [`docs/recovery-clients.md`](docs/recovery-clients.md) | System services, NAS client compatibility & recovery procedures |

---

## Security Policy, License & Credits

- **Security Disclosure**: Please report vulnerabilities privately following [`SECURITY.md`](SECURITY.md). Never paste raw scanner traces, device keys, or sensitive fixtures in public issues or PRs.
- **License**: Released under **`AGPL-3.0-only`** (see [`LICENSE`](LICENSE) and [`NOTICE.md`](NOTICE.md)). Any modified or network-hosted deployment must comply with AGPL-3.0 source availability terms.
- **Credits**: Initiated and maintained by **Viper Boss**, with design inspiration and ecosystem compatibility credits to **AirSimHub** and **NasSimHub**.
