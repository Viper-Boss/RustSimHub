# NKN-10 · 引擎交付与兼容组恢复

本次从 `3f1a413c442330ccc23aedb90fcace650b8f5988` 开始，按原离线范围核对引擎、Rust 适配和有限维护目标。沿用外部信任、签名应用清单、产品维护签名和原升级执行器。没有给设备增加新的管理入口。固定验收 81.5%。

## 构建和签名

- 使用 [前轮通过校验的输入](2026-12-29-next-nkn.md) 与本轮的受管拨号和指标代码。重跑 `tools/product-release/managed_stage.py` 的 prepare 和 notices。修改前在实际产品链复现 `license version changed`。之前修过独立通知生成器，产品构建入口仍按历史版本判断。
- 现在产品构建复用固定通知脚本的两个版本及许可证摘要。Go 模块与 go.mod 必须同时匹配 go.sum，禁止替换，模块集合和其他版本仍按原清单校验。复跑覆盖 17 个模块及 Go 运行库，未改变依赖批准状态。
- 使用 Go 1.27.3、linux/arm64、CGO_ENABLED=0、`-trimpath -mod=readonly -buildvcs=false -tags=nkn_sdk_candidate` 构建 nkn-root 和 nkn-sdk-engine。两份真实 ARM64 二进制以测试构建标记进入现有 Python 维护包编码器，Rust 用独立测试公钥验证。其余程序为合成 ELF。使用临时目录和测试密钥，无生产签名、版本分配、设备写入或真实服务。
- 产品组额外包含固定的 NKN 服务单元和按角色生成的 tmpfiles。分别更换两个程序和服务单元时打包被拒绝，无输出。验签后移除引擎时，已持有的证明和重新打开均被拒绝。回退测试使用两组不同的合成启动器、Root 程序和引擎，逐个确认新材料实际生效，再逐文件核对旧组恢复和业务数据保护。

## 复跑

```sh
python3 -B -m unittest discover -s tools/product-release -p test_release.py
RSH_TEST_NKN_ARM64_DIR="$ARM_PAIR" cargo test --locked --offline -p rustsimhub-update --all-features \
  --test product_materials_package --test product_materials_executor --test product_materials_rootio
```

`ARM_PAIR` 仅用于测试时提供上述两份同名文件，测试不会执行这些文件。省略时使用合成载荷。产品构建工具 20 项通过，执行器 12 项、打包 17 项、Root I/O 11 项通过。另用 `unshare -Urnm --propagation private --pid --fork --mount-proc` 创建独立 tmpfs，分别设置 2 MiB 可写目录和带原文件的只读绑定，执行 rootio 测试二进制 `--ignored dedicated_`，写满与只读两项均通过。执行器的 SIGKILL 子入口只由父试验调用。

实机启用、正式签发、兼容组实际部署及公网链路未验收。
