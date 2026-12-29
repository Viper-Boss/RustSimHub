# UPD-07 同批公开内核制品核验

基线为 `131ea1bec57bb5dadef5506a079aa4fec801c379`。本轮在断网的 Linux 用户命名空间复验了第二次 P6T 完整重建的公开输出、原版 Debian 包和上游 boot。重新生成了 UFI003 音频设备树与启动镜像摘要，未重新编译整棵内核。历史锁、原构建目录和原始制品均未修改。

## 实物与结论

- `firmware/kernel/upstream-source.lock.json`、`base-build-profile.json`、板级记录和构建报告对应源提交 `93a71ee9468dd8d47a9e082e5d818608f08712e3`、源树 `72d4e8e42649f763dd969a1de893051ed64387a1`、内核 `6.12.49-msm8916-g93a71ee9468d`。构建脚本和配置摘要匹配报告。两份原始报告 BUILD-REPORT 与 PACKAGED-MODULES 的 SHA-256 分别为 `187e8238c5adeaf8215633c79dbb27d5f461445910ed8919f4f0a46ef4b54748` 和 `d61bb2a71bc1965283291277e3387f755bb0aa26c31c762effd3c41c6615cef6`。
- 上游 boot 和 linux-image 包的 SHA-256 分别为 `874628988a083f3733e3061cc84c5717ce8e3e61d7b081bf068d03432080158c` 和 `90f9d537d9cec00f41098c152e4475af9cf4b973a5ea1ee4dacf2f0fc4dd87a2`。重建 Image、Image.gz 与上游一致，压缩内核、配置、System.map、内置模块清单及元数据均与该包相符。vmlinux 和 Module.symvers 对照同批构建报告。
- 同批 UFI001C 和 UFI003 原版 DTB 逐字节匹配 Debian 包并验证 compatible，其 SHA-256 分别为 `8d9583466d9d57b7e9f3ac6a2266266161f46329e9e0de5372c5cec4d3c2a5fd`、`5c5a12a8237af1d5451774f497dbd75f0c610134db8ec5d9590d741871afab19`。用同批 dtc 重建 UFI003 音频 DTB 为 `afb1027cc0371d491349dba868bdbabb927ac87c71f8a447dc504303f93f7425`。按原始配方在内存补零至 64 MiB 的摘要 `d5790e07a8ee67c6d80ec24ea9b0cd4b5a78ab4440a3de2b8767fea58a03eaee` 同时匹配 board.toml 及 base-system.lock.json，仅适用于该 UFI003 配方。
- 681 个原装 ARM64 模块逐一验证路径、大小、SHA-256、0644、单链接、vermagic 和顺序。包内文件均为 root:root，副本由普通用户持有。以同批 System.map 执行 depmod -e -F，无未解析符号或其他告警，重建 681 行、1245 条依赖与包内逐行集合相同。modinfo 读出 Dual BSD/GPL、GPL、GPL v2 三类模块许可和 123 个去重的非空固件声明。声明含通配项，不能推断目标板需要全部文件或有权分发。

## 复验

普通用户在 Linux 下使用 Python 3.11+ 与 kmod。下列变量表示独立临时目录中的 P6T 输出副本、仅含已锁定 boot.img 和 linux-image 包的公开参考目录、同批 dtc、尚不存在的输出目录。保留 P6T 的 build、packaged-modules、两份 JSON 报告及其原权限。核验器只读这些输入，depmod 只在临时副本生成索引。

```sh
python3 -B tools/rebuild-audio-dtb.py --input-dtb "$BUILD/build/arch/arm64/boot/dts/qcom/msm8916-thwc-ufi003.dtb" --dtc "$DTC" --out "$AUDIO"
cp "$AUDIO/audio.dtb" "$REFERENCE/audio.dtb"
python3 -B tools/kernel-artifact-audit/check_rebuild.py --build "$BUILD" --reference "$REFERENCE"
python3 -B tools/kernel-artifact-audit/test_audit.py
python3 -B tools/kernel-artifact-audit/test_rebuild.py
unshare -Urnm python3 -B -m unittest discover -s tools/system -p test_device_firmware.py
unshare -Urnm python3 -B -m unittest discover -s tools/system -p test_firmware_extract.py
```

实物检查返回 `public_batch_verified=true`。另在临时完整副本分别加入额外模块、放宽至 0666、翻转一个模块的末字节、用 UFI001C 覆盖 UFI003 DTB、改写 modules.order，依次拒绝为 `unexpected_module`、`file_mode`、`module_bytes`、`package_mismatch`、`module_order`。合成测试原有 22 项和新增 6 项通过，设备固件装载器 14 项通过。

固件提取的目录夹具通过 10 项。它只替代 FAT 挂载及卸载，使用合成文件视图、真实 ext4 镜像和 debugfs，执行原有 MBN 分段校验、来源限定、权限检查、清单生成和中断恢复。成功前后逐项比对源文件与镜像的摘要。隔离环境不能挂载 vfat loop，原内核挂载测试类仍单列跳过，合成目录不能验证 FAT 驱动或挂载行为。

## 固件来源与边界

`firmware/system/overlay/usr/local/libexec/rustsimhub-firmware-extract` 要求本机通用配置请求并限定唯一的 modem 与 persist 来源，前者使用只读 loop 和只读挂载，后者使用只读 debugfs。设备专有文件只留在本机。对应 `rustsimhub-device-firmware` 按允许名单、属主、权限及 SHA256SUMS 校验，合成材料覆盖损坏、异常路径和已装副本检查。

以上支持固定公开制品的离线匹配及固件来源约束。没有核验设备私有固件字节、实机启动或额外文件分发许可。历史根文件系统的模块压缩归档与板级模块清单是不同对象，本次没有这两份原始文件，未用 Debian 包或 P6T 清单冒充其摘要。未接设备、未读写真实基带、NV 或校准数据，未签名或刷写。旧 C17 索引及其漂移结论保持原样。
