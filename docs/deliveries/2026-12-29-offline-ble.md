# BLE 应急配网的离线能力与授权核验

2026-12-29，核验基线 `2285f2546684f90e8fd0f7de499af39a7835d626`，与 `a4db84dc592c8ebafa2d8a091f011f595d552822` 同树。按 [BLE 原任务](../ble/README.md) 与进度表逐项核对。以下五项建议按原离线条件销项。硬件、生产迁移、浏览器无线互通及断网恢复验收保留，固定里程碑仍为 **81.5%**。本次仅查阅仓库和运行离线软件测试。

## BLE0-01　板级能力矩阵

UFI003 的来源见 `tools/rootfs/firmware/upstream.lock.json`、`firmware/kernel/upstream-source.lock.json` 和 [内核及 DTB 对照](../KERNEL-PROVENANCE.md)。KyonLi 内核版本 6.12.49-1，源码 `93a71ee9468dd8d47a9e082e5d818608f08712e3`，锁中记录 boot 镜像、源码包与 qcom 设备树来源。基础内核与原模块重建记录见 [P6T](../VALIDATION-FULL-KERNEL-P6T.md)。当前每根棒子的实际启动 DTB、控制器固件版本及校准来源未逐台核实。`firmware/base-system.lock.json` 中 BlueZ 来源的 libbluetooth3 为 5.82-1.1，守护进程实际版本另待只读回查。

历史证据 A 为 [12 月 1 日 N1 联调与启动记录](../VALIDATION-N1-BLUETOOTH-STORAGE-20261201.md)，含 UFI003 重启、挂载和服务回读。证据 B 为 [12 月 3 日 N1 验证](../VALIDATION-WIFI-N1-BLUETOOTH-20261203.md)，记录固件源码 `d4786c52`、另装蓝牙组件 `42ec6a98` 和测试棒固件 135。仅沿用当时记录的设备和用途。

| 能力 | 现有证据 | 尚未知 |
|---|---|---|
| HCI | A 记录两端安装 BlueZ，控制器可见、LE 发现与数字比较绑定成功。原镜像 RFCOMM 曾报 93，后用配套模块复核。 | 当前各棒 HCI 索引、控制器版本及重启后状态。 |
| LE Peripheral | A、B 证明发现广播。源码 `crates/ble/src/manifest.rs` 要求 peripheral。 | 实际适配器 Roles 与专用恢复服务可连接外设能力。 |
| Advertising | A、B 均有短时广播及 N1 读取发现字段的实测。 | 恢复服务专用 UUID 广播、并发实例上限及长期稳定性。 |
| GATT | `crates/ble/src/bluez_gatt/` 和 `firmware/system/ble/material_plan.py` 提供固定对象及受限注册路径。 | 真实 BlueZ 注册、通知、订阅与浏览器读写。RFCOMM 控制回执仅证明另一条通信路径。 |
| RF | A、B 有测试棒与 N1 无线发现、绑定和加密连接记录。 | 每板天线、距离、干扰、有效吞吐与不同批次一致性。 |

## BLE0-02　待审核的只读检查清单

以下命令本轮均未执行。获得对指定单台设备的单独 BLE 只读授权后，先核对板型、当前槽、维护通道、通信空闲和退出路径。先在本地私有目录确认已有该设备的原镜像、分区表、身份与校准备份可读，核对已有摘要和恢复入口。缺失或不匹配就停止，不在线补做分区备份、恢复或切槽。只记录脱敏结论，原始数据仅留 `.private/` 或 `.local/`。

1. 分条查看启动版本与驱动。没有对应节点即记未知。

```sh
uname -r
tr '\000' '\n' < /sys/firmware/devicetree/base/compatible
ls -1 /sys/class/bluetooth
grep -E '^(bluetooth|hci_uart|btqca|rfcomm) ' /proc/modules
dpkg-query -W bluez libbluetooth3
systemctl is-active bluetooth.service
busctl --system --no-pager --acquired list | grep '^org.bluez '
```

2. 仅当服务已经在运行、总线上已有 BlueZ 且确认索引为 hci0 时，按下列只读属性检查。禁止自动启动服务。索引不符先停止核对。接口缺失或拒绝即停止该项，不能据此断言硬件不支持。

```sh
readlink -f /sys/class/bluetooth/hci0/device/driver
busctl --system --auto-start=no get-property org.bluez /org/bluez/hci0 org.bluez.Adapter1 Powered
busctl --system --auto-start=no get-property org.bluez /org/bluez/hci0 org.bluez.Adapter1 Roles
busctl --system --auto-start=no get-property org.bluez /org/bluez/hci0 org.bluez.LEAdvertisingManager1 SupportedInstances
busctl --system --auto-start=no introspect org.bluez /org/bluez/hci0 org.bluez.GattManager1
```

3. 设备身份变化、会话异常、业务恢复、权限不足或任何命令超时立即退出，保留最后成功步骤。结束时只关闭本次查询和维护连接。禁止提权重试、加载模块、开关无线、主动扫描、注册广播或 GATT、配对、改信任、重启、写 NV 或校准区。只读步骤不安排回写式回滚。

## BLE1-01　帧与资源限制

`crates/ble/src/manifest.rs` 固定根路径 `/org/rustsimhub/recovery/v1`。服务 UUID 为 `002c85a2-c6d6-411c-b266-9e99fb4cdd0a`。

| 特征 | UUID | 操作 |
|---|---|---|
| DeviceInfo | `4a13c416-2d30-46e1-a8fe-8cc00fa82ce7` | 读 |
| AuthExchange | `f443c973-2d89-4991-830f-634bd75dc3cd` | 写、通知 |
| Command | `dc9899ec-c8f0-43cf-9202-ed5cdebd4562` | 写 |
| Result | `4faaacb4-d4aa-44df-afdd-5e474c9e7f86` | 读、通知 |

`crates/ble/src/framing.rs` 和 `transport.rs` 使用 RB、版本 1 和类型 1 认证、2 命令、3 结果。12 字节头含小端消息号、分片索引、分片数和总长。初始属性预算 20 字节，受信任 MTU 协商后至多 244 字节。消息上限 2048 字节、256 片，重组限时 15 秒，结果队列上限 4，单连接独占。乱序、重复、越界、错误特征或超时关闭重组上下文。见 `crates/ble/src/tests.rs` 和 `configurator/src/gatt-framing.js`。

## BLE1-02　会话与签名

`crates/recovery-session/src/{lib,context,record,tests}.rs` 使用 snow 的 `Noise_XX_25519_AESGCM_SHA256`，由 Noise 完成 X25519、HKDF 与双向 AEAD 密钥和计数器管理。Ed25519 身份签名绑定角色、用途域、设备 pin、恢复公钥、代次、会话随机数、Core 绑定和转录哈希。应用记录另核对方向、顺序和请求 ID。错 pin、错误身份、跨会话、重放和乱序均有拒绝用例。握手 10 秒，会话 300 秒，最多 128 个请求，正文上限 1024 字节。`configurator/src/crypto/secure-session.js` 要求不可导出的 Ed25519 签名句柄，`production-backend.js` 限制在途交换并处理断连。离线验证不证明真实浏览器和无线端互通。

## BLE2-01　授权与撤销

`crates/auth/src/recovery_grants.rs` 的登记、撤销和查询调用 recent_owner，核对预期 generation 和请求 ID，丢回执可查原请求。`crates/storage/src/recovery-grants.sql` 将能力限定为 `wifi.recovery`。`crates/auth/src/recovery_capability.rs` 复核连接与授权，授权记录本身不产生登录身份。独立恢复公钥不需导出 Owner 私钥，也不使用匿名认领窗口。`crates/auth/src/recovery_grants/tests.rs` 覆盖近期 Owner、无效密钥、撤销、恢复与默认库拒绝。见 [显式迁移边界](../ble/recovery-grants-implementation.md)。本次没有迁移生产库、创建授权或启用服务。

## 测试记录

主线隔离环境执行 `cargo test --locked --offline --workspace --all-features --no-fail-fast`，核对 rustsimhub_auth 135、ble 190、recovery_session 11、wire 42 项均通过，四组均无忽略。配置器直接运行以下三个 Node 测试均退出 0，覆盖帧边界、回执丢失后只查原操作、取消与过期。首次带实验性默认模块参数时本机 Node 拒绝该参数，移除后运行通过。

```sh
node configurator/tests/gatt-framing.mjs
node configurator/tests/controller.mjs
node configurator/tests/cancel.mjs
```
