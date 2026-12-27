# 新 Wi-Fi 配置

## 已保存的 Wi-Fi 与回连顺序

在网络管理中展开 Wi-Fi，进入「已保存的 Wi-Fi」。如果家庭路由器和手机热点都已由棒子保存，可把家庭路由器设为「优先」，把手机热点设为「备用」。只在点击对应网络的「保存」后修改这一条记录。正在连接的网络保持不变，下次需要自动连接时才使用新顺序。调整同一档位也能把原来的持续重试改为两次尝试。

| 档位 | NetworkManager 优先级 | 用法 |
| --- | --- | --- |
| 优先 | 100 | 固定使用的网络 |
| 常用 | 50 | 日常可选网络 |
| 备用 | 10 | 手机热点等候选网络 |

同档位的选择由 [NetworkManager 自动连接规则](https://networkmanager.pages.freedesktop.org/NetworkManager/NetworkManager/nm-settings-nmcli.html) 决定。列表中的次序不保证切换所需时间，Wi-Fi 已连上但没有公网时，也不会据此自动换网。设置不启用蜂窝流量。

只能调整设备自身创建、允许自动连接的持久化 WPA2 个人网络。临时试连、热点及其他接口不参与调整。来源不同或系统版本无法核对时只展示状态。操作需要近期登录的设备所有者和网络管理权限，通话、正在试连或系统有检查点时请稍后再操作。

Core 读取 [GetSettings 和 VersionId](https://networkmanager.pages.freedesktop.org/NetworkManager/NetworkManager/gdbus-org.freedesktop.NetworkManager.Settings.Connection.html)，只变更优先级和重试次数。提交使用 `Update2` 的版本条件与 `TO_DISK | NO_REAPPLY`。请求不包含密码，不调用 `GetSecrets`。保留已存凭据的行为见 [NetworkManager 1.52 的设置更新实现](https://github.com/NetworkManager/NetworkManager/blob/1.52.0/src/core/settings/nm-settings-connection.c#L1406-L1417)。另一个页面先保存时，旧请求不能覆盖新值。网络中断后请刷新列表核对，程序不会重复发起保存。

### 离线核对

常规测试使用私有 D-Bus 校验状态、权限、并发和回执丢失。另有一项按需执行的集成测试，在临时用户及网络命名空间中启动独立的 NetworkManager。它使用与配网相同的 Rust 配置生成代码，写入虚构网络，核对密码保留、优先级、重试次数和过期写入拒绝。该测试只验证配置存储路径，无无线硬件、切网或通话。

在支持非特权用户命名空间的 Linux 上，以普通用户执行。需安装 bubblewrap、util-linux、dbus-daemon、python3-dbus 和支持 VersionId 的 NetworkManager。也可通过环境变量 `RSH_TEST_NETWORK_MANAGER_ROOT` 指定测试版 NetworkManager 和所需依赖解包后的根目录。

```sh
cargo test --locked -p rustsimhub-core --lib network_trial::preferences::tests
cargo test --locked -p rustsimhub-core --lib wifi_profiles_real_nm_retains_psk -- --ignored --nocapture
```

## 配网流程及历史记录

2026-10-24补充：[P4D选网入口](VALIDATION-WIFI-CATALOGUE-P4D.md)已交付185ec6e/confirmed43，真实Owner读取缓存和网页/切网验收仍待进行。新增所有者`wifi_networks`只读缓存列表；不请求扫描，不改变现有连接。网页配网移动到网络配置折叠区，提供同区重新登录、名称/信号/频率/加密选择及隐藏网络手输。原试连接/确认/回退规则保持。

Core显式启用 `--serve-network-provisioning SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR JOURNAL_DIR`；其他模式拒绝新配置命令。JOURNAL_DIR须是Core拥有的私有目录。现有严格HTTPS/v2授权入口承载请求，不增加任意shell、NM设置字典或AT接口。

需要短信/电话/历史/NAS与配网同时提供时，使用[platform-runtime.md](platform-runtime.md)的`--serve-platform`，同一Core持有业务库和网络协调锁。独立配网模式仍保留用于隔离验收。

所有操作要求5分钟内重新登录的owner和network.manage，且当前公钥/generation/scope仍匹配。只配置wlan0的WPA2基础设施模式；SSID为1至32字节UTF-8，不含控制字符，密码为8至63字节可打印ASCII或64位十六进制PSK。不提供开放热点、普通APN、全局网络/无线开关或自由接口选择。现阶段须保持usb0已连接，支持原Wi-Fi已连接或设备已管理但未连接的首次设置。

| op | 字段 | 行为 |
|---|---|---|
| wifi_begin | token、idempotency_key、ssid、passphrase | 发布持久一次意图，立即返回trial_id；后台创建仅Wi-Fi的45秒NM恢复点，并以volatile、dbus-client、autoconnect=false创建独立新配置 |
| wifi_status | token、trial_id | 查看starting/connecting/ready/saving/saved/rolled_back/unknown与剩余秒数，不返回SSID或密码 |
| wifi_confirm | token、trial_id | 仅ready可确认；再次核验当前owner、NM/MM唯一owner、USB、WWAN开关、无活动通话、实际AP的SSID、当前候选profile和IP，再记录确认意图、保存自己的配置并销毁自己的恢复点 |
| wifi_cancel | token、trial_id | 恢复自己的NM checkpoint、删除自己的候选配置，核对原连接；失败保持unknown，不自动重新应用 |

Core的40秒期限比NM恢复点更短。未确认、取消、失去权限或错误配置会执行补偿，Core进程消失后仍有NM限时恢复及dbus-client/volatile清理。普通蜂窝自动连接配置存在时拒绝开始，防止配置失败触发流量回退；不关闭语音所需WWAN/IMS。

确认时Update2仅写由程序构造的有限Wi-Fi设置，保存autoconnect=true；NM在断开后可自行重连，无需NAS。持久确认意图先于写盘，保存后的崩溃不能冒称没有保存；未知结果不自动重试。保存过程失败时仍尝试恢复原连接并删除自己的配置，恢复无法证明时返回unknown。

同一次在内存中的begin重复请求只有相同owner/generation/完整输入摘要才返回原状态。持久开始标记阻止Core重启后再次激活同一key。密码不写Core日志/意图或网页IndexedDB；只有显式确认后由NM保存到标准受保护的连接存储。网页有试连接、查询、确认和取消，退出清空密码和临时状态；没有自动确认或网络写重试。

底层语义参考[NetworkManager管理器API](https://networkmanager.dev/docs/api/latest/gdbus-org.freedesktop.NetworkManager.html)、[连接Update2](https://networkmanager.dev/docs/api/latest/gdbus-org.freedesktop.NetworkManager.Settings.Connection.html)。实现/模拟测试不代替目标棒子的真实保存、重启和故障恢复验收；网页还需独立浏览器验证。
