# 兼容性与恢复方式 · Compatibility and recovery

本页由 `tools/release/boards.json` 生成，同样的内容会写进签名的发行清单。　[中文](#中文)　·　[English](#english)

Generated from `tools/release/boards.json`; the same text goes into every signed release manifest.

## 中文

### 先确认硬件版本

1. 看电路板上印的完整板号，例如 `UFI001C_MB_V01`。末尾的 `V01` 也是硬件版本的一部分。
2. 芯片型号、外壳和基带标签都不能代替板号。不同板型出现过相同的基带标签。
3. 只有下表列出的板号有实机证据。其他板号，包括同系列的其他版本，请勿安装。
4. 同样标称 4 GB 的棒子，实际容量和分区排布也可能不同。以本机分区表为准，不要套用另一根的分区或备份。

二手棒子的存储可能已经老化。备份读两次结果不同，或写入后回读不一致，就不要继续使用。

### 安装支持

| 板号 | 容量 | 状态 | 说明 |
| --- | ---: | --- | --- |
| UFI003_MB_V02 | 4 GB | 实机通过 | 两根不同分区排布的棒子已装好并从 A、B 两槽启动。A/B 各 1 GiB，签名固件区 832 或 557 MiB，由实际分区表决定。没有公开整机包。　证据 [1](../VALIDATION-UFI003-4GB-832-20261202.md) |
| UFI003_MB_V02 | 8 GB | 部分实机 | 一根样机通过两槽启动。带 2 GiB 录音区，实际通话录音未验收。没有公开整机包。　证据 [1](../VALIDATION-UFI003-8GB-RECORDING-20261202.md) |
| UFI001C_MB_V01 | 4 GB | 部分实机 | 三根棒子已装好并从 A、B 两槽启动。A/B 各 1 GiB，签名固件区 637 或 685 MiB。公开的 131 预览包沿用较早的布局，从原厂到首启的完整流程未验证。　证据 [1](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| UFI001C_MB_V01 | 8 GB | 未验证 | 没有样机，不提供安装文件。 |

### UFI003_MB_V02 · 功能

| 功能 | 状态 | 说明 |
| --- | --- | --- |
| 应用升级 | 实机通过 | 升级应用后逐台核对版本和网页资源。　证据 [1](../VALIDATION-APPLICATION-198.md) |
| Wi-Fi | 实机通过 | 连接、重启后自动回连和局域网登录通过。只支持 2.4 GHz。　证据 [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) [2](../VALIDATION-USB-WIFI-SHARING-20261209.md) |
| 短信与转发 | 部分实机 | 一台设备用电信卡在冷启动后收到新短信。　证据 [1](../deliveries/2026-12-22-telecom-volte.md) |
| 电话 | 部分实机 | 一台设备用电信卡注册 IMS 并接通来电，双向音质未验收。其他运营商未验收。　证据 [1](../deliveries/2026-12-22-telecom-volte.md) |
| 蓝牙 | 部分实机 | 组件已安装，只有一根测试棒完成配对，未区分板型。　证据 [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) |
| 手机热点配网 | 未验证 | 手机热点配网尚未用手机验收，首次设置请用 USB。　证据 [1](../deliveries/2026-12-23-hotspot-provisioning.md) |

### UFI001C · 功能

| 功能 | 状态 | 说明 |
| --- | --- | --- |
| 应用升级 | 实机通过 | 升级应用后逐台核对版本和网页资源。必须使用 UFI001C 专用包，UFI003 的包会被拒绝。210 及更早版本不能从网页安装更新包，需在设备本机安装。　证据 [1](../VALIDATION-APPLICATION-198.md) [2](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| Wi-Fi | 实机通过 | 连接、重启后自动回连和局域网登录通过。　证据 [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) [2](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| 短信与转发 | 实机通过 | 真实短信自动转发，设备回执和收件端均已核对。　证据 [1](../VALIDATION-SMS-AND-FORWARDING-181-20261213.md) |
| 电话 | 未验证 | 真机拨出未观察到接通，不能视为支持通话。　证据 [1](../VALIDATION-SMS-AND-FORWARDING-181-20261213.md) [2](../VALIDATION-DAILY-PHONE-183-20261213.md) |
| 蓝牙 | 部分实机 | 组件已安装，只有一根测试棒完成配对，未区分板型。　证据 [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) |
| 手机热点配网 | 未验证 | 热点组件的维护打包工具目前只生成 UFI003 的包，首次设置请用 USB。 |

### UFI003_MB_V02 · 恢复方式

| 方式 | 状态 | 说明 |
| --- | --- | --- |
| 应用升级失败 | 仅离线测试 | 升级失败后自动回到原版本。该板型的签名包通过离线演练。　证据 [1](../VALIDATION-APPLICATION-198.md) |
| 切换 A/B 系统 | 部分实机 | A/B 手动切换已在真机往返。启动失败时的自动回退未做故障注入。　证据 [1](../VALIDATION-UFI003-4GB-832-20261202.md) [2](../VALIDATION-UFI003-8GB-RECORDING-20261202.md) |
| 找回业务数据 | 仅离线测试 | 用加密备份找回短信、通话记录和配置，不含 Wi-Fi 密码和配对。隔离测试通过，未在两根真机之间迁移过。　证据 [1](../encrypted-identity-recovery.md) |
| 整机备份恢复 | 未验证 | 用同一根棒子的整机备份恢复系统分区。仓库内的专用恢复程序只认一种 4 GB 单槽布局，真机恢复未完成。　证据 [1](../VALIDATION-RESTORE-CONFIG-P6R.md) |
| 回到原厂系统 | 不支持 | 没有恢复原厂系统的步骤。安装会改变分区表，原厂备份不能直接写回。 |

### UFI001C · 恢复方式

| 方式 | 状态 | 说明 |
| --- | --- | --- |
| 应用升级失败 | 实机通过 | 真机试装失败后自动退回原版本，防降级下限保持不变。　证据 [1](../VALIDATION-SMS-AND-FORWARDING-181-20261213.md) |
| 切换 A/B 系统 | 部分实机 | A/B 手动切换已在真机往返。启动失败时的自动回退未做故障注入。　证据 [1](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| 找回业务数据 | 仅离线测试 | 用加密备份找回短信、通话记录和配置，不含 Wi-Fi 密码和配对。隔离测试通过，未在两根真机之间迁移过。　证据 [1](../encrypted-identity-recovery.md) |
| 整机备份恢复 | 未验证 | 用同一根棒子的整机备份恢复系统分区，未在真机完成。仓库内的专用恢复程序不支持该板型。 |
| 引导链回退 | 仅离线测试 | 原厂引导链为 32 位，安装时可能需要迁移。迁移的回退只在同容量磁盘副本上演练过。　证据 [1](../VALIDATION-UFI001C-USB-BOOT-20261126.md) |
| 回到原厂系统 | 不支持 | 没有恢复原厂系统的步骤。安装会改变分区表，原厂备份不能直接写回。 |

状态说明：“实机通过”只覆盖证据中的设备和场景。“部分实机”表示只核对过部分设备或步骤。操作步骤见[安装、升级与恢复](install-and-recover.md)，其他限制见[已知限制](known-limitations.md)。

## English

### Identify the hardware first

1. Read the full marking printed on the circuit board, for example `UFI001C_MB_V01`. The trailing `V01` is the hardware revision.
2. The chip, the case and the baseband label do not replace it. Different boards have carried the same baseband label.
3. Only the markings below have device evidence. Do not install on any other marking, including other revisions of the same series.
4. Two sticks sold as 4 GB can differ in real capacity and partition layout. Go by the stick's own partition table and never reuse another stick's layout or backup.

Storage in second-hand sticks may be worn. Stop if two backup reads differ or a read-back does not match what was written.

### Installation

| Marking | Storage | Status | Notes |
| --- | ---: | --- | --- |
| UFI003_MB_V02 | 4 GB | verified | Two sticks with different partition layouts were installed and booted from both slots. A and B are 1 GiB each; the application partition is 832 or 557 MiB depending on the actual table. There is no public system package. Evidence [1](../VALIDATION-UFI003-4GB-832-20261202.md) |
| UFI003_MB_V02 | 8 GB | partly verified | One sample booted from both slots. It has a 2 GiB recording partition; real call recording is not accepted yet. There is no public system package. Evidence [1](../VALIDATION-UFI003-8GB-RECORDING-20261202.md) |
| UFI001C_MB_V01 | 4 GB | partly verified | Three sticks were installed and booted from both slots. A and B are 1 GiB each; the application partition is 637 or 685 MiB. The public 131 preview uses an earlier layout, and the full path from factory to first boot is unverified. Evidence [1](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| UFI001C_MB_V01 | 8 GB | unverified | No sample was available, so no install files are provided. |

### UFI003_MB_V02 · Functions

| Function | Status | Notes |
| --- | --- | --- |
| Application upgrade | verified | Application upgrades were checked stick by stick, including version and console files. Evidence [1](../VALIDATION-APPLICATION-198.md) |
| Wi-Fi | verified | Connecting, reconnecting after a restart and signing in over the LAN pass. 2.4 GHz only. Evidence [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) [2](../VALIDATION-USB-WIFI-SHARING-20261209.md) |
| Messages and forwarding | partly verified | One stick with a China Telecom SIM received a new message after a cold start. Evidence [1](../deliveries/2026-12-22-telecom-volte.md) |
| Calls | partly verified | One stick with a China Telecom SIM registered with IMS and answered a call; two-way audio quality is not accepted. Neither are other carriers. Evidence [1](../deliveries/2026-12-22-telecom-volte.md) |
| Bluetooth | partly verified | The component is installed. Only one test stick, board not recorded, completed pairing. Evidence [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) |
| Phone hotspot setup | unverified | Hotspot setup has not been accepted with a phone. Use USB for the first setup. Evidence [1](../deliveries/2026-12-23-hotspot-provisioning.md) |

### UFI001C · Functions

| Function | Status | Notes |
| --- | --- | --- |
| Application upgrade | verified | Application upgrades were checked stick by stick. Only UFI001C packages work; UFI003 packages are refused. Version 210 and earlier cannot install packages from the console; install them on the device itself. Evidence [1](../VALIDATION-APPLICATION-198.md) [2](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| Wi-Fi | verified | Connecting, reconnecting after a restart and signing in over the LAN pass. Evidence [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) [2](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| Messages and forwarding | verified | A real message was forwarded automatically; the stick receipt and the recipient were both checked. Evidence [1](../VALIDATION-SMS-AND-FORWARDING-181-20261213.md) |
| Calls | unverified | Real outgoing calls were not seen to connect. Do not count on calls. Evidence [1](../VALIDATION-SMS-AND-FORWARDING-181-20261213.md) [2](../VALIDATION-DAILY-PHONE-183-20261213.md) |
| Bluetooth | partly verified | The component is installed. Only one test stick, board not recorded, completed pairing. Evidence [1](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md) |
| Phone hotspot setup | unverified | The maintenance packager for the hotspot component builds UFI003 packages only. Use USB for the first setup. |

### UFI003_MB_V02 · Recovery

| Method | Status | Notes |
| --- | --- | --- |
| Failed application upgrade | offline tests only | Automatic return to the previous version after a failed upgrade. Signed packages for this board pass offline drills. Evidence [1](../VALIDATION-APPLICATION-198.md) |
| Switch A/B system | partly verified | Manual A/B switching was done both ways on real sticks. Automatic fallback was not tested with an injected boot failure. Evidence [1](../VALIDATION-UFI003-4GB-832-20261202.md) [2](../VALIDATION-UFI003-8GB-RECORDING-20261202.md) |
| Bring back data | offline tests only | Bring back messages, call history and settings from an encrypted backup, without Wi-Fi passwords and pairings. Isolated tests pass; no move between two real sticks yet. Evidence [1](../encrypted-identity-recovery.md) |
| Restore from full backup | unverified | Restore the system partitions from a full backup of the same stick. The dedicated program in this repository knows one 4 GB single-slot layout only, and no real restore was completed. Evidence [1](../VALIDATION-RESTORE-CONFIG-P6R.md) |
| Return to factory firmware | unsupported | There are no steps back to factory firmware. Installing changes the partition table, so a factory backup cannot simply be written back. |

### UFI001C · Recovery

| Method | Status | Notes |
| --- | --- | --- |
| Failed application upgrade | verified | After a failed trial on a real stick, the previous version returned automatically and the anti-rollback floor was kept. Evidence [1](../VALIDATION-SMS-AND-FORWARDING-181-20261213.md) |
| Switch A/B system | partly verified | Manual A/B switching was done both ways on real sticks. Automatic fallback was not tested with an injected boot failure. Evidence [1](../VALIDATION-UFI001C-4GB-637-20261202.md) |
| Bring back data | offline tests only | Bring back messages, call history and settings from an encrypted backup, without Wi-Fi passwords and pairings. Isolated tests pass; no move between two real sticks yet. Evidence [1](../encrypted-identity-recovery.md) |
| Restore from full backup | unverified | Restore the system partitions from a full backup of the same stick. Not completed on a real stick, and the dedicated program in this repository does not support this board. |
| Undo boot-chain migration | offline tests only | The factory boot chain is 32-bit and may need migration during installation. Undoing it was rehearsed only on a disk copy of the same size. Evidence [1](../VALIDATION-UFI001C-USB-BOOT-20261126.md) |
| Return to factory firmware | unsupported | There are no steps back to factory firmware. Installing changes the partition table, so a factory backup cannot simply be written back. |

“Verified” covers only the devices and cases in the evidence. “Partly verified” means that only some devices or steps were checked. Most evidence is in Chinese. See [Install, upgrade and recover](install-and-recover.en.md) for the steps and [Known limitations](known-limitations.md) for the rest.
