# 日常 Wi-Fi 扫描和连接

2026-12-09，RustSimHub「网络管理 → 配置 Wi-Fi」改用现有局域网管理页直接配置。打开时扫描附近网络，列表标出当前连接、信号、频段和加密方式，可重新扫描或手动添加隐藏网络。实时扫描未完成时明确标记缓存。连接支持 WPA2 个人网络。

点「连接」后，Core 验证目标网络和 IPv4 地址，取得有效连接后保存。失败时使用 NetworkManager 检查点恢复原连接。切网期间浏览器可以短暂离线，重新进入同一个标签页能查询原请求，浏览器不会重发密码。独立的首次热点配网和 USB 工具原有的两步试连接口仍可使用。

## 验证

- `node tools/test-web-wifi.mjs` 通过 7 项，覆盖打开即扫、当前网络和不可选网络、缓存回退、权限拒绝、连接只提交一次、断开后查询同一请求和无效密码格式。
- `node tools/test-web-console.mjs`、`TZ=UTC node tools/test-web-console-fencing.mjs`、`node tools/test-web-ap-wifi.mjs`、`node tools/test-web-setup.mjs` 通过。
- `cargo test --offline --locked -p rustsimhub-wire -p rustsimhub-core -p rustsimhub-edge --no-run` 编译后用普通 Linux UID 运行四个测试二进制，369 项通过，2 项专用 Root 隔离测试按标记跳过。模拟 NetworkManager D-Bus 覆盖真实方法调用、扫描完成标记、拒绝 AP 模式、旧记录过滤和未登录拒绝。连接测试覆盖授权有效时保存、不可用时回退、撤权时回退。
- `cargo build --offline --locked --release --target aarch64-unknown-linux-gnu --no-default-features -p rustsimhub-core -p rustsimhub-edge --features rustsimhub-edge/airsim-voble` 通过。
- Linux 下的 `python3 tools/rootfs/scripts/test_rootfs.py FinalizeTests.test_rust_core_rule_requires_exact_reviewed_bytes_and_safe_file` 通过，检查规则摘要和替换权限的拒绝路径。

## 固件 140 实机验收

- [固定源码](https://github.com/Viper-Boss/RustSimHub/commit/93d780fdc3cd579acfe6b21ea8f30d8f4a4ca579) 已完成生产 ARM64 构建；UFI001C 和 UFI003 的签名包分别由对应 ARM 更新器验签，交叉板型拒绝路径通过。
- 两种板型共六根均已确认固件 140。逐台核对签名、空闲状态、应用健康探针、Wi-Fi 和定时器恢复。OECT 直插棒保留 139，其余五根保留 138。系统规则在各设备当前启动系统中回读正确，扫描权限限于 Core。
- 六根均通过以设备证书固定的 HTTPS 管理入口、管理员登录和 `wifi_scan` 实时扫描，每根返回 5–12 个网络，且都标出当前连接。实机测试保持原 Wi-Fi；错误密码回退和自动保存由本机回归覆盖。
- OECT 的 USB 绑定、运行数据读取和 IPv4 HTTPS 供网通过。USB IPv6 地址、默认路由及棒子转发规则仍可读，OECT 外部 IPv6 HTTPS 探测超时。棒子直接经 Wi-Fi 的两次 IPv6 HTTPS 探测也无响应。
- 项目整体验收 81.5%。
