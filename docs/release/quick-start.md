# RustSimHub v1.235 快速上手

[下载 v1.235](https://github.com/Viper-Boss/RustSimHub/releases/tag/v1.235) · [兼容性](compatibility.md) · [安装与恢复详解](install-and-recover.md) · [返回首页](../../README.md)

**已安装 RustSimHub** 的设备可以直接用 USB 登录，已有账号可跳到[核对应用包](#核对应用包)。**仍是原厂系统** 的设备请先看[初装与恢复](#初装与恢复)。本版只提供签名应用更新包，不能用来刷入整机系统。

## 用 USB 打开控制台

1. 用能传输数据的 USB 线把棒子接到可信电脑，等电脑出现 USB 网卡。首次设置无需热点、NAS 或蜂窝数据。
2. 按交付记录打开控制台，通用地址为 `https://10.55.0.2:8443`。首次访问先核对设备证书，指纹不符就停止。已有管理员可直接登录。
3. 尚未设置管理员时，按登录页提示进入「USB 首次设置」。只在本机直连时使用 `http://10.55.0.2/`。若交付时提供临时设置码，可在 HTTPS 登录页选择「使用临时设置码」创建管理员。
4. 想用手机访问时，在「网络」选择 2.4 GHz Wi-Fi，试连并核对新地址能打开，再保存。回到「总览」分别检查 Wi-Fi 和 SIM 驻网。仅用 USB 管理可跳过这步。

## 核对应用包

以电路板完整印字为准。看不清板号时请先核对安装记录，不能凭外壳或芯片选包。

| 电路板印字 | 只下载对应的应用包 | 板型参数 |
| --- | --- | --- |
| UFI001C_MB_V01 | `rustsimhub-ufi001c-235.rshapp` | `ufi001c` |
| UFI003_MB_V02 | `rustsimhub-ufi003-v02-235.rshapp` | `ufi003-v02` |

从[发行页](https://github.com/Viper-Boss/RustSimHub/releases/tag/v1.235)下载对应的应用包、`SHA256SUMS.txt` 和 `rustsimhub-release.public`。再从当前仓库单独保存[验签工具](../../tools/release/rustsimhub_release.py)的原始文件。在这四个文件所在文件夹打开 PowerShell，运行以下命令。

```powershell
Get-FileHash -Algorithm SHA256 -Path .\SHA256SUMS.txt, .\rustsimhub-release.public, .\*.rshapp | Format-List Path, Hash
```

将应用包摘要与 `SHA256SUMS.txt` 中同名文件那一行比对，另外两个文件的摘要与下表比对。十六进制字母不区分大小写。

| 文件 | SHA-256 |
| --- | --- |
| `SHA256SUMS.txt` | `1fd6c8caa76ffc45ef2f2bfed1a1934769610e7c055483936721b806a504f0e7` |
| `rustsimhub-release.public` | `b4d95be3c5ec8d2ab862a92b9529729e29531218906b9065b289cf916e46369f` |

**先通过独立可信渠道核实公钥指纹**，例如与安装时单独留存的可信发布公钥比较。本页和发布附件来自同一仓库，不能单独确认发布者。任一项不符或无法确认公钥时请停止。

安装 Python 3.9 或更新版本。以下示例假定当前版本是 1.232。将 `232` 改为控制台显示的实际版本序号，例如 1.234 填 `234`。只运行对应板型的命令。v1.235 使用 `verify-app`，无需 `release.json`。

**UFI001C_MB_V01**

```powershell
python rustsimhub_release.py verify-app rustsimhub-ufi001c-235.rshapp --key rustsimhub-release.public --board ufi001c --current 232 --lang zh
```

**UFI003_MB_V02**

```powershell
python rustsimhub_release.py verify-app rustsimhub-ufi003-v02-235.rshapp --key rustsimhub-release.public --board ufi003-v02 --current 232 --lang zh
```

## 在设备上升级

1. 看到「固件包验签通过」后核对板型、版本序号 235 和公钥指纹。工具只检查本地文件，不写设备。先备份数据，确认没有通话并保持供电。已接入 NAS 时先核对并更新 NAS，再逐台升级棒子。
2. 用管理员登录「系统设置 → 管理固件更新 → 本地更新」，选择已验签的 `.rshapp`。本版只支持数据库版本 6，拒绝同版本或降级。检查空间预估及保留的回退版本，设备预检通过后再点「安装更新」。
3. 等待试运行和健康确认。刷新状态，确认当前版本为 1.235，再核对 SIM 驻网及原有服务。应用更新不改内核、引导、系统槽或常驻维护组件。[公开包升级与回退演练](../deliveries/console-theme-polish.md)覆盖 1.232 和 1.234，公开包实机在线升级仍待单独验收。

## 初装与恢复

初装会清除原系统。v1.235 没有 `.rshpack` 整机包。没有匹配板号、容量、引导和分区布局的安装材料及可用恢复入口时，请保留原系统。UFI003_MB_V02 暂无公开整机包，UFI001C_MB_V01 的原厂到首次启动全流程仍待验收。

使用 RustFlashKit 刷写前，先为**这台设备**完整备份 eMMC，另存原始 SHA-256，核对两次读取一致。按[备份与恢复说明](install-and-recover.md)用 `backup` 检查摘要和分区表，用 `recover` 查看可恢复的系统分区。不要整盘回写原厂备份，也不要写入基带、NV、校准或引导链。只找回短信、通话和设置可参阅[加密数据备份](../encrypted-identity-recovery.md#整机数据备份)。

## 遇到问题

| 现象 | 先做什么 |
| --- | --- |
| USB 页面打不开 | 检查数据线、USB 网卡和交付地址。首次设置页与日常控制台的协议、端口不同。证书不符时不要输入密码。 |
| 签名、板型或空间检查失败 | 停止安装，重新核对包名、公钥、当前版本和应用分区空间。不要改用其他板型或删除回退包。 |
| 升级失联或未确认 | 保持供电，等待自动回退后从 USB 重连，先刷新状态再决定是否重试。无法启动时按[对应板型的恢复限制](compatibility.md)处理。 |
| 有信号但不能通话 | 核对 SIM 驻网、运营商 VoLTE 开通情况和 IMS 注册。遇到发送或呼叫「结果不明」，先核对原记录，避免重复操作。 |

项目采用 [AGPL-3.0-only](../../LICENSE)。第三方来源见 [NOTICE.md](../../NOTICE.md)，发行页另附 `RustSimHub-open-source-notices.tar.gz`。更多约束见[已知限制](known-limitations.md)。
