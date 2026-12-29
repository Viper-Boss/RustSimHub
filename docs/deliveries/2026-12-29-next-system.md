# UPD-03 · 通用系统离线组合记录

2026-12-29，源码 `c08368444cddf7e5d07642a2eef75597477dcecf`，Git 树 `1e3f09d91591ba78b94c1c6176e6a1e2713ae1b2`。本轮仅核验通用文件系统内容，不制作可安装固件。首次部署、音频内核模块、引导链和真实启动另验。

## 输入与边界

- 采用仓库锁定的 Debian ARM64 基础系统。锁文件 SHA-256 为 `bb040be5491f6098b73c098110671c7bf2f89be46f9942bc342b5070b67e8190`。组合前重算基础树摘要，与清单 `c6992751d2d246fd423c3b0680fa47d622c711ec2cab494b5ded7c8da279b7c6` 相同。
- 按固定 Git 树导出源码，SHA-256 为 `5efd2d4881cc6041534ef7a720883e64e09f971686ad162a61a81aae05fd7e03`。归档中每个文件与 Git 对象逐一比对。使用 AArch64 GNU 工具链、已锁定的 Opus/ALSA 开发库和离线 Cargo 依赖。构建序号 236 仅用于隔离测试，没有签名、预占设备更新序号或创建 Release。
- 单独的[离线清单工具](../../tools/system/offline_profile.py)只接受 13 个标准程序、原生音频程序及 Opus 许可文件。普通用户先检查 ELF 架构、glibc 版本与摘要，用 QEMU 读取 Core、Edge、更新器、热点与启动器构建信息。初次探测中发现两个附加程序缺少源码摘要，补全构建环境并重建。最终五者的源码一致，数据库版本 6 和安装能力一致。
- [系统组合工具](../../tools/compose-system-tree.py)的离线参数与签名启动、A/B、自动热点、独立签到和外部组件参数互斥。离线目录没有签名安装清单。14 个程序和许可仅在工厂目录留样，另校验网络代理、USB 供网助手、mDNS 和灯控在系统执行路径的副本。音频程序仅留样，不启动音频或应用服务。转发、统计、蓝牙恢复和自动热点均未启用。

## 复核步骤

以下命令在干净源码目录运行。临时文件均放在源码树以外，`OUT`、`BASE`、`PUBLIC` 分别指向空构建目录、通用基础系统目录和隔离测试用的六个公开载荷目录。需要已配置的交叉编译环境，`AUDIO_SYSROOT` 指向固定的 ARM64 音频开发库目录。输入目录使用普通文件，禁止硬链接、符号链接和多余文件。

```sh
git archive --format=tar --mtime=2026-12-25T00:00:00Z 'HEAD^{tree}' > "$OUT/source.tar"
export RUSTSIMHUB_BUILD_SOURCE_SHA256=$(sha256sum "$OUT/source.tar" | cut -d' ' -f1)
export RUSTSIMHUB_BUILD_EPOCH=236
# 交叉构建分别使用以下参数，清单取 UFI003 更新器，另一板型另行校验。
build_arm() { cargo build --offline --locked --release --target aarch64-unknown-linux-gnu "$@"; }
build_arm -p rustsimhub-core -p rustsimhub-ctl -p rustsimhub-forwarder -p rustsimhub-edge --features rustsimhub-edge/airsim-voble
PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_PATH= PKG_CONFIG_SYSROOT_DIR="$AUDIO_SYSROOT" PKG_CONFIG_LIBDIR="$AUDIO_SYSROOT/usr/lib/aarch64-linux-gnu/pkgconfig" build_arm --manifest-path native/audio-alsa/Cargo.toml
build_arm -p rustsimhub-network-agent --bin rustsimhub-usb-share
build_arm -p rustsimhub-update
build_arm -p rustsimhub-compat -p rustsimhub-mdns -p rustsimhub-status-led -p rustsimhub-setup-ap -p rustsimhub-network-agent -p rustsimhub-recovery -p rustsimhub-core-launcher
ART="${CARGO_TARGET_DIR:-target}/aarch64-unknown-linux-gnu/release"
mkdir "$OUT/input" "$PUBLIC"
for name in rustsimhub-core simhubctl rustsimhub-edge rustsimhub-forwarder rustsimhub-audio-alsa; do
    install -m 0555 "$ART/$name" "$PUBLIC/"
done
install -m 0444 licenses/Opus-COPYING.txt "$PUBLIC/"
python3 -IB tools/test-arm-console-isolated.py "$PUBLIC"
cp "$PUBLIC"/* "$OUT/input/"
for name in update recovery migrate status-led network-agent setup-ap core-launcher mdns usb-share; do
    install -m 0555 "$ART/rustsimhub-$name" "$OUT/input/"
done
unshare --user --map-current-user --net python3 -EBs tools/system/offline_profile.py "$OUT/input" "$OUT/source.tar"
```

以下部分在一次性 Linux 构建环境以 root 运行，仅使用新建的普通文件，未挂载任何块设备。

```sh
unshare --net --mount --fork -- python3 -EBs -m unittest discover -s tools/system -p test_composition_permissions.py
unshare --net --mount --fork -- python3 -EBs tools/compose-system-tree.py --base "$BASE" --artifacts "$OUT/input" --offline-profile "$OUT/source.tar" --out "$OUT/compose"
cd "$OUT/compose"
test ! -e offline-test.ext4 && mkfs.ext4 -q -F -d rootfs offline-test.ext4 1024M
e2fsck -fn offline-test.ext4
# 逐项读取 SYSTEM-CANDIDATE.json 中 inactive_payload_directory 和 application_sha256 对应的文件。
debugfs -R "cat /opt/rustsimhub/factory/$RUSTSIMHUB_BUILD_SOURCE_SHA256/rustsimhub-core" offline-test.ext4 | sha256sum
```

## 实际结果

- 组合权限测试 5/5，含非特权服务用户、混入运行状态、修改二进制、链接替代和尝试激活的拒绝路径。Windows 文件权限语义无法验证 Linux 模式位，结果取自 WSL Linux 文件系统。
- 系统树审计通过，状态挂载点为空，未导入所有者、短信、无线凭据或签名私钥。12,396 个条目，树摘要 `20c5c263b1b18fc0f8c61741147112b07b8fd4187c6b6d321e9a77c5e0034f1f`。1 GiB 临时 ext4 五阶段只读检查通过。debugfs 逐项回读 15 份留样与 4 份运行路径副本，摘要全部一致。留样额外执行个人路径、私钥和凭据标记筛查。
- ARM64 隔离控制台 6 组通过，含 HTTPS、29 个静态资源、登录与旧会话、并发修改、设备切换及重启后的状态。仅为 QEMU 用户态验证。UPD-07 要求的同版整机来源、签名准入和真机证据均未用本轮结果替代。
