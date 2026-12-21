# 交付记录：RustSimHub 正式签名发布离线校验流程（2026-12-21）

- **基线提交**: `157a2b665a2cbff817cde6284168552d3d14609b`（`origin/main`）
- **分支**: `codex/signed-release-pipeline`
- **固定里程碑进度**: **81.5%**（未改变分母/权重，因生产签名与双板型实机回退仍待维护者验收）

## 变更文件

- `tools/product-release/signed_release.py`：复用 `RSHAPP01` 包格式与 `RustSimHub.AppManifest.v1\0` Ed25519 签名域，支持 `ufi003-v02` / `ufi001c`（`aarch64`）与 format 1/2 文件清单，输出 `SHA256SUMS` 与 `compatibility-manifest.json`（标明 `upgrade_order: ["nas", "sticks"]`、`min_compatible_epoch`、`release_ready: false`）。
- `tools/product-release/test_signed_release.py`：纯离线测试密钥回归测试（双板型验签通过、错板型拒绝、篡改拒绝、错密钥拒绝、低 epoch 回退拒绝、schema 不匹配拒绝、元数据写入）。

## 验证状态与阻塞

- **离线验证**：见 `python3 -m unittest -v tools/product-release/test_signed_release.py`。
- **正式包可否公开发布**：**否**，需维护方使用离线生产私钥签名。
- **实机能否回退**：**待实机验证**；本机未安装 `cargo/rustc`（`1.98.0`），需在 WSL 环境运行 `cargo test -p rustsimhub-update` 与 `tools/test-signed-application-formats.py`，并在物理 `ufi003-v02` / `ufi001c` 上验收升级与回退。
