# N1 蓝牙联调与 4 GB 存储实测

2026-12-01，整体按原里程碑仍为 **81.5%**。

## 已部署

- UFI003 4 GB 从录音尾部划出 256 MiB，建立 `RSH_APPS`。录音保留 1,733 MiB，现有 A、B 槽各 608 MiB。新分区承载签名应用账本与版本，原设置区的同内容迁移副本已校验后删除。设置分区实测可用约 51 MiB，应用分区约 156 MiB。第一次在线重读分区标签失败后回退到原 GPT。第二次在文件系统和复制回读通过后正常重启，挂载与服务复核通过。
- 签名应用 132 的产品源码为 `6bbac1bddf1068dc1901597bcb0f6e6343daa43e`。六项载荷经 ARM 更新器验签，受限准入、启动、两次 Core 健康与三个蓝牙本机端点检查通过。旧 A/B 系统未启用新版产品自动确认 profile，使用既有 A/B 人工确认流程。应用账本为 132、下限 132、候选为空，131 仍可回退。
- 两个系统槽均更新了 Wi-Fi 启动配置。USB gadget 启动失败不会阻止 NetworkManager 运行，原有无线固件门禁继续生效。保存的 `wlan0` 基础设施连接持续重试并关闭省电。通过 USB 完成两轮关闭和开启 Wi-Fi，开启至自动回连并取得 IPv4 分别约 3、4 秒。USB 一直在线，普通蜂窝数据关闭。应用 132 确认后完成一次普通重启，系统 A、应用区、Wi-Fi、USB 及 Core、Edge、媒体均自动恢复。这是受控无线循环，尚无路由器长时间掉电验收。

## 蓝牙联调

- 两端均安装 BlueZ，经典蓝牙控制器可互相触达。蓝牙侧车启动会先检查三个本机 Edge 端点。Rust BLE 78 项通过，ARM64 Edge 和 RFCOMM 侧车构建通过。
- NasSimHub 原生 ARM64 构建通过。`rustsimhub-bluetooth status` 复用签名传输，检查私有文件权限，单次限时 10 秒。Go 竞态测试通过，`cmd/modemdeck`、AirSIM 网关和 Compose 环境回归通过。NasSimHub GitHub 源码 `50a048ba74b7207507e830770c443a72c7e2f8c4` 已回读。
- 真机两侧均接受同一个数字，控制器确认命令均成功，但经典蓝牙认证结束事件返回 `0x05`，未产生绑定。N1 限时比较了保持 SSP 数字确认时的兼容设置，结果相同，原有 Secure Connections 设置已恢复。原有 N1 API、Agent 和网页可用，测试发现窗口已关闭，本轮下载缓存已清理约 1.8 MiB。应用层配对、短信读取和双向语音仍待实机验证。
- 同一个 Windows Intel 控制器使用 Windows Device Enumeration API、同一数字确认和加密认证要求做对照。N1 返回 `PAIRED`，BlueZ 回读配对成功。167 返回 `AUTHENTICATION_FAILURE`，BlueZ 无配对记录。167 暂时关闭 Secure Connections、仍要求 SSP 数字确认的对照也失败，原设置已回读恢复。临时配对与发现窗口均已清理。下一步集中在 167 的控制器或固件认证路径。

## N1 同时连接多根棒子的容量边界

- 这台 N1 只枚举出一个经典蓝牙控制器。实读 LMP 子版本 `0x6119`，Linux 的 UART 驱动表将它识别为 BCM4345C0。作为一个 BR/EDR 微微网的中央设备时，规格上限为 7 个活跃外设。RustSimHub 的控制和 PCM 两条 RFCOMM 通道共享同一根棒子的 ACL 链路。见 [Bluetooth SIG 基带规范](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core_v7.0/out/en/br-edr-controller/baseband--bb--specification.html)。
- NasSimHub 的已配置生产网关仍为单个 Bluetooth peer、单条选定线路。新增 `rustsimhub-bluetooth status-all` 可对最多 7 根已完成应用绑定的不同棒子并发发起签名状态查询，限定 10 秒，逐条报告成功与失败。并发隔离测试、已有 Bluetooth 及 AirSIM 网关回归、N1 ARM64 可执行文件构建通过。NasSimHub GitHub 源码 `9e1996b1e2520039fb5287a8d53f716fe9432f61` 已回读。
- 已有一根棒子通过加密 RFCOMM 链路返回应用层响应。应用授权和真机并发容量仍待验证。需要分别测量 2、4、7 根的实际活跃链接重叠、业务返回和重连，以及有语音流时的延迟。单路语音与多路语音容量分别验收。

## 系统配对和加密传输实测

- N1 与 167 使用低功耗蓝牙发现和数字比较完成系统绑定。两端 BlueZ 回读均为 `Paired: yes`、`Bonded: yes`，同时生成供经典蓝牙使用的链路密钥。连接测试后关闭了临时发现、配对及可连接窗口。
- 原内核的蓝牙本体已加载为模块，配置将 RFCOMM 选为内建。实际镜像没有可用的 RFCOMM 套接字，BlueZ 注册配置成功后仍报告 `Protocol not supported (93)`。侧车增加了 RFCOMM 套接字启动检查，并在 systemd 沙箱放行这一地址族。已批准对端仍须满足 BlueZ 服务身份、指定设备路径及已配对和绑定的检查。
- 从锁定的 6.12.49 内核原始归档提取 `net/bluetooth/rfcomm/` 三个源文件，以同版本发布头和 `Module.symvers` 进行标准 Kbuild 外部模块编译。AArch64 模块 vermagic 匹配。临时加载后内核确认初始化 RFCOMM TTY 和套接字层。编译器为 GCC 15.2，原内核为 GCC 14.2。后续正式固件应使用锁定工具链，把 RFCOMM 构建为模块并随内核构建产物安装。此处只加载到当前运行内核。
- 临时启动受限 RFCOMM 侧车，N1 建立加密 BR/EDR 连接，通过控制通道收到棒子 HTTP 503。试验使用合成凭据，尚未完成应用配对。管理 API 查询返回 HTTP 200 和 `owner_setup_available=true`。配对窗口须由首次设置后的所有者打开。测试侧车已停止，N1 上临时可执行文件和配置已删除并回读。
- 侧车启动检查的源码通过格式检查、78 项 BLE 测试和 ARM64 发布构建。正式启用、重启后的模块加载、应用配对及通话仍待验证。

## NasSimHub 绑定页识别信息

- 新增带版本的 BLE 发现格式，携带 Wi-Fi IPv4、eMMC 容量、当前启动槽和固件版本。N1 用 BlueZ 观察到的 MAC 标识候选设备。实机短时广播和 N1 扫描已逐项核对上述字段。广播已经停止，双端临时可执行文件已删除并回读。
- 最新流程要求 N1 手动输入棒子后台的六位一次性蓝牙配对码。已绑定棒子应锁定原 NasSimHub。只有棒子管理员解除绑定才开放再次配对，并更新验证码。发现广播只提供设备信息。这一版尚未接入管理员解绑、独立配对窗口与 N1 的绑定页面。

## 独立蓝牙绑定候选

- Core 给 NasSimHub 使用单独的持久化记录和网关身份。控制、配对和 PCM 经自己的一组仅 root 本机可接入的 IPC 端点，浏览器只可提交管理员操作。AirSIM 继续使用原持久化记录与端点。
- 所有者在棒子蓝牙页打开两分钟配对窗口。NAS 绑定在重启或后端授权暂不可用时保留。有效绑定拒绝第二次配对，近期认证的所有者可以撤销，旧会话和凭据随即失效。可打开新窗口并获取新码。持久化写入出错时该 NAS 控制器停止受理后续请求。
- N1 的 `pair-confirmed` 会先显示观察到的 MAC、Wi-Fi IP、容量、启动槽与固件版本，再从 stdin 读取六位数字。不同设备使用独立配置文件。生产网页入口及多个同时活动的通信线路仍待完成。
- Core 与网关回归覆盖配对持久化、授权丢失、解绑权限及对 AirSIM 的隔离。Edge 拒绝从浏览器伪造 NAS 本机配对/媒体请求。网页回归覆盖前导零、已绑不显示第二个码、解绑和退出。候选尚未安装在棒子上。新设备的系统蓝牙加密配对与不预填地址的接入仍待完成，当前系统服务保留指定对端和已绑定检查。

## 主线整合验证

- RustSimHub 以 `de663743` 为起点，只迁入蓝牙依赖和配对改动。手动保留主线登录、网络持久回执和统计命令。NasSimHub 的五笔蓝牙提交已更新到 `main` 的 `75bb5bf`。
- `cargo test --offline --locked -p rustsimhub-wire -p rustsimhub-auth -p rustsimhub-core -p rustsimhub-airsim -p rustsimhub-ble -p rustsimhub-edge --features rustsimhub-ble/nas-bluetooth,rustsimhub-edge/airsim-voble` 通过 602 项，2 项硬件测试忽略。格式检查和 Core、Edge、NAS 蓝牙侧车 ARM64 发布构建通过。蓝牙控件、通信、登录和网络回执等 14 组 Node 回归通过。真实 Chrome 在 320、390 和 1280 像素宽度验证首页签名登录、权限控制和回执恢复，缺模块对照按预期失败。
- 此次主线整合未写设备。N1 只读复核确认已知联调临时文件均不存在，NasSimHub 服务正常，约有 1.6 GiB 可用。部署后还要清理新增的中转文件。

## N1 配对验证 API

- NasSimHub 主线支持私有多棒配置目录。网关按线路隔离凭据和通话所有权，拒绝重复 MAC、线路或套接字目录。七份配置是软件上限，真实无线并发容量待测。
- API 使用现有管理员会话。扫描返回 MAC、Wi-Fi IP、容量、启动槽和固件版本。提交时重新核对候选信息，用设备后台的六位一次性配对码完成绑定。绑定后验证使用新挑战核对棒子的身份，不把保存了配置等同于已连通。见 [NasSimHub 配对接口契约](https://github.com/Viper-Boss/NasSimHub/blob/a528e609b0f135c787292a251c3899cc5a280f6d/docs/RUSTSIMHUB-BLUETOOTH.md#native-pairing-api)。
- NasSimHub 的 `go test -race ./internal/rustsimbt ./cmd/rustsimhub-bluetooth ./internal/airsimgw ./internal/httpapi ./cmd/modemdeck` 和原生 ARM64 构建通过。Unix 套接字夹具使用真实配对凭据格式，正向证明成功，错误证明及成员调用被拒绝。扫描和配对使用真实无线适配器的路径尚未运行。
- 本轮没有更改 N1 或棒子的服务。真机首次绑定、解绑后重绑和多棒通信仍需分别验收。

## N1 管理员配对页

- NasSimHub `ba3872c` 新增独立的管理员设置入口。管理员先核对五项设备信息，再选择已授权的线路并输入六位码。保存回执与真实蓝牙复核分别展示。页面离开会清除配对码并取消在途网页请求，结果不明确时需要先读取已保存的绑定。
- 锁定依赖的 `npm run test:contracts` 通过 774 项，`npm run build` 通过类型、生产构建和体积预算。Chrome 用真实组件和合成 API 在 360、1280 像素宽度分别核对完整配对与结果不明分支。记录未进入真实设备，N1 当前网页仍是原部署。

## 安装前复核

- N1 安装候选对应 NasSimHub `18acf5e`，包含已验证的 ARM64 API 与生产网页。两件载荷及约 22 MiB 的传输包均通过 SHA‑256 回读。N1 仍运行原 API 和网页，预检确认约 1.6 GiB 可用空间及旧发行目录，已有联调临时文件未发现。
- 167 仍使用已确认的 132 版，更新账本候选为空，从 A 槽稳定启动，Wi‑Fi 正常。当前内核与本机候选 RFCOMM 模块的版本标记一致。实机安装、Owner 创建和蓝牙绑定仍待完成。
- 已只读确认 N1 的 API 和网页共用当前发行指针，原发行目录可作为整套回退入口。167 的六件发布载荷已通过生产 ARM 更新器的本机打包和预览演练。测试使用一次性密钥，改用设备公钥核验测试包时被拒绝，篡改测试包也被拒绝。临时包已删除，正式签名仍待授权。

## 目标布局

历史对照方案曾为 4 GB 预留 512 MiB 录音与 320 MiB 签名固件空间。当前 [4 GB 存储分支](https://github.com/Viper-Boss/RustSimHub/commit/ad92c7d21dea8d398787fe2a4841f5861f2cdb6c)沿用 A/B 各 1,024 MiB、通信记录 256 MiB、设置 128 MiB、限流 64 MiB、密钥 64 MiB、启动账本 8 MiB，取消专用录音分区，签名固件区为 832 MiB。8 GB 保留录音分区。

存储联调分支上的 `tools/system/plan_ab_app_storage.py BEFORE.sfdisk AFTER.sfdisk --expand-system-slots` 能离线生成 GPT。稀疏磁盘上的 `sfdisk` 写入和校验及 JSON 逐项对照通过。该分区工具与对应启动挂载改动留在存储联调分支。扩大系统槽会移动共享分区起点，需先在离线维护入口复制并验证待迁移分区，再写入实机。当前实机仍是 608/608 MiB。

## 配对失败回执复验

- [NasSimHub 5a9ae88](https://github.com/Viper-Boss/NasSimHub/commit/5a9ae8843949889522b2ce123592809f175e9b2d)识别棒子明确拒绝的过期窗口、错码及已有绑定。断流、截断和未知写入结果仍要求核对两边记录，页面不自动重新提交。
- Go 竞态复验覆盖蓝牙客户端、HTTP API、AirSIM 网关和蓝牙命令。网页契约 774 项全部通过，生产网页、ARM64 API 与本机传输包校验通过。安装候选没有上传到 N1。
- 167 的 USB 直连身份 API 返回 200 且允许首次创建管理员，A 槽状态为 stable，Core、Edge 和 BlueZ 正在运行，RFCOMM 尚未加载。安装授权、个人管理员设置和正向绑定／解绑复验仍待完成。整体验收 81.5%。

## ARM64 启动与回退演练

- 2026-12-02，原本地 `CGO_ENABLED=0` 的 N1 API 候选在 QEMU 里因缺少生产 Opus 后端拒绝启动。用仓库 Dockerfile 的 CGO 和静态链接参数重建两份固定源码，libopus 采用 [Debian ARM64 1.3.1-3](https://packages.debian.org/bookworm/arm64/libopus-dev/download)，下载包通过 SHA-256 核对。两份 ARM64 ELF 无动态解释器，正式待装包是新构建的 5a9ae88 CGO 版。
- 在 WSL 的隔离网络用实际 ARM64 二进制启动旧候选、切换新候选、校验管理员登录与匿名请求拒绝。把临时蓝牙目录改成 0755 后启动按预期失败，恢复 0700 并切回旧候选，使用同一份测试数据库重新登录并读取绑定列表。模拟回退基线是 18acf5e，真实 N1 发行目录仍待复验。
- 在同一 ARM64 构建环境跑通生产 Opus 编解码及丢包隐藏、双向 WebRTC 回环、Ogg Opus 写入和空录音拒绝四项。仅启用回环网卡的首次 WebRTC 测试因没有 ICE 主机候选超时，在仍与外部隔离的命名空间增加临时测试网卡后通过。未接真实蓝牙通话。
- 167 首次管理员接口复查返回 200，仍允许创建首个管理员。此次只在本机生成和验证，未将包上传至 N1。整体验收 81.5%。

## Rust 与 Go 配对互通

- 在 WSL 隔离网络中以私有 Unix 套接字连接 RustSimHub 固件候选 `7d6dc23` 的生产配对网关与 NasSimHub `5a9ae88` 的生产蓝牙客户端。使用合成设备资料，单独运行 Go 竞态测试。两边实际完成六位码加密登记、新挑战的身份回执核验和 NAS 配置持久化。
- 关闭窗口与错码各自正确返回，错码未生成 NAS 配置。已绑定时无法再开窗口。重新载入 Rust 网关状态后原凭据仍有效，解绑后原凭据立即失效。新码成功替换同一棒子和线路的 NAS 凭据，只有新凭据能核验身份。
- 演练使用合成传输和线路数据，实际 BlueZ、RFCOMM 和真机部署仍待复验。未写入设备。整体验收 81.5%。

## N1 实机目录与本机预置演练

- 2026-12-02 只读确认 N1 的 API 和网页服务均运行中，发行指针仍指向原版。网页实际从发行目录的 `web/index.html` 提供，蓝牙配置目录未启用，系统可用空间约 1.5 GiB。已知联调探针路径均不存在。167 的 USB 身份接口仍报告等待创建管理员。
- 使用实测目录结构和真实待装包在 WSL 预置新版。核对包与载荷摘要，换入独立的 API 和网页文件，未改动的启动文件使用硬链接节省空间。原 API、原网页和当前发行指针完整保留。篡改包和重复预置均被拒绝，暂存目录自动清理。此项未上传 N1，也未重启其服务。整体验收 81.5%。
## 目标布局

先前的 4 GB 方案为 512 MiB 录音区和 320 MiB 签名固件区，已用于历史离线验证。现目标将两者合并为 832 MiB 的签名固件区。A/B 各 1,024 MiB、通信记录 256 MiB、设置 128 MiB、限流 64 MiB、密钥 64 MiB、启动账本 8 MiB。p21 从目标表中移除，p22 保留编号与 UUID，前 13 项的编号、位置与内容范围保留。原可分配区域尾部余 5 MiB。8 GB 保留专用录音区。

本轮只读复核确认测试棒仍从 608 MiB 的 A 槽启动，签名固件区为 256 MiB。已挂载的录音区有 0 个文件。运行 `python -B -m unittest discover -s tools/system -p test_dual_slot.py` 和 `python -B -m unittest discover -s tools/second-board -p test_plan_gpt.py`，分别通过 9 项和 12 项。用仓库 GPT 解析器回读主备表和 CRC，并用 WSL 的 `sfdisk --verify` 校验临时磁盘上的主备表。前 13 项一致、p22 标识不变、目标表共 21 项。当前 608+608 MiB 布局、旧的 320+512 MiB 扩容布局及新的 832 MiB 布局均在私有挂载命名空间连续运行两次挂载脚本，新布局的录音路径保持未挂载并由 root 所有。实体设备未写入，整机双槽启动和数据迁移仍待实测。

### 通话与录音交付范围

| 模式 | 通话 | 录音 | 可选设备 |
| --- | --- | --- | --- |
| NasSimHub 托管 | 棒子提供 SIM 和音频接入，NasSimHub 处理控制及媒体 | NasSimHub 直接写入 NAS | 4 GB、8 GB |
| 直连与 NAS 录音 | 网页、AirSIM 或 SIP 直接通话 | 已绑定的 NasSimHub 收取独立的两路音频副本并写入 NAS | 4 GB、8 GB |
| 棒子录音再上传 | 通话走直接连接 | 先写入棒子的专用录音分区，随后上传至已绑定的 NAS | 8 GB，4 GB 页面显示禁用且服务端拒绝选择 |

三选一以棒子保存的设置为准，棒子所有者与已绑定 NasSimHub 上的管理员均可操作。NasSimHub 应通过现有配对身份核对写入和回读。通话开始时确定模式，当前通话期间保存的新设置用于下一通。旁路媒体只接收实际发送和接收的两个方向，录音连接断开时向管理界面报告录音中断，原通话继续。现有 NasSimHub 蓝牙接入可复用单路网关控制及 PCM，尚未把上述模式接到双向通话、录音与上传流程。完成两端联调后，再演练两槽、共享数据与 USB 恢复路径，最后执行设备迁移。

用 `tools/system/plan_ab_app_storage.py BEFORE.sfdisk AFTER.sfdisk --expand-system-slots` 离线生成 GPT。稀疏磁盘上的 `sfdisk` 写入和校验及 JSON 逐项对照通过。启动挂载支持现有 608 MiB 与目标 1 GiB 两种布局。扩大系统槽会移动共享分区起点，需先在离线维护入口复制并验证待迁移分区，再写入实机。当前实机仍是 608/608 MiB。
