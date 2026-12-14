# NasSimHub 读取 USB 棒子运行状态

USB 绑定页原先使用独立的设备清单，通信概览和顶栏只读取 NasSimHub 的通信线路。USB 已绑定但没有 SIM 的棒子因此被显示为未接入。

RustSimHub 的新 USB 状态查询复用固件首页的系统快照和网络服务快照。只有持有当前绑定密钥的 NAS 才能读取。响应对绑定代次、本次随机数、SIM 状态和运行快照签名。保留旧固件的 USB 状态查询。运行快照不写入 NAS 绑定文件，查询失败和拔线时页面丢弃即时读数。

NasSimHub 顶栏和首页使用同一份 USB 清单。只有 USB 模组时，在线统计显示实际 USB 在线数。共存的通信线路和 USB 设备分别显示。每根 USB 棒子展示型号、容量、固件版本、系统及内核、CPU、内存、磁盘、温度、运行时间、Wi-Fi 和移动数据地址、运营商、信号、用量及 SIM 短信槽位。流量保持棒子的本地计量口径。短信内容、通话记录和呼叫控制仍由独立业务接口提供。

## 验证

- Rust 固件源码 [6fc50276](https://github.com/Viper-Boss/RustSimHub/commit/6fc5027698d3fe98d89fdeb24332751444d999f1)。`cargo +1.98.0 test --offline --locked -p rustsimhub-auth -p rustsimhub-core usb_nas` 两项通过，覆盖已更换绑定、修改签名内容和缺失读数。固定源码的 ARM64 发布构建通过。
- NasSimHub 源码 [a01956e](https://github.com/Viper-Boss/NasSimHub/commit/a01956e2f9e97dd970abe361432a1f3b2428b237)。`go test ./internal/rustsimusb ./internal/httpapi` 通过，覆盖旧版回退、样本篡改、拔线和 HTTP 权限。网页类型检查、USB 状态专项、生产构建和包预算通过。

## 设备核对

- OECT 已更新到 NasSimHub `a01956e2`。API 和网页容器健康，网页入口和服务二进制回读一致。宿主 USB 桥重启后验证原绑定仍在线，匿名访问状态入口被拒。硬件代理、看护服务和 OneKVM 运行实例均已复核。
- 现有 138 实机通过旧协议回退。完整运行快照需要装有新接口的棒子实测。

## 首页卡片

- 截图里的四张卡属于 NAS 全局服务。USB 设备原先只有一个汇总卡，且排在全局服务下面。已在「模组状态」下为每根 USB 棒子拆出八张独立卡片，并排在全局服务之前。
- [NasSimHub 网页提交 fc5c1da](https://github.com/Viper-Boss/NasSimHub/commit/fc5c1da9a3dba0db6274ed139cbf76f19afd4eb4) 的两项 USB 网页回归通过。旧固件下八张卡仍显示，型号、容量和 SIM 使用实读值。新版样本渲染覆盖固件版本、温度和 Wi-Fi 地址。类型检查、生产构建和包体预算通过。
- OECT 仅更新网页容器。已回读生产首页和版本文件，容器健康，API、USB 桥与 OneKVM 的运行实例一致。使用原 Chrome 会话强制刷新首页，确认「模组状态」下八张卡都在「NAS 全局服务」之前，USB 显示一台在线并正确显示未插 SIM。该轮使用的是固件 138。

## 固件 139 实测

- 仅升级 OECT 直插的 UFI003。UFI003 ARM 更新器通过验签，UFI001C ARM 更新器拒绝该包。更新前确认空闲，139 已通过健康探针并确认，保留 138 回退并恢复后台定时器。设备源码分支指向 [6fc50276](https://github.com/Viper-Boss/RustSimHub/commit/6fc5027698d3fe98d89fdeb24332751444d999f1)。
- 从 OECT 生产 USB 桥验证原绑定在线。签名回复已返回 CPU 核数和计数、内存、系统盘、数据盘、温度、运行时间、系统及内核等实时字段，并确认 Wi-Fi 已连接且返回 IPv4。SIM 未插，蜂窝信号和流量无读数。
- 签名包运行编号以设备更新账本确认。USB 状态回复的 `firmware_epoch` 为空，Core 进程不能读取仅 Root 可读的应用签名清单，首页会回退显示软件版本。Chrome 会话最小化且网页控制连接超时，本次实机验收以 OECT 桥的签名回读为准，页面渲染由既有回归覆盖。
- USB 控制器的接口只有扫描和绑定，扫描只提供身份及状态。NasSimHub 拨号器取通信线路和 WebRTC 能力，已绑定的 USB 棒子尚未接入这条线路。拨号、接听、挂断和双向媒体待单独接入和验收。

P0–P7 整体验收维持 **81.5%**。
