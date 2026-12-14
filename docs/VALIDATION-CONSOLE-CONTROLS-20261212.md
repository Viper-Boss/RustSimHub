# 控制台功能和硬件读数验证

2026-12-12。集成分支本地修复。固定里程碑口径保持 81.5%。设备运行签名应用 169，未改动安装槽位或远端仓库。

## 用户可见的变化

- 硬件状态页可用触摸、鼠标和方向键回看最近 60 次 CPU、内存与温度采样。选择一个历史点时，新读数仍更新卡片，图表保持当前查看的样本，点击「回到最新」可恢复跟随。曲线横轴按采样次序排列，首尾及选中点显示本地时间。缺失读数留空。间隔超过 15 秒、运行时间倒退、客户端时钟回拨或更换会话时清空这一段趋势，CPU 重新取样。温度来自设备提供的热区。
- 进程管理复用经典版的进程用途和状态说明，可以按用途、PID 或名称查找。隐藏休眠进程时给出匹配但被隐藏的数量。空快照、无效行、权限拒绝分开显示。
- 电话接口只读、状态未知或没有 SIM 时限制新操作。测试通话在申请麦克风之前复核服务状态。短信编辑器和测试页在打开时读取发送能力，明确禁用时保留草稿和原操作查询入口。旧固件缺少能力字段时仍由原接口判定。
- 批量已读只统计设备确认的条目，只有 HTTP 429 会进行一次延迟重试。拒绝、断线和未知回执停止处理并保留进度。筛选列表的隐藏短信会退出批量选择。
- 转发区分可配置规则和具备投递服务。权限丢失后清除过期的规则、记录及历史预览，保留可查询的回执。蓝牙读取失败时消除旧模式和配对码。配对审批、AirSIM 权限失效后清空旧列表，重新验证后只读刷新。
- GNSS 页显示接收器报告的输出类型、开关与更新间隔。新命令 `gnss_status` 只接受所有者令牌，读取前后核对身份及 ModemManager 实例，不启动定位、获取坐标或发布定位信号。状态不可用时区分老固件、权限拒绝和数据缺失。经典版提供入口。

## 设备只读验证

在 设备丙 的 169 服务上临时替换浏览器中的 11 个本地静态资源。核对证书和来源，限制设备操作范围，未提交真实短信、通话、网络变更、蓝牙操作或固件。1536、390、320 像素下巡检 17 个页面，没有页面异常或整页水平溢出。授权列表在重新验证后能读取。进程页用 HTTPS 命中服务端进程，顶栏刷新得到新快照。总览和硬件页四项性能值一致。实机趋势回看和恢复最新值通过。之后放大图表文字，在模拟数据下复核六档宽度。原始截图和设备读数仅保存在本机。

NKN 顶栏统计有数值并与工具页一致，本次使用官方主网兜底。引擎控制的 `nkn_status` 仍返回 denied。网页应用上传状态返回 unsupported。无 SIM，通话、漫游和原网络监测不可用。没有用其他通信路径替代这些实机验收。

设备的 ModemManager 只读属性确认支持 RAW 和 NMEA，二者均未启用，刷新设置 30 秒。参考 [ModemManager 来源定义](https://raw.githubusercontent.com/linux-mobile-broadband/ModemManager/main/include/ModemManager-enums.h) 和 [位置接口](https://raw.githubusercontent.com/linux-mobile-broadband/ModemManager/main/introspection/org.freedesktop.ModemManager1.Modem.Location.xml)。支持或启用某种输出无法证明已收到卫星定位。169 没有新命令，浏览器临时拦截这个请求并返回 400 验证老版本回退。新命令通过私有测试总线和合成接口验证，尚未装机。

按用户意见跳过第三方蓝牙定位。[高德硬件定位](https://lbs.amap.com/api/webservice/guide/api-advanced/hardware-location) 提供 Wi-Fi 和基站输入，[室内定位需场地部署及采集](https://lbs.amap.com/faq/other-product/indoor-sdk/46503)。[百度硬件定位](https://lbsyun.baidu.com/docs/webapi?title=locapi%2Fintel-hardware-api) 含蓝牙输入但限制合作范围。没有扫描、上传指纹、交换地图坐标或把已有的蓝牙绑定视作位置。

## 本地验证记录

| 项目 | 结果 |
| --- | --- |
| 38 个独立 `tools/test-web-*.mjs` 脚本 | 全部通过，包括新进程筛选、跨页晚到响应、硬件趋势、短信回执、电话只读、转发权限和配对失效 |
| `node tools/test-web-console-browser.mjs` | 工作台 320、390、960、1440、1536、2400 像素与经典版四档通过。390 和 1440 像素下各检查 17 页 axe。新增模拟未读筛选移除、服务不可用和恢复、历史读数回看、进程说明及 GNSS 权限和旧接口断言 |
| `node tools/test-web-app-assembly.mjs` | 三档真实 HTML 组装、签名会话、缺失 NKN 模块的反向校验通过 |
| WSL 独立回环网络 `cargo +1.98.0 test --locked --offline -p rustsimhub-core -p rustsimhub-edge -p rustsimhub-wire --features rustsimhub-edge/airsim-voble` | 377 项通过，默认忽略的两项隔离环境更新健康检查没有运行 |
| ARM64 离线 release 构建 | Core、Edge、Forwarder 和 simhubctl 通过 AArch64 文件头检查。未打包、签名或安装 |

## 后续

下一次集中安装后，在设备上验证新 GNSS 命令、[Wi-Fi 计数及实时网速](VALIDATION-WIFI-TRAFFIC-20261212.md)。实卡通信、通话媒体、真实转发投递和配对验收仍依赖相应实物条件。沿用[应用 169 验收表](VALIDATION-CONSOLE-UI-INTEGRATION-20261211.md)和[本地告警修复范围](VALIDATION-LOCAL-ALERTS-20261212.md)。
