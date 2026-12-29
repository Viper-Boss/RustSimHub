# RustSimHub BLE Wi-Fi 恢复协议 v1

冻结于 2026-12-29。适用于 `rustsimhub-ble-recovery --serve-fixed-candidate` 与同一个显式启用安全恢复的 Core。只接受已由最近登录的 Owner 预授权的独立恢复公钥。配对、连接、知道设备公钥或能写入特征都不授予业务权限。未启用恢复时继续使用既有普通路径及 USB 检查。

## 入口与边界

服务 UUID 为 `002c85a2-c6d6-411c-b266-9e99fb4cdd0a`。BlueZ 对象树固定在 `/org/rustsimhub/recovery/v1`。每次发布只接受当期 BlueZ 唯一所有者和已绑定的同一设备。旧回调、跨设备请求或所有者变化不得复用会话。定义见 [manifest.rs](../../crates/ble/src/manifest.rs)、[GATT 回调](../../crates/ble/src/bluez_gatt.rs) 与 [传输状态机](../../crates/ble/src/transport.rs)。

| 特征及 UUID | 权限与状态 | 尺寸和处理 |
|---|---|---|
| DeviceInfo `4a13c416-2d30-46e1-a8fe-8cc00fa82ce7` | 允许当前设备在应用握手前读取固定公开能力 | 只返回静态 `DEVICE_INFO` 及其有效偏移后的内容。没有设备身份材料、授权清单或业务状态。 |
| AuthExchange `f443c973-2d89-4991-830f-634bd75dc3cd` | 只写请求和接收通知。固定通道前三次完整交换只允许握手 | RB 类型 1，严格分片。首条 ClientHello 恰为 106 字节。 |
| Command `dc9899ec-c8f0-43cf-9202-ed5cdebd4562` | 只写请求。必须完成双向身份绑定，逐条核验恢复授权 | RB 类型 2，单条密文 1–2048 字节，应用正文不超过 1024 字节。 |
| Result `4faaacb4-d4aa-44df-afdd-5e474c9e7f86` | 只读和通知。限当前连接，断开即清空 | RB 类型 3，偏移仅 0。只能读最近已成功通知的结果分片，未产生结果时拒绝。 |

写入只允许有响应的 request，偏移 0，不支持预写授权、可靠写或无响应写。初始属性上限 20 字节，12 字节头后每片 8 字节。可信 ATT 层确认 MTU 后，属性上限取 MTU 减 3 与 244 的较小值，组装途中保持原布局。头依次为 `52 42 01`、1 字节类型、4 个小端 u16，分别是消息 ID、从 0 开始的片序号、总片数和总长度。每方向 ID 从 1 连续递增，不回绕，不充当密码随机数。每次只组装一条，最多 256 片，15 秒超时，结果队列上限 4。重复、缺片、错类型、错序、超范围或时钟倒退使当前组装失败。参见 [分片实现](../../crates/ble/src/framing.rs) 和 [固定向量](../team/interfaces/t5-vectors-v1.json)。

## 本机通道及加密会话

产品入口由 [候选服务](../../firmware/system/product-profiles/rustsimhub-ble-recovery.service)、[固定角色检查](../../crates/ble/src/bin/recovery.rs) 和 [按需连接](../../crates/ble/src/core_channel.rs) 组成。首次完整 Auth 消息才连接 `/run/rustsimhub/recovery/core.sock`。早期独立服务 `rustsimhub-ble --service` 使用其他材料和端点，不自动切换。禁止客户端指定套接字路径、用户或业务接口。

- BLE 进程必须与受信安装记录的非 root BLE UID 和主组相符，不携带额外业务组。父目录由 root 持有且组及其他用户不可写。恢复目录必须由 Core 拥有、属 BLE 组，权限 2750。套接字同属主和组，权限 0660，单链接。连接前后检查设备号和 inode 一致，并核实真实 Core UID 和正 PID。
- [Core 监听器](../../crates/core/src/recovery_listener.rs) 通过 [SourceGuard](../../crates/core/src/recovery_transport.rs) 校验内核提供的 BLE UID、主 GID 和正 PID。同一时间仅一条连接，每次分配新随机数。IPC 为 4 字节大端长度，含 1 字节版本 1 和 1 字节类型，长度 2–2050。类型 1 为握手、2 为加密请求及应答，二者须通过上层会话校验。类型 3 仅接受空载荷，表示关闭传输，不触发业务操作。IPC 类型与 RB 类型分属不同层。单次读写预算 5 秒。
- [会话](../../crates/recovery-session/src/lib.rs) 固定使用 `Noise_XX_25519_AESGCM_SHA256` 和 Ed25519 双向签名，目的为 BleRecovery 1。ClientHello 由版本 1、目的 1、32 字节客户端公钥、8 字节大端非零授权代次、32 字节非零随机数、32 字节 Noise 首报文组成。Core 校验当前授权和设备绑定，客户端校验预先信任的设备公钥。握手总计最多 10 秒。正确签名仍须经过 [Auth 授权](../../crates/auth/src/recovery_capability.rs)。
- 会话最长 300 秒，受更短的授权或业务期限约束，最多 128 个请求，一次只允许一个在途。请求的受保护内容含 16 字节非零且会话内唯一的请求 ID、1 字节动作及 UTF-8 JSON 正文。应答绑定原 ID，正文同样至多 1024 字节。拒绝错误方向、序号、绑定、旧会话、重放和篡改。断开、撤销、超时或加密失败不得自动重发。

## 唯一允许的业务命令

[浏览器调用](../../configurator/src/production-backend.js)、[参数解析](../../crates/core/src/recovery_body.rs) 和 [Core 分派](../../crates/core/src/network_trial/provision/recovery/t5.rs) 共同限制下表。正文只能为对象，字段必须恰好匹配。禁止使用额外字段、重复字段或位置数组。读取状态和查询操作受 3 秒上限约束。写入受原网络/通话互斥、当前恢复授权、原试验及最短期限约束，Core 试验不超过 40 秒。

| 编号 | 动作 | 允许正文和前置 | 结果 |
|---|---|---|---|
| 1 | ReadStatus | 空对象 `{}`，有效恢复授权 | 仅 `contract`、`source`、`wifi`、`busy`、`recovery_available`。可用状态本身不授权写操作。 |
| 2 | BeginWifi | 仅 `ssid` 与 `passphrase`。SSID 为 1–32 个 UTF-8 字节且无控制字符。口令为 8–63 个可打印 ASCII 字节或 64 个十六进制字符。无冲突试验且持有网络锁。 | 临时试验和原请求回执。Ready 仍需显式确认。 |
| 3 | QueryOperation | 仅 `target_request_id`，规范小写带连字符 UUID，限当前授权可见的目标 | 查询原操作。找不到记录不推断操作已成功或可重试。 |
| 4 | ConfirmWifi | 仅 `trial_id`，64 个小写十六进制字符。原授权、会话和试验匹配且仍处于 Ready | 进入保存流程。仅可信回执明确已保存才报告成功。 |
| 5 | CancelWifi | 同一 `trial_id` 约束。原试验仍可取消，尚未保存、终止或超时 | 请求回滚。只有原事务证明恢复后才报告已回滚。 |

编号 6 在会话类型中有保留值 Disconnect，v1 业务分派返回 `invalid_input`。正常断开由客户端关闭连接。编号 7、8 属其他目的，BLE 禁止。未知编号、普通 AuthCommand、短信、电话、身份种子、文件、URL、任意网络配置、Shell、AT、QMI、OTA 和 Owner 管理均无入口。

业务应答 `contract=1`。错误对象仅含 `contract` 和 `code`，后者限定为 `invalid_input`、`permission_denied`、`busy`、`deadline`、`unknown`、`unavailable`。底层协议失败可直接关闭。丢失回执后保留原 ID 和 Unknown，只允许显式查询原操作，不得借重连续期、接管活跃试验、补交写请求或把关闭连接视为已回滚。

## 兼容升级规则与证据

各层独立检查版本。v1 不协商降级，不接受未定义的命令、路径或参数。兼容修订须保持 UUID、类型、尺寸、字节序、签名绑定、权限与已有状态语义不变。需要改变这些条件时另立版本和向量，保留旧实现独立验证，双方支持新版本后才允许显式切换。升级或回退不沿用会话、密文、在途操作或缓存授权，不能因此扩大授权、隐式迁移存储或回落到普通 Core 通道。

- [浏览器与原生互通](../deliveries/2026-12-29-next-ble.md) 记录了真实 Edge、WebCrypto、WASM 与原生合成对端 21 项，包括固定帧、UUID、非回显应答、错误 pin、篡改和旧会话。测试载荷仅在开发示例中有效。
- [本次独立核验](../deliveries/2026-12-29-six-ble.md) 覆盖固定套接字、内核身份、真实 Auth 与 Core 业务分派。上述两组离线证据均不代替实机无线连接、生产部署或断网恢复验收。
