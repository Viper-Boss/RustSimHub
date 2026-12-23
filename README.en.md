<div align="center">

# RustSimHub

**Leave the SIM in a 4G USB stick. Read texts and take calls in your browser.**

[简体中文](README.md) · [Setup](#connect-a-device) · [Pair a NAS](#pair-with-nassimhub) · [Field tests](#field-tests) · [Code](#development)

[![Rust CI](https://github.com/Viper-Boss/RustSimHub/actions/workflows/rust.yml/badge.svg?branch=main)](https://github.com/Viper-Boss/RustSimHub/actions/workflows/rust.yml)
[![License](https://img.shields.io/badge/AGPL--3.0--only-006b62.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/overview-arctic.png">
  <img src="docs/assets/screenshots/overview-porcelain.png" alt="RustSimHub dashboard showing a prepaid SIM countdown, cellular signal, Wi-Fi, forwarding status and temperature" width="100%">
</picture>

<sub>Application 198 · Chinese UI · Synthetic data and masked numbers · <a href="docs/assets/screenshots/overview-porcelain.png">Light</a> / <a href="docs/assets/screenshots/overview-arctic.png">Dark</a> / <a href="docs/assets/screenshots/mobile-overview.png">Mobile</a></sub>

</div>

RustSimHub is open-source firmware for Qualcomm MSM8916 devices. Insert a SIM, power the stick and connect it to Wi-Fi. Open the local console from a phone or computer on the same network. **The stick stores your inbox, call history and forwarding rules.** It keeps forwarding new messages when you close the browser. You can use it without a NAS or a cloud account.

> **Developer preview** · Testing focuses on UFI003_MB_V02 and UFI001C boards. This repository contains source and build tools. A general-purpose firmware image is still under evaluation. RustSimHub is free and the project sells no activation keys. [Official repository](https://github.com/Viper-Boss/RustSimHub)

## Three ways to use a spare SIM

The dashboard and hardware views show application 198. The SMS, call and forwarding examples use an earlier demo build. Layouts may vary.

### Receive texts while roaming and forward them over Wi-Fi

Suppose you keep a SIM from another country for bank alerts and carrier messages. Once the SIM registers on a local mobile network, the stick can receive texts with mobile data off. Wi-Fi carries the notifications to the destination you choose.

1. Go to **SMS forwarding → Channels** (短信转发 → 发送通道). Add a DingTalk bot, Bark or another destination. Click **Test** (测试) and check for the sample notification at the destination.
2. Under **Rules** (转发规则), choose the sender, keywords and how much to share. For a group chat, you can send a notification only. Choose full text to include the message and sender.
3. Enable forwarding in **Settings & replay** (设置与补发). When a matching text arrives, check **Delivery history** (转发记录) for the result.

Forwarding is off by default. **Test button disabled?** Check the forwarding service on the dashboard. The console can save a destination before the delivery service is installed and running. A successful test confirms the channel works. Incoming texts also need to match an enabled rule.

<table>
  <tr>
    <td width="50%"><a href="docs/assets/screenshots/sms-workspace.png"><img src="docs/assets/screenshots/sms-workspace.png" alt="Three columns with the inbox, selected text and verification codes"></a></td>
    <td width="50%"><a href="docs/assets/screenshots/forwarding-records.png"><img src="docs/assets/screenshots/forwarding-records.png" alt="Delivery history in dark mode showing events, destinations and individual results"></a></td>
  </tr>
  <tr>
    <td valign="top"><strong>Find a verification code</strong><br>On a wide screen, read the message beside the code. On a phone, open the Codes tab (验证码). Restore deleted messages from the trash.</td>
    <td valign="top"><strong>Check a delivery</strong><br>Each destination has its own receipt. If the result is unknown, check the original operation and the destination before sending again.</td>
  </tr>
</table>

<details>
<summary><strong>Notification channels and what they receive</strong></summary>

| Use | Destinations |
| --- | --- |
| Personal notifications | Bark, Gotify, ServerChan, PushPlus |
| Chats and bots | DingTalk, WeCom, Feishu, Telegram |
| Your own service | HTTPS webhook |
| Email | SMTP over TLS, built with `smtp-production-candidate` |

SMS rules can send a notice, masked text or the full message. **Missed, answered, declined and outgoing calls** have separate switches. After a call ends, selected destinations receive the other party’s number and the time.

While forwarding is enabled, the device also sends a free and open-source notice to the first available destination. It schedules these notices for days 14, 60 and 180 after initial activation, then every 365 days. [Scheduling logic](crates/core/src/opensource_notice.rs)

</details>

### Use your computer headset for cellular calls

Open **Phone** (电话) and allow microphone access. WebRTC carries audio between the browser and the stick. The SIM places and receives the cellular call. Once connected, use the keypad to navigate voice menus. The console shows call state, microphone status and audio playback separately.

**A strong 4G signal can coexist with SMS-only service.** If a call stays on “Dialing”, check network registration under **SIM & modem** (SIM 与调制解调器). VoLTE also depends on carrier provisioning, the modem’s voice profile and IMS registration. If the call connects but you hear silence, check browser playback permissions and the audio connection. [View the dialer](docs/assets/screenshots/phone-workspace.png)

### Track the next deadline for each prepaid SIM

Open **System settings → Prepaid SIM countdown** (系统设置 → 预付费卡激活倒计时). Enable reminders for the current SIM, enter the last qualifying activity date and select an existing notification channel. The dashboard shows days remaining and the estimated deadline. Daily reminders start **15 days before the deadline** and run through the day before it.

In activity mode, a confirmed outgoing text, a connected outgoing call or a manual reset starts a new period and triggers a notification. **180 days and six calendar months are separate options.** If your plan requires a top-up or renewal, set a fixed deadline. A free call may reset the local timer even when your carrier’s expiry date stays the same. [Countdown rules and tests](docs/prepaid-activation-countdown.md)

<details>
<summary><strong>More screenshots of the mobile console, call controls, forwarding and networking</strong></summary>

<p align="center">
  <img src="docs/assets/screenshots/mobile-overview.png" alt="Mobile dashboard in the Porcelain theme" width="36%">
  <img src="docs/assets/screenshots/mobile-messages.png" alt="Mobile inbox in light mode" width="36%">
</p>

![Dialer, audio controls and recent calls](docs/assets/screenshots/phone-workspace.png)

![Forwarding settings and four independent call notifications](docs/assets/screenshots/forwarding-workspace.png)

![Wi-Fi networks, live transfer rates and the mobile data allowance](docs/assets/screenshots/network-workspace.png)

</details>

## Connect a device

If the stick **already runs RustSimHub**, start with USB.

1. Connect it to a computer with a data cable. Once the USB network adapter appears, open the console address supplied with the installation. The generic USB configuration defaults to `https://10.55.0.2:8443`.
2. Verify the device certificate against the installation record. On first use, enter the device setup code to create the owner account. Returning users can sign in directly.
3. Open **Network** (网络), select a Wi-Fi network and try the connection. Confirm that the new address works before saving. On **Overview** (总览), check SIM registration, Wi-Fi connectivity and the forwarding service separately.

Use **Network** to set a monthly data allowance and reset day. On the dashboard, select CPU, memory or temperature to see trends. Check free space on the application partition before an update. [Network diagnostics](docs/network-diagnostics.md) · [Device monitoring](docs/VALIDATION-FIRMWARE-HEALTH.md)

If the stick **still runs factory firmware**, identify the board, verify a full backup and confirm the recovery procedure first. Boards with the same chipset can have different partition layouts and voice profiles. Use files that match your board. [Hardware baseline](docs/HARDWARE-BASELINE.md) · [Compatibility and recovery](docs/release/compatibility.md#english) · [Install, upgrade and recover](docs/release/install-and-recover.en.md) · [Known limitations](docs/release/known-limitations.md) · [Installation package](docs/generic-flash-pack.md)

## Pair with NasSimHub

One stick can run on its own. For several SIMs, [NasSimHub](https://github.com/Viper-Boss/NasSimHub/blob/main/README.en.md) gives you a single inbox and a line selector for calls. Each stick keeps its own forwarding rules.

1. Check **Overview** (总览) on the stick. Confirm both cellular registration and Wi-Fi connectivity. Check **Hardware** (硬件状态) for the application version and available space.
2. On a trusted LAN, open **Devices → SIM node pairing** on the NAS. Select the verified device or enter its LAN address. A compatible, unbound stick can pair with the stick administrator’s credentials. A stick can authorize only one NAS at a time.
3. To read messages on the NAS while the stick forwards them, keep **Sync messages** on and **Also forward from NAS** off. Control outbound SMS and calls separately for each SIM.

The NAS needs a fresh signal reading for the registered SIM. After swapping cards, check the line and number before sending anything. Keep the management interface and port 7602 on the private network.

<details>
<summary><strong>Inspect hardware before a signed update</strong></summary>

[![Hardware view with CPU, RAM, storage, temperature and free application space](docs/assets/screenshots/hardware-198.png)](docs/assets/screenshots/hardware-198.png)

Check free space under **应用分区** (application partition). A signed application package must match the board. Wait for the new version to be confirmed before moving to the next device. [Upgrade check](docs/VALIDATION-APPLICATION-198.md#english)

</details>

## Field tests

| Question | What we observed |
| --- | --- |
| Did all four sticks reconnect? | **4 of 4** registered after the upgrade. The NAS received a signal reading and number for each line. We checked 43 console assets per stick and retained versions 197 and 196. Live calls and SMS were outside this check. [Application 198](docs/VALIDATION-APPLICATION-198.md#english) |
| Did a real text reach a chat? | A UFI001C forwarded an incoming carrier reply. The device recorded a delivery receipt and the recipient confirmed it in the group chat. [Firmware 181](docs/VALIDATION-SMS-AND-FORWARDING-181-20261213.md) |
| Could the caller hear the opening words? | On one outgoing browser call, audio activated about **0.58 seconds** after connection. The caller heard the entire greeting. Longer calls and more carriers still need testing. [Call notes](docs/VALIDATION-APPLICATION-190.md) |
| What survived an upgrade? | Three devices across two board types completed a signed update. We verified 43 web assets per device, retained three prior versions and confirmed the forwarding service was running on all three. [Firmware 191](docs/VALIDATION-APPLICATION-191.md) |
| How far have reminder tests gone? | Simulated time and destinations covered SIM swaps, resets, duplicate events and receipts. Daily delivery through a real plan’s expiry window still needs field testing. [Reminder receipts](docs/VALIDATION-PREPAID-RECEIPTS.md) |

<details>
<summary><strong>Why did the first few words go missing?</strong></summary>

On one outgoing call, 4.28 seconds elapsed between the modem reporting a connection and audio becoming active. Starting the audio itself took about 145 milliseconds. The browser was checking call state every four seconds. If someone answered just after a check, their greeting could be over by the next one.

The browser controlling the call now checks every 350 milliseconds for the first 10.5 seconds after dialing or answering, then slows down. The 0.58-second result above comes from a subsequent call. [Investigation and implementation](docs/VALIDATION-CALL-ANSWER-20261216.md)

</details>

[Remaining work](docs/progress/remaining.md) · [Milestone definitions](docs/PROGRESS-SCALE.md) · [Progress dashboard](https://viper-boss.github.io/RustSimHub-progress/)

## Development

To work on the console, start with these three tests on **Node.js 22**. They use fixtures and run without a SIM or device.

```sh
git clone https://github.com/Viper-Boss/RustSimHub.git
cd RustSimHub
node tools/test-web-daily-sms.mjs
node tools/test-web-daily-phone.mjs
node tools/test-web-forwarding.mjs
```

Edge embeds the console assets, so the stick runs without Node.js. To trace a forwarded text, start with the first three rows.

| Component | Source | What to look for |
| --- | --- | --- |
| Browser | [Workspace](crates/edge/src/web/workspace/) · [Edge](crates/edge/) | UI state, HTTPS requests, sessions and permissions |
| Incoming messages | [Core](crates/core/) · [Storage](crates/storage/) | SIM identity, persistence, read and deletion markers |
| Delivery | [Forwarder](crates/forwarder/) | Matching rules, queue, retries and receipts |
| Calls and audio | [Media](crates/media/) · [ALSA / Opus](native/audio-alsa/) | Call ownership, WebRTC and two-way audio |
| System services | [Networking](crates/network-agent/) · [LEDs](crates/status-led/) · [Updates](crates/update/) | Link state, indicator priorities and signed rollback |

<details>
<summary><strong>Linux workspace, native audio and browser tests</strong></summary>

Run these commands from the repository root with the [pinned Rust toolchain](rust-toolchain.toml). The native audio tests also require `pkg-config`, `libasound2-dev` and `libopus-dev`.

```sh
cargo fmt --all -- --check
cargo check -p rustsimhub-core --no-default-features --locked
cargo test --workspace --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --manifest-path native/audio-alsa/Cargo.toml --locked
```

[Linux CI environment](.github/workflows/rust.yml) · [Chromium and Playwright](.github/workflows/console-browser.yml) · [Cross-compiling for ARM64](docs/local-cross-build.md)

</details>

Most technical notes are in Chinese. [SMS receipts](docs/sms-send.md) · [Browser audio](docs/web-media.md) · [LED patterns](docs/status-led.md) · [NAS compatibility](docs/nas-adapter/README.md) · [Interfaces and permissions](docs/security/interface-inventory.md)

## License and security

Created by **Viper Boss** and released under [AGPL-3.0-only](LICENSE). Thanks to AirSimHub and NasSimHub for their work on board support and communications. See [NOTICE.md](NOTICE.md) for sources and attribution.

Please report security issues privately through [SECURITY.md](SECURITY.md). Remove phone numbers, SIM identifiers, message contents, credentials and raw device logs from public submissions.
