# 安装、升级与恢复

[v1.235 快速上手](quick-start.md)　·　[English](install-and-recover.en.md)　·　[兼容性与恢复方式](compatibility.md)　·　[已知限制](known-limitations.md)　·　[仓库首页](../../README.md)

**[v1.235 已发布](https://github.com/Viper-Boss/RustSimHub/releases/tag/v1.235)**，提供两种板型的签名应用包、验证公钥和 `SHA256SUMS.txt`。本版用于已安装 RustSimHub 的设备，没有初装整机包、`release.json` 或 `release.sig`。请先按[快速上手](quick-start.md)核对摘要和独立可信的公钥指纹，再用 `verify-app` 验签。

`rustsimhub_release.py` 只检查本地文件，不连接 USB，不联网，也不写入设备。应用升级在设备网页完成。初装和恢复另需匹配的材料及 RustFlashKit。

> 下文的 `verify`、`boards`、`install` 和 `upgrade` 仅适用于附有签名清单的发行目录。v1.235 不适用这四条命令。`backup` 和 `recover` 可独立检查自己的整机备份。

## 准备

1. 安装 Python 3.9 或更新版本，无需其他组件。Windows 上可用 `python` 代替下面的 `python3`。
2. 从当前仓库下载 [`tools/release/rustsimhub_release.py`](../../tools/release/rustsimhub_release.py) 的原始文件，在脚本所在文件夹打开终端。
3. v1.235 的应用包和公钥放在脚本旁。只有使用签名清单模式时，才将全套发行文件、`release.json` 和 `release.sig` 单独放入 `downloads` 子目录。
4. 从独立可信渠道确认公钥。单靠发行附件中的公钥和摘要无法确认发布者。

示例里的 `RELEASE_KEY` 是公钥文件或 64 位十六进制公钥，`BACKUP_SHA256` 是备份完成时记下的摘要。

板号以电路板上的印字为准，不能凭芯片、外壳或基带标签判断。

| `--pcb`，电路板印字 | `--board` |
| --- | --- |
| UFI003_MB_V02 | `ufi003-v02` |
| UFI001C_MB_V01 | `ufi001c` |

加 `--lang zh` 只显示中文，加 `--json` 输出机器可读结果。退出码 0 表示通过，2 表示拒绝。

## 验证 v1.235 签名应用包

只运行与本机板号匹配的一行。将 `232` 换成设备实际版本序号，例如 1.234 填 `234`。

```sh
python3 rustsimhub_release.py verify-app rustsimhub-ufi001c-235.rshapp --key rustsimhub-release.public --board ufi001c --current 232
python3 rustsimhub_release.py verify-app rustsimhub-ufi003-v02-235.rshapp --key rustsimhub-release.public --board ufi003-v02 --current 232
```

验签通过后再到设备网页「固件更新 → 本地更新」检查数据库版本 6、可用空间及回退版本。保持供电，等待健康确认。无需再执行下方签名清单命令。

## 核对发行文件（仅签名清单模式）

```sh
python3 rustsimhub_release.py verify downloads --key RELEASE_KEY
```

依次核对清单签名、每个文件的大小和 SHA-256、应用包内部签名与板型。目录里有清单以外的文件时也会拒绝。`.rshpack` 整机包自身的签名由 RustFlashKit 导入时再次核对。

## 查看兼容与恢复清单（仅签名清单模式）

```sh
python3 rustsimhub_release.py boards downloads --key RELEASE_KEY
```

列出每种板型、容量和硬件版本的实测状态，以及可用的恢复方式。内容随发行签名，与[兼容性与恢复方式](compatibility.md)一致。

## 初次安装

初装会清除原系统。**先完整备份 eMMC，确认备份可读，再动手。**

```sh
python3 rustsimhub_release.py backup backup.img --sha256 BACKUP_SHA256 --storage 4
```

这一步完整读一遍备份，核对摘要、两份分区表，以及基带、NV、校准和引导分区是否都在。仅在发行目录含有签名清单及匹配的整机包时，才继续检查安装条件。

```sh
python3 rustsimhub_release.py install downloads --key RELEASE_KEY --board ufi001c --pcb UFI001C_MB_V01 --storage 4 --backup backup.img --backup-sha256 BACKUP_SHA256
```

通过后会列出步骤，以及这块板子的恢复方式和已知限制。板号不在兼容清单里、没有适用的整机包、备份容量不符，或备份显示已经装过 A/B 系统，都会停止。

## 升级已装好的设备（仅签名清单模式）

```sh
python3 rustsimhub_release.py upgrade downloads --key RELEASE_KEY --board ufi001c --storage 4 --current 206
```

`--current` 填网页“固件更新”里显示的当前版本。通过后在网页选择对应的 `.rshapp` 安装。设备会再次验签，未通过健康检查时自动恢复原版本。

## 恢复

```sh
python3 rustsimhub_release.py recover backup.img --sha256 BACKUP_SHA256
```

按影响从小到大处理：

1. **应用升级失败**　等待设备自动恢复原版本，不需要刷机。
2. **A/B 系统还能启动**　由设备本地 Root 切换到备用系统。
3. **无法启动**　用同一根棒子的整机备份恢复系统分区。

工具会先识别备份里的系统，再给出对应步骤。原厂系统的备份不能直接写回已安装的棒子，目前也没有恢复原厂系统的步骤，但请一直保留它。

工具会列出可恢复的系统分区及其起始扇区、扇区数和 SHA-256，供写后回读核对。基带、NV、校准和引导链列在“不得写入”中，恢复时保持设备上的现有内容。

只想找回短信、通话记录和配置时，用加密备份即可，见[加密备份与恢复](../encrypted-identity-recovery.md)。

## 被拒绝时怎么办

| 提示 | 处理 |
| --- | --- |
| 签名与公钥不符 | 停止安装。重新从官方发布页下载，并从另一渠道核对公钥 |
| 文件与签名清单不一致 | 重新下载该文件，仍不一致就不要使用 |
| 板号不在兼容清单里 | 不要安装。相近的板号或版本也可能使用不同的引导和分区 |
| 没有适用的文件 | 不要改用其他板型或容量的文件 |
| 备份摘要不一致、备份不完整 | 重新做一次完整备份，通过后再继续 |
| 已是 A/B 系统 | 改用升级，避免清空数据 |
| 版本不高于当前版本 | 设备不接受降级，换用更新的发行 |

## 维护者：制作发行

在 Linux 上准备好发行目录后运行。私钥文件须为 0600，只通过管道交给 OpenSSL，不会复制到发行目录。

```sh
python3 tools/release/make_release.py sign downloads --version 207 --channel preview --source-commit FULL_COMMIT --seed PRIVATE_SEED --asset rustsimhub-ufi001c-207.rshapp:application:ufi001c:4 --asset system.rshpack:system:ufi001c:4
```

工具写出 `release.json` 和 `release.sig`，随后按用户的方式重新核对一遍，不通过就撤回这两个文件。它不会上传、打标签或发布。

[`boards.json`](../../tools/release/boards.json) 里没有实机证据的板型和容量，不能签入安装文件。[`limits.json`](../../tools/release/limits.json) 里还有阻止正式发行的条目时，`--channel stable` 会被拒绝。某一项有了实机证据后再修改对应条目，并运行 `make_release.py pages` 更新两个清单页面。
