# REL-05 · 从下载到验签、升级与恢复

2026-12-29。验签程序版本 `c08368444cddf7e5d07642a2eef75597477dcecf`，下载对象为已发布的 [v1.235](https://github.com/Viper-Boss/RustSimHub/releases/tag/v1.235)，本次没有发行新固件。

[中文快速上手](../release/quick-start.md)从 USB 管理入口开始，列出两种板型的选包、校验与升级步骤，区分整机刷写、回退和恢复。补齐中英文详解的独立包路径。原有包含 release.json 的整套发行验证仍按原流程执行。

## 下载回读

```sh
gh release download v1.235 --repo Viper-Boss/RustSimHub --dir release235
cd release235
sha256sum -c SHA256SUMS.txt
sha256sum SHA256SUMS.txt rustsimhub-release.public
```

八个附件到齐，清单所列七个文件均通过。清单 SHA-256 为 `1fd6c8caa76ffc45ef2f2bfed1a1934769610e7c055483936721b806a504f0e7`。应另从可信交付记录核对公钥，下载目录内的文件相互一致只能证明自洽。

| 目标 | 固件包 SHA-256 | 验证结果 |
| --- | --- | --- |
| ufi001c | `02d97b701a7e8a16cbdffea25302e503647c75730cea8fc4925ad33c44af68b4` | 235，六个载荷通过 |
| ufi003-v02 | `6a24bbec9e8e7bc49a019e763923e2ad0de50755eb98a8661bda8047199a61d6` | 235，六个载荷通过 |

依照快速上手执行两次 `verify-app`，当前序号 232 时均通过。交叉选择另一板型、当前序号改为 235 时均拒绝。Windows 下另核对四页的 88 个相对链接和锚点、双语指南各 8 个命令及三页共 6 次验签示例。

## 与设备更新器对照

```sh
cargo build -p rustsimhub-update --locked --offline
unshare --user --map-root-user --net env RSH_TEST_UPDATER="${CARGO_TARGET_DIR:-target}/debug/rustsimhub-update" python3 -B tools/release/test_release.py
```

更新器要求 UID 0，普通用户直接调用会拒绝。在隔离用户和网络命名空间运行后，27 项通过，含真实 Rust 更新器与 Python 工具对同一合成测试包的判断。覆盖截断、附加内容、篡改、错公钥、错误板型、数据库范围倒置及无效序号。合成签名只使用测试临时目录内的随机密钥。

未在设备上安装，不能据此确认设备本地信任、数据库兼容性、空闲空间、正常重启或恢复。既有的整机材料核对及真实升级验收仍按独立任务处理。
