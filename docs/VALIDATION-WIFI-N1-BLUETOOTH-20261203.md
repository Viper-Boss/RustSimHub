# 固件 135 与 NasSimHub 蓝牙实测

## 六根棒子的 Wi-Fi

- 六根实际都有 WLAN 地址。旧系统的网络监测未启动，控制台把缺失的采样显示为未连接。
- 固件 135 从既有的系统状态读取 WLAN 链路和局域网地址，保留原有网络诊断的兼容路径。缺失采样显示为状态未知。连接状态读取不启动网络探测。
- UFI003 与 UFI001C 的 135 包分别通过 ARM 更新器验签，交叉板型校验按预期拒绝。6/6 台已健康确认 135，并保留 134 回退。6/6 台使用 Chrome 实际登录，首页显示已连接、wlan0 和对应的 IPv4 地址。
- 发布固件源码为 `d4786c52`。另行维护的蓝牙组件为 `42ec6a98`，已装在六根棒子当前运行的系统槽。

## N1 蓝牙

- 六根棒子均已安装蓝牙模式控制器并核对匹配的 RFCOMM 模块。测试棒从原网页开启 NasSimHub 模式，蓝牙服务和发现广播实际运行。
- N1 原生 API 和网页已更新，原发行保留用于回退。服务与实际 HTTPS 检查通过，匿名蓝牙接口访问被拒绝。GitHub 交付见 [NasSimHub PR #8](https://github.com/Viper-Boss/NasSimHub/pull/8)。
- N1 用实际蓝牙适配器读到了测试棒的 MAC、Wi-Fi IP、存储容量、启动槽和固件 135。两端确认原系统蓝牙配对记录有效，已用加密 RFCOMM 通道收到一次性配对窗口的 HTTP 响应。
- 配对窗口的读取已成功，随后的 RFCOMM 连接在提交凭据前被重置。客户端现在给同一通道留出关闭时间，再发起连接。修复后，N1 保存一条设备绑定，棒子端回读一条绑定，N1 用两次独立连接验证了设备的新鲜签名。启用正式服务中的修复后，N1 服务重启并再次验证了同一条绑定。此设备绑定暂未分配通话线路。
- 测试棒保留已确认的 NasSimHub 蓝牙绑定，其余五根保留可选择蓝牙模式的开关。解绑后重绑、多棒同时连接及通话媒体仍待实机验收。

## 本地验证

- `cargo test --offline --locked -p rustsimhub-ble --features nas-bluetooth`：80 项通过。
- `cargo test --offline --locked -p rustsimhub-core system_status::tests`：8 项通过。
- `node tools/test-web-console.mjs` 和 `node tools/test-web-bluetooth-mode.mjs`：通过。
- `go test ./internal/rustsimbt ./internal/httpapi ./internal/airsimgw`：通过。NasSimHub 网页 774 项合约测试、类型与生产构建通过。

原 P0–P7 里程碑整体验收仍为 81.5%。
