# 受限入口与撤销对照

生成命令为 `python tools/security-matrix/entrypoints.py --write`。默认只检查变更。按协议声明顺序列出调用方与权限组，权限细节见[接口矩阵](interface-inventory.md)和[本轮复核](../deliveries/2026-12-29-offline-security.md)。这是源码快照，未启用的候选也在表中。

## Core 命令（176）

| 调用方 | 权限边界及失效条件 | 命令 |
|---|---|---|
| 卡内短信与基础通讯录 | 仅设备网页 Owner，校验当前线路和卡片，修改或删除还须匹配记录版本，无发送接口 | `SimRecords` |
| 设备管理页 · 统计参与与收据 | Owner 授权与请求绑定，禁用后不以旧代次发起新请求 | `UsageParticipationStatus`、`UsageParticipationSet`、`UsageParticipationRequest`、`UsageStatsQuery` |
| 更新管理页 | Owner 的预览、提交和回执分离，版本与磁盘检查另行执行 | `SubmitUpdateUpload`、`UpdateUploadStatus`、`DiscardUpdateUpload`、`DeleteUpdateBackup`、`AuthorizeUpdatePreview`、`UpdatePreferences` |
| 远程连接管理页 | 按能力及 Owner 代次核对，关闭不能从旧请求恢复 | `NknStatus`、`NknRequest`、`SetNknEnabled` |
| 恢复钥匙管理 | recent Owner 和代次，按钥匙撤销 | `RecoveryGrant`、`RecoveryRevoke`、`RecoveryKey`、`RecoveryRequest` |
| 发现与只读公钥 | 公开设备公钥不赋予会话 | `Identity` |
| 短信转发页 | 读取和写入分开，配置或测试须核对 Owner、回执与服务代次 | `ForwardingStatus`、`ForwardingRecover`、`SetForwardingEnabled`、`ForwardingConfigure`、`ForwardingRules`、`ForwardingRequest`、`ForwardingTest`、`ForwardingQuickTest`、`ForwardingTestRequest`、`ForwardingReceipts`、`ForwardingRecentReceipts`、`ForwardingLogPage`、`ForwardingLogClear`、`ForwardingPrune`、`ForwardingHistoryPrepare`、`ForwardingHistoryCommit`、`ForwardingHistoryCancel`、`ForwardingHistoryArchive`、`ForwardingHistoryRequest` |
| 控制台与预付费提醒 | 会话、通知来源与卡代次，配置重置另验权限 | `ConfigurationIndicator`、`NotificationRead`、`PrepaidStatus`、`PrepaidConfigure`、`PrepaidReset` |
| NAS 兼容调用 | Owner 管理绑定，仅读已授予部分，撤销后旧绑定失效 | `BindLegacy`、`BindLegacyChecked`、`RevokeLegacyChecked`、`RevokeLegacy`、`LegacyBindingStatus`、`LegacySession`、`LegacyRead` |
| 首次设置、登录及续期 | 分流可信设置与现有身份，挑战只用一次，撤销后不可续期 | `SetupChallenge`、`SetupFinish`、`SetupOpenChallenge`、`SetupOpenFinish`、`Challenge`、`Authenticate`、`SessionChallenge`、`RenewSession` |
| 状态与 SIM 管理页 | 状态和敏感设置分权，换卡、撤销或身份变更时重新核验 | `Health`、`Capabilities`、`SimPinStatus`、`UnlockSimPin`、`SetSimPinAuto`、`UnblockSimPin`、`ChangeSimPin`、`SetSimPinProtection`、`SetOwnNumber`、`DeviceBadgeStatus`、`SetDeviceBadge` |
| 设备和网络页 | 按状态、诊断或网络管理权限读取，偏好写入另验版本 | `LineStatus`、`SystemStatus`、`DeviceHealth`、`GnssStatus`、`ProcessList`、`NetworkStatus`、`WifiNetworks`、`WifiScan`、`WifiProfiles`、`SetWifiPreference` |
| 热点向导 | 绑定配置会话及试连操作，取消或到期退出 | `SetupApStatus`、`SetupApOperationStatus`、`SetupApStart`、`SetupApCancel`、`SetupApWifiBegin`、`SetupApScanBegin`、`SetupApScanStatus`、`SetupApScanCancel`、`SetupApWifiStatus`、`SetupApWifiCancel`、`SetupApWifiConfirm`、`SetupApWifiCommitStatus` |
| 网络设置 | 网络管理权限和指定线路，限额及数据开关核验授权和请求 | `NetworkDiagnostics`、`DataRoamingStatus`、`PrepareDataRoaming`、`SetDataRoaming`、`PrepareMobileData`、`SetMobileData`、`SetNetworkPolicy`、`WifiTrial`、`WifiBegin`、`WifiConnectStatus`、`WifiBeginHidden`、`WifiStatus`、`WifiRequest`、`WifiConfirm`、`WifiCancel` |
| 短信提交 | sms.send，绑定身份、线路和操作号，未知先查询 | `PrepareSms`、`SubmitSms`、`SmsOperation` |
| 收件箱和回收站 | sms.read，当前卡搜索另验 status.read，管理操作单独验权 | `Inbox`、`SmsSearch`、`InboxRecent`、`SmsDetail`、`SmsManagementStatus`、`DeleteSms`、`RestoreSms`、`SetSmsDeletedBatch`、`SmsFolderStatus`、`ApplySmsFolder`、`SmsOtpStatus`、`SmsOtpRecent`、`ApplySmsOtpFolder`、`DeletedInbox`、`DeletedSmsDetail`、`InboxEvents` |
| 历史导入视图 | 独立历史授权，撤销后重新读取权限 | `HistorySources`、`HistoryPage`、`HistoryDetail`、`GrantHistory`、`RevokeHistory` |
| 通话列表及记录 | calls.read，清理另验 Owner，取号核对库与线路 | `Calls`、`CallsRecent`、`CallHistoryStatus`、`DeleteCallHistory`、`ClearCallHistory`、`CallNumbers`、`CallDetail`、`CallEvents`、`CallStatus` |
| 通话控制与媒体代理 | calls.control 和媒体授权分离，票据与租约失效即停 | `PrepareCall`、`SubmitCall`、`CallOperation`、`CancelPreparedCall`、`CheckMediaPreflight`、`RenewCall`、`IssueMedia`、`CheckMediaLease` |
| 配对、蓝牙和 USB 供网 | 设备状态与 Owner 写操作分权，切换代次或关闭后失效 | `OpenPairing`、`BluetoothModeStatus`、`UsbShareStatus`、`UsbShareSet`、`BluetoothModeSet` |
| 座机配置及话机代理 | Owner 管理账号，分机线路与通话授权单独检查 | `SipStatus`、`SipConfigure`、`SipEditAccounts`、`SipSetLines`、`SipAgent` |
| AirSIM 和 NAS 代理 | 管理、配对与设备命令分离，按对端绑定、代次、媒体租约撤销 | `AirsimStatus`、`AirsimConfigure`、`AirsimOpenPairing`、`NasOwnerChallenge`、`NasOwnerFinish`、`AirsimClosePairing`、`AirsimRevoke`、`AirsimPairing`、`AirsimControl`、`AirsimPoll`、`AirsimPcmOpen`、`AirsimPcmPulse`、`NasBluetooth` |
| 客户端登记 | 申请无业务权限，Owner 批准或撤销，重新核对代次 | `PendingPairings`、`Clients`、`PairChallenge`、`PairProof`、`Approve`、`Revoke` |

## Edge 路由（含静态页面）

- `/` (get)
- `/workspace/{*asset}` (get)
- `/classic` (get)
- `/app.js` (get)
- `/bluetooth.js` (get)
- `/data-roaming.js` (get)
- `/usb-share.js` (get)
- `/session.js` (get)
- `/forwarding.js` (get)
- `/phone.js` (get)
- `/sms-management.js` (get)
- `/event-sync.js` (get)
- `/indicator.js` (get)
- `/clients.js` (get)
- `/network.js` (get)
- `/proof.js` (get)
- `/media.js` (get)
- `/call-test.js` (get)
- `/password.js` (get)
- `/ap-wifi.js` (get)
- `/test-center.js` (get)
- `/operation-receipt.js` (get)
- `/configuration-state.js` (get)
- `/diagnostics.js` (get)
- `/nkn-status.js` (get)
- `/nkn-product.js` (get)
- `/usage-stats.js` (get)
- `/nas-bridge.js` (get)
- `/console.js` (get)
- `/console.css` (get)
- `/style.css` (get)
- `/api/v2` (post)
- `/update-package.js` (get)
- `/auto-update.js` (get)
- `/api/update/v1/auto` (auto_update::route)
- `/api/update/v1/preview` (post)
- `/api/update/v1/submit` (post)
- `/api/network/v1/test` (post)
- `/api/usage-count/v1` (post)
- `/api/media/v1` (post)
- `/api/media/capabilities` (get)
- `/v1/session` (post)
- `/compat/v1/read` (post)

## 固件服务声明

清单包括基础单元和可选覆盖。运行用户、能力、允许写入路径和启动命令以各单元及产品覆盖为准。

- [firmware/system/firstboot-ap/rustsimhub-firstboot-ap-activation.service](../../firmware/system/firstboot-ap/rustsimhub-firstboot-ap-activation.service) `CapabilityBoundingSet=`
- [firmware/system/firstboot-ap/rustsimhub-firstboot-ap.service](../../firmware/system/firstboot-ap/rustsimhub-firstboot-ap.service) `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system /var/lib/rustsimhub/rustsimhub-v1/core/setup /var/lib/rustsimhub/rustsimhub-v1/setup-edge /var/lib/rustsimhub/rustsimhub-v1/core/setup-ap-journal` `ReadWritePaths=/etc/systemd/system/rustsimhub-core.service.d /etc/systemd/system/rustsimhub-app.target.d` `ReadWritePaths=/run/rustsimhub-setup-ap-core /run/rustsimhub-setup-ap-root` `CapabilityBoundingSet=CAP_CHOWN CAP_FSETID CAP_DAC_OVERRIDE CAP_FOWNER CAP_SETUID CAP_SETGID`
- [firmware/system/forwarding/rustsimhub-forwarder-boot.service](../../firmware/system/forwarding/rustsimhub-forwarder-boot.service) `User=root` `ReadWritePaths=/run/rustsimhub-forwarding /var/lib/rustsimhub/rustsimhub-v1/system/forwarding` `CapabilityBoundingSet=`
- [firmware/system/forwarding/rustsimhub-forwarder-reconcile.service](../../firmware/system/forwarding/rustsimhub-forwarder-reconcile.service) `User=root` `ReadWritePaths=/run/rustsimhub-forwarding /var/lib/rustsimhub/rustsimhub-v1/system/forwarding` `CapabilityBoundingSet=`
- [firmware/system/forwarding/rustsimhub-forwarder-status.service](../../firmware/system/forwarding/rustsimhub-forwarder-status.service) `User=root` `ReadWritePaths=/run/rustsimhub-forwarding` `CapabilityBoundingSet=`
- [firmware/system/forwarding/rustsimhub-forwarder.service](../../firmware/system/forwarding/rustsimhub-forwarder.service) `User=rustsimhub-forwarder` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-ab-core-probe.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-ab-core-probe.service) `User=rustsimhub-edge` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-ab-health.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-ab-health.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-ab-storage.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-ab-storage.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-airsim-voble.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-airsim-voble.service) `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system/voble` `CapabilityBoundingSet=CAP_SYS_PTRACE`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-app-recover.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-app-recover.service) `ReadWritePaths=/run/rustsimhub-app /var/lib/rustsimhub/rustsimhub-v1/system/app` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-app-select.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-app-select.service) `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system/app /opt/rustsimhub/versions /run/rustsimhub-app` `CapabilityBoundingSet=CAP_DAC_READ_SEARCH`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-audio-drivers.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-audio-drivers.service) `User=root` `CapabilityBoundingSet=CAP_SYS_MODULE`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-audio-routes.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-audio-routes.service) `User=root` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-bluetooth-mode.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-bluetooth-mode.service) `User=root` `CapabilityBoundingSet=` `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-carrier-voice.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-carrier-voice.service) `ReadWritePaths=/run/rustsimhub-carrier-voice` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-core.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-core.service) `User=rustsimhub-core` `ReadWritePaths=/var/lib/rustsimhub-core /run/rustsimhub/core` `ReadWritePaths=/run/rustsimhub-led-input` `ReadWritePaths=/run/rustsimhub-network-input` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-device-firmware.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-device-firmware.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-device-health.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-device-health.service) `CapabilityBoundingSet=CAP_DAC_READ_SEARCH`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-edge.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-edge.service) `User=rustsimhub-edge` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-firmware-extract.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-firmware-extract.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-firstboot.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-firstboot.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-generic-install.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-generic-install.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-ims@.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-ims@.service) `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-mdns.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-mdns.service) `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-media.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-media.service) `User=rustsimhub-media` `ReadWritePaths=/run/rustsimhub/media` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-nas-bluetooth.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-nas-bluetooth.service) `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-nas-discovery.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-nas-discovery.service) `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-network-agent.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-network-agent.service) `User=root` `CapabilityBoundingSet=CAP_NET_ADMIN` `ReadWritePaths=/run/rustsimhub-network /var/lib/rustsimhub/rustsimhub-v1/system/network`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-radio-resume.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-radio-resume.service)
- [firmware/system/overlay/etc/systemd/system/rustsimhub-setup-http.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-setup-http.service) `User=rustsimhub-edge` `CapabilityBoundingSet=CAP_NET_BIND_SERVICE`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-shutdown-watch.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-shutdown-watch.service) `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-sim-pin.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-sim-pin.service) `User=root` `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-sim-sms-storage.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-sim-sms-storage.service) `User=root` `CapabilityBoundingSet=` `ReadWritePaths=/run/rustsimhub-network`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-speech.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-speech.service) `User=root` `CapabilityBoundingSet=`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-ssh-prepare.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-ssh-prepare.service) `CapabilityBoundingSet=` `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-status-led.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-status-led.service) `User=root` `CapabilityBoundingSet=` `ReadWritePaths=-/sys/devices/platform/leds/leds/red: -/sys/devices/platform/leds/leds/green:wan -/sys/devices/platform/leds/leds/blue:` `ReadWritePaths=-/sys/devices/platform/leds/leds/red:power -/sys/devices/platform/leds/leds/green:wlan -/sys/devices/platform/leds/leds/blue:wan`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-usb-dhcp.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-usb-dhcp.service) `CapabilityBoundingSet=CAP_NET_BIND_SERVICE CAP_NET_RAW CAP_NET_ADMIN CAP_SETUID CAP_SETGID`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-usb-maintenance.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-usb-maintenance.service) `User=root` `CapabilityBoundingSet=` `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-usb-share.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-usb-share.service) `CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SETUID CAP_SETGID CAP_KILL` `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system`
- [firmware/system/overlay/etc/systemd/system/rustsimhub-usb.service](../../firmware/system/overlay/etc/systemd/system/rustsimhub-usb.service)
- [firmware/system/product-profiles/rustsimhub-ble-recovery.service](../../firmware/system/product-profiles/rustsimhub-ble-recovery.service) `User=rustsimhub-ble` `CapabilityBoundingSet=`
- [firmware/system/product-profiles/rustsimhub-nkn-root.service](../../firmware/system/product-profiles/rustsimhub-nkn-root.service) `User=root` `CapabilityBoundingSet=CAP_NET_ADMIN CAP_SETUID CAP_SETGID` `ReadWritePaths=/run/rustsimhub-nkn-root /var/lib/rustsimhub/nkn` `ReadWritePaths=/sys/fs/cgroup/system.slice/rustsimhub-nkn-root.service`
- [firmware/system/setup-ap/rustsimhub-setup-ap.service](../../firmware/system/setup-ap/rustsimhub-setup-ap.service) `User=root` `CapabilityBoundingSet=CAP_NET_ADMIN` `ReadWritePaths=/run/rustsimhub-setup-ap-root /var/lib/rustsimhub/rustsimhub-v1/system/setup-ap/journal`
- [firmware/system/setup-ap/rustsimhub-setup-edge.service](../../firmware/system/setup-ap/rustsimhub-setup-edge.service) `User=rustsimhub-edge` `CapabilityBoundingSet=`
- [firmware/system/update-health/rustsimhub-update-health.service](../../firmware/system/update-health/rustsimhub-update-health.service) `User=root` `CapabilityBoundingSet=CAP_DAC_OVERRIDE CAP_DAC_READ_SEARCH CAP_SYS_PTRACE CAP_KILL CAP_SETUID CAP_SETGID` `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system/app /var/lib/rustsimhub/rustsimhub-v1/system/update-health`
- [firmware/system/update-health/rustsimhub-web-update.service](../../firmware/system/update-health/rustsimhub-web-update.service) `ReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/system/app /var/lib/rustsimhub/rustsimhub-v1/system/web-update /run/rustsimhub-app /opt/rustsimhub/versions /opt/rustsimhub/web-update/backup` `CapabilityBoundingSet=CAP_DAC_OVERRIDE CAP_DAC_READ_SEARCH CAP_SYS_PTRACE CAP_SETUID CAP_SETGID CAP_KILL`
