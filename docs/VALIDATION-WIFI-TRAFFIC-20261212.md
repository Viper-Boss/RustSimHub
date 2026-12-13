# 实时网速、消息列表与恢复配网验证

2026-12-12。本地集成分支。**设备仍在运行应用 169。** 本批没有签发或安装下一版，没有公开上传、改动设备网络或发起真实通信。原固定里程碑保持 81.5%。

## 使用效果

- 总览的「设备监测」可切换「系统性能」和「实时网速」。网速与网络页使用相同读数，保留最近 60 个采样点。两种链路都可读时，可切换 Wi-Fi 与蜂窝视图。Wi-Fi 显示设备接口的接收和发送，包含局域网流量。蜂窝计量和限额仍只使用原有数据源。
- Core 在原有 `network_diagnostics` 的 NetworkManage 权限下读取固定 wlan0 计数，返回前复核身份。普通 Wi-Fi 采样可在网络监测服务缺失时工作。不会因此启用限额、测速或蜂窝操作。
- 浏览器先用整数相减再折算速率。断线、重新连接、换接口、计数下降、间隔短于 500 毫秒或长于 15 秒时丢弃本次速率，保留图表断点。没有有效样本时不显示虚构的零速率。
- 进程页的顶栏刷新会更新进程快照并防止重复读取。列表注明采样时间和是否截断。硬件读数以硬件响应到达时间为准，读取失败时清除上次启动时间。
- 手机端已选短信从收件箱消失时恢复列表，并忽略晚到的详情。选中短信仍在时保留详情。
- 首次登录没有缓存且 NKN 统计查询失败时，5 秒后提前重试一次。收到 429 仍按原退避策略等待。缓存读数保留来源与时间，系统时钟回拨后可恢复刷新。

## 实机与本地回放

1. 浏览器临时替换五个页面资源，连接 设备丙 上的 169 只读接口。在 1536、390、320 像素下巡检 17 个页面。没有页面脚本异常、横向溢出或被白名单拦截的写操作。四项性能读数与硬件页一致，进程页顶栏刷新产生新读数。
2. 首轮 NKN 在 24 秒内没有取到数字，首次失败原因未确认。第二轮官方主网返回 200，顶栏和工具页读数一致。此后增加的提前重试仅在合成故障和本地浏览器中验证。
3. 通过运行中 Core 的文件系统视图核对 wlan0 的接口号、链路状态、链路变动计数、收发字节五项可读。间隔约两秒，采集 14 组只读数据。用本地模拟接口回放后，两个页面的 13 个收发间隔都与独立计算一致。原始计数与截图仅留本地。169 的旧接口未返回新字段，仍需下一版实机端到端验证。

## 本地回归

| 验证范围 | 结果 |
| --- | --- |
| `node tools/test-web-workspace-state.mjs`、`node tools/test-web-usage-stats.mjs` 等 37 个独立 Node 脚本 | 全通过。涉及进程刷新、硬件采样、短信消失、大整数、断线空值、双链路、NKN 无缓存失败和限流。 |
| `node tools/test-web-console-browser.mjs` | 工作台 320、390、960、1440、1536、2400 像素，经典版四档，390 和 1440 的 17 页 axe 通过。最后调整 NKN 后重跑 390 像素全流程，通过首次 503 后免重新登录恢复。 |
| `node tools/test-web-setup-browser.mjs`、`node tools/test-web-app-assembly.mjs` | 11 个配网场景通过。整站三档宽度和缺失模块校验通过。 |
| 在独立回环网络运行 `cargo +1.98.0 test --offline --locked -p rustsimhub-core -p rustsimhub-edge -p rustsimhub-wire --features rustsimhub-edge/airsim-voble` | 374 项通过。两项仅由专用 Root 隔离容器运行的更新健康检查保持默认忽略。 |
| ARM64 离线 release 编译 | Core、Edge、Forwarder 和 simhubctl 为 AArch64。核对最终 Core 与 Edge 二进制包含新增采样、图表、进程和 NKN 逻辑。 |
| `cargo +1.98.0 test --offline --locked -p rustsimhub-recovery-session` 和 `node tools/test-ble-configurator.mjs` | 11 项 Rust 测试及蓝牙配置器控制器、取消、静态更新测试通过。 |
| 恢复配置器 Chrome 测试 | 用固定 wasm-bindgen 0.2.129 构建 221833 字节 WASM。对接 WSL 的 session-interop 合成对端，独立会话和完整候选页面各通过同一组 18 项。检查了 CSP、用户手势、离线重开及仅缓存 16 个静态资源。三档浏览器测试覆盖跨窗口、待处理请求和断线后只查询。 |

配置器测试沿用 `tools/run-web-recovery-session.py`、`tools/run-product-configurator.py` 和 `configurator/tests/browser.py` 的断言。本地临时适配 Windows Chrome、路径分隔符及 WSL 子进程管道，采用 UTF-8，保留 3 秒响应上限。使用模拟蓝牙适配器，未连接物理蓝牙设备，未发布站点。

## 待验收

设备丙 没有 SIM，通话及漫游能力不可用。NKN 统计与引擎管理分开，后者返回 denied，网页安装返回 unsupported。真实短信、通话音频、蜂窝流量、配对、转发投递及网络切换仍待对应设备和环境。继续沿用[应用 169 验收表](VALIDATION-CONSOLE-UI-INTEGRATION-20261211.md)和[本地告警处理范围](VALIDATION-LOCAL-ALERTS-20261212.md)。
