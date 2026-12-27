# 多设备控制台、家庭座机与固件升级

本次交付为 1.235 后续开发版，合并主线 [#367](https://github.com/Viper-Boss/RustSimHub/pull/367) 后的固件源码为 [2471fc20bd145ad446bc2e9bc8ec4196ad9f7f09](https://github.com/Viper-Boss/RustSimHub/commit/2471fc20bd145ad446bc2e9bc8ec4196ad9f7f09)。另在 [405e5c44](https://github.com/Viper-Boss/RustSimHub/commit/405e5c44576f2cb30e4d2beec5a1a3dfd1ca438e) 同步离线检查入口与时区测试。未签发正式版本，未操作实机。固定里程碑维持 **81.5%**。

## 使用变化

| 场景 | 入口与结果 |
| --- | --- |
| 正在管理哪一根 | 在设置中为设备取名并选识别色。设备名称上限 16 个字符，提供六种颜色。总览、侧栏、拨号和写短信时都能看见。名称只跟随本机身份，不更改网络名称或 NKN 身份。清空后显示原型号。 |
| 找不到设置 | 使用侧栏搜索或按 Ctrl+K、⌘K。支持方向键定位和回车跳转。只检索固定功能目录，不检索短信、号码或其他个人内容。六个常用设置入口只负责定位。 |
| 手机上翻页 | 顶部保留导航，统计区随内容滚动。后台同步短信时仍可查通话记录，重复点按只发一次翻页请求。退出或切换会话后忽略旧响应。 |
| 主路由和备用热点 | 在网络管理的「已保存的 Wi-Fi」里分别选优先、常用、备用。只改变下次自动连接的偏好。参见 [回连顺序、权限和版本条件](../wifi-provisioning.md)。 |
| 给 NAS 下发 DNS | 在「设置 → USB 供网」选择预设或输入主备地址。单独按「保存 DNS」才会应用。旧服务不开放自定义选项。参见 [设置与回退](../USB-SHARING.md)。 |
| 家庭座机 | 分机可以分别设置名称、响铃和外呼。增减话机不更换保留账号的密码，单台密码可独立重置。网页只展示本次生成的密码，两分钟后、切离页面或退出时清除。参见 [家庭座机使用说明](../SIP-HOME-PHONES.md)。 |
| 排查重启或写入异常 | 在硬件状态查看本机健康分与扣分明细、启动与复位时间线、闪存寿命区间、上次关机和自动恢复。趋势图保留缺测段，可按窗口导出数值 CSV。过期、未测及无权限数据不冒充当前读数。 |
| 查看更新结果 | 设置页保留运行版本与可恢复版本，分步显示验签、受理、试运行及最终确认。下载进度与安装结果独立，提交前再次确认用户选择与前台状态。 |

## 兼容与失败处理

- 设备标识由所有者管理。版本变化后，另一页面的旧草稿不能覆盖新值。结果不明时只复查状态。网络配置、座机账号和 USB 供网的写入均不自动重发。
- 手动调整 Wi-Fi 顺序仅改一条由设备创建的持久化站点配置。活动通话、检查点、权限变化或旧版本号均可阻止写入。管理页面和 Core 的偏好修改流程都不读取已存密码。
- SIP 分机权限在 Edge 和 Core 校验。禁响分机不接收来电邀请。只有取得通话的分机可以发按键，RTP 与 INFO 同报不会重复执行。媒体进程退出时只释放相关通话，其他注册保持有效。
- 自动退回 1.235 并沿用当前配置时，禁响或禁止外呼的分机无法使用原密码注册到不支持权限的旧服务。再升级后保留密码和权限。旧版重新生成账号、从早期整机备份恢复属于另一次配置变更。
- 新更新器在网页准入期间与原健康采样器共用运行目录锁，最多等待 3 秒。采样器忙时不抢占，额外重试限于只读检查。此处只消除了一个可重现的竞争窗口，未断言全部忙碌错误都由该窗口造成。
- 更新包范围有区别。网页和 Core、Edge 改动可随配套签名固件交付。更新器、USB 供网服务和系统健康采样脚本属于独立系统组件。普通签名固件包不会替换这三项。使用自定义 DNS 后，退回不支持它的系统组件前应先恢复预设并核对。

## 复现与验证

测试在本机隔离环境、回环网络和临时测试数据中执行。公开记录不包含设备标识、凭据、原始日志或备份。


| 验证范围 | 观察结果 |
| --- | --- |
| 工作区 | 格式、严格 Clippy、Core 无默认特性检查通过。全特性 2,241 项通过、44 项默认忽略。主机直接运行时有 5 个绑定接口用例因权限失败，改在独立的仅回环网络命名空间运行全量检查后通过。 |
| 浏览器 | Edge 实际加载 HTML 与模块脚本，接口使用本地模拟。工作台覆盖 320、390、960、1440、1536、2400 像素，另检查六套主题和原界面四档宽度。日志中有 142 组检查通过。Windows 的 51 个独立 Node 脚本通过。 |
| 离线检查入口 | 核对主线工作流和 124 项固定检查的参数映射。运行器 34 项自测通过。Linux 单独经运行器执行 49 个网页入口，全部通过。旧短信测试曾在非 UTC 环境误报，现覆盖上海跨日、马德里夏令时双向切换和无时区记录。 |
| 低层组件 | 9 个 Python 系统测试模块在隔离环境中共 42 项通过，2 项需要真实 systemd 环境的测试跳过。更新器资源检查和 CI 一样先复制、剥离调试符号，再使用独立文件测试，本轮本机没有运行特权组。 |
| 网络服务 | 真实 NetworkManager 1.52.1 和独立的 keyfile 测试配置验证改优先级后保留已存密钥、过期修改无法覆盖。dnsmasq 2.92 在隔离虚拟网卡上完成 4 组 DNS 下发场景。 |
| 座机 | Edge 的 10 个 SIP 用例（含 2 个 SIPp 互通用例）连续 3 轮通过。对照 1.235 旧读取器核对受限账号回退后拒绝原密码，未受限的另一分机不受影响。 |
| ARM64 | 两板型共 8 个未签名程序通过交叉编译、ELF 和摘要核验。QEMU 通过 96 项，另 5 项默认忽略。通过项为音频 58、SIP 16、设备标识 2、USB 13、Wi-Fi 5、采样互斥 2。 |

各行有交集，不相加。下面是主要复验命令。使用已备好依赖的离线构建目录，需按 [座机](../SIP-HOME-PHONES.md)、[Wi-Fi](../wifi-provisioning.md)、[USB 供网](../USB-SHARING.md) 和 [主线检查](../../tools/mainline-checks/README.md) 说明准备测试进程与隔离环境。真实浏览器脚本需设置 Python 和浏览器路径。

```sh
cargo fmt --all -- --check
cargo test --locked --offline --workspace --all-features --no-fail-fast
cargo clippy --locked --offline --workspace --all-targets --all-features -- -D warnings
cargo check --locked --offline -p rustsimhub-core --no-default-features
cargo test --locked --offline -p rustsimhub-edge sip_ -- --include-ignored --test-threads=1
cargo test --locked --offline -p rustsimhub-core --lib wifi_profiles_real_nm_retains_psk -- --ignored --nocapture
cargo test --locked --offline -p rustsimhub-network-agent --bin rustsimhub-usb-share usb_share_dns_on -- --ignored --nocapture
RSH_WORKSPACE_ONLY=0 RSH_WORKSPACE_WIDTHS=390,1440,320,960,1536,2400 node tools/test-web-console-browser.mjs
python3 tools/mainline-checks/workflow_coverage.py
python3 -m unittest discover -s tools/mainline-checks -p 'test_*.py'
python3 tools/progress/build.py --check
node tools/progress/test-dashboard.mjs
python3 -m unittest discover -s tools/progress -p 'test_*.py'
```

## PR #368 第一轮检查后的修正

[9538ed83cece0b5f348927c3d0adaf5df22ea970](https://github.com/Viper-Boss/RustSimHub/commit/9538ed83cece0b5f348927c3d0adaf5df22ea970) 包含以下修正。09:43 UTC 后追加约 13 分钟排查，初次验证矩阵对应上方基线。

- 原更新器在写锁冲突时多打了一行日志，导致只读维护命令的错误输出违反协议。使用隔离的 chroot 复现后移除额外输出，错误分类和命令退出码保留。用同一个 `tools/test-maintenance-observation.py --updater` 脚本复测，18 个场景全部通过。
- 浏览器检查会把上一帧数据或基础网络读取过程中的临时空状态当成新结果。现在先确认刷新启动，再等待该轮刷新结束并检查最终字段。模拟接口主动延后基础网络响应。状态栏在 390、320、1440、390 像素连续通过，保留原有状态断言。
- 蜂窝数据和剪贴板提示只显示同一个操作的最新结果，切页后不再显示旧复制通知，无关警告仍可阅读，退出会话后清空。手机宽度的负对照复现了开关提示同时存在。修正后复验了切页后的迟到复制结果、键盘关闭以及失败替换成功提示。测试使用模拟接口，未触发实际流量开关。
- 运行器 49 个网页入口通过，进度工具 24 项和运行器 34 项测试通过。完整云端结果以 [PR #368 检查页](https://github.com/Viper-Boss/RustSimHub/pull/368/checks) 为准。

## 下一次实机验收

首轮从 06:16 到 09:43 UTC 约 3 小时 27 分钟，包含合并、开发、并行编译及离线验证。仅在活动记录追加证据，未修改成员分工、既有完成项或里程碑权重。尚未验证以下四项。

1. 选一根非供网主力机，记录当前固件、回退位和系统组件版本。验证签名、启动、保留数据及读回。确认原有网络和未升级的系统服务仍可用。
2. 手机实际触摸、窄屏输入法、旧标签页和掉线重连。核对多台棒子的标识互不混淆，拨号与短信操作前能看到正确设备。
3. 用两台以上真实话机测试群振、先接先得、连续按键、主动挂断与双向声音。另测单台重置、媒体意外退出、下一次合法通话。尚未拨打任何号码。
4. 在有独立恢复入口的测试机验证主备网络重新连接。确认 USB 设备续租后收到主备 DNS。单独核验更新器与健康采样同时运行时的准入及回退。未启用蜂窝流量，未改 NAS。
