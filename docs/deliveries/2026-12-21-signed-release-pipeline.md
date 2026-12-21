# RustSimHub 正式签名包离线工具

基线为 `157a2b665a2cbff817cde6284168552d3d14609b`。固定 P0–P7 里程碑仍为 81.5%。硬件写入及实际升级回退待独立验收。

## 使用条件

- 按现有 `tools/product-release/release.py` 流程准备真实板型应用载荷和其源代码归档的 SHA-256。
- 准备由同一源代码归档构建的两个板型更新器。UFI003 使用默认特性，UFI001C 使用 `ufi001c-release`；`--build-info` 的源归档摘要、数据库 schema 和格式须与参数一致。
- 在隔离 Linux 审核环境使用可运行的更新器。ARM64 更新器可通过 QEMU 的独立启动脚本执行。现有更新器要求 UID 0，可在无网络用户命名空间映射临时 root，使用临时目录和测试密钥。

离线测试命令示例

```bash
RSH_UFI003_TEST_UPDATER=/path/to/ufi003-updater \
RSH_UFI001C_TEST_UPDATER=/path/to/ufi001c-updater \
unshare --user --map-root-user --net \
  python3 -B -m unittest discover -s tools/product-release -p test_signed_release.py
```

工具调用现有更新器的 `make` 或 `make-forwarding`、`pack-application`、`verify-app-file`。板型、真实格式 `RSHAPP01`、架构 `aarch64-linux`、Ed25519、ELF 和包内文件校验均由更新器负责。工具复核调用方提供的目标板型、版本 floor（新 epoch 必须大于 floor）、schema、本次源代码归档摘要以及另一板型更新器的拒绝结果。

```bash
python3 tools/product-release/signed_release.py \
  --updater /path/to/ufi003-updater \
  --opposite-updater /path/to/ufi001c-updater \
  --board ufi003-v02 --source "$SOURCE_SHA256" \
  --epoch 205 --floor 204 --schema 6 --format 2 \
  --payloads /path/to/reviewed-payloads \
  --output /path/to/new-test-output --test-key
```

测试包文件名前缀为 `TEST-ONLY-`，只保留测试公钥。维护签发须显式提供已批准的 `--seed` 与 `--public` 替代 `--test-key`。输出包含摘要、兼容性清单及 `release_ready: false`，供审核者后续开展真实验证。真实文件的编译出处、在线升级、回退、设备现有 floor 和数据库迁移仍需要独立审核。

## 本轮离线验证

在 WSL 隔离用户和网络命名空间中通过 QEMU 执行由 `a3d2c3c3c47a9fe62a076eae0de8ec687186f63f` 构建的两个真实 ARM64 更新器（与上述基线源代码树一致）。3 组测试通过，覆盖两个板型和格式 1/2 的四套临时签发包、相反板型拒绝、损坏载荷、错误 ELF、等于设备 floor 的版本、schema 不匹配、保留已存在的输出目录。测试采用临时密钥及合成 ELF 文件，不执行应用载荷。
