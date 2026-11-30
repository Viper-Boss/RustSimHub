# UFI001C 内存引导诊断

2、5、30 秒探针在 ARM64 入口读取架构计数器，到点调用 PSCI `SYSTEM_RESET`。它们不进入 Linux，也不执行存储 I/O。实机测试中，2 秒与 5 秒探针分别在约 5.4 秒和 8.3 秒后返回 Fastboot；30 秒是在单独的原厂 SBL1 测试里约 33.8 秒后返回。这些时间含平台重启和 USB 枚举。LK2nd 包装可用来排查同一板型的原引导器设备树选择。

[artifacts](artifacts) 包含三份 140 字节的原始 ARM64 启动文件和 SHA-256 清单。下列构建命令把它们封装成可由兼容 Fastboot 引导的临时 Android boot 镜像。只使用 `fastboot boot` 内存试跑，且先逐台核对板型及恢复入口。用于 131 的启动包仍从[项目预发布](https://github.com/Viper-Boss/RustSimHub/releases/tag/ufi001c-ab-131-preview)获取。

## 生成内存镜像

准备已验证的 **UFI001C 131 静态设备树**，或包含同一设备树的原始 131 boot 镜像。设备树大小为 52,146 字节。脚本按固定 SHA-256 匹配，也能从原始 boot 镜像检索。使用 [A/B 构建指南](../../docs/BUILD-AB-FIRMWARE.md)的 UFI001C 镜像构建流程获得 boot 镜像。LK2nd 包装为可选项，输入[官方 23.1 的 MSM8916 镜像](https://github.com/msm8916-mainline/lk2nd/releases/tag/23.1)。脚本校验输入和输出摘要，并要求一个新的输出目录。

```sh
cd tools/flash-diagnostics
python3 build-ram-probes.py \
  --dtb-or-boot /path/to/boot-ufi001c-131.img \
  --lk2nd /path/to/lk2nd-msm8916.img \
  --output ram-probes
```

输出包括三个 `arm64-reset-*.img`，另有可选的 `lk2nd-23.1-ufi001c-ram.img`。LK2nd 包装在原 MSM8916 zImage 后附匹配的静态设备树，并重算 legacy boot header 的长度和 boot ID。上游 LK2nd 镜像与设备树按各自来源的许可获取。该目录的探针逻辑适用仓库的 AGPL-3.0。

## 从汇编核对原始文件

需要 GNU AArch64 binutils。使用临时目录重编译，再逐字节核对已发布的原始文件。

```sh
scratch=$(mktemp -d)
for seconds in 2 5 30; do
  aarch64-linux-gnu-as --defsym "HOLD_SECONDS=$seconds" \
    -o "$scratch/reset.o" arm64-reset-probe.S
  aarch64-linux-gnu-objcopy -O binary -j .text \
    "$scratch/reset.o" "$scratch/reset.Image"
  cmp "$scratch/reset.Image" "artifacts/arm64-reset-${seconds}s.Image" || exit 1
done
(cd artifacts && sha256sum -c SHA256SUMS)
```

本次发布前重建三个原始探针和四个封装镜像，并与历史实测样品逐字节核对。另验证错 DTB、错 LK2nd 以及已存在的输出目录均会被拒绝。本次整理在电脑上完成。
