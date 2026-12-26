# 设备配置快照与分项恢复

基线 `7604482384c1d0a6af141ca6e779596acb3e1e47`。固定里程碑 81.5%。适用于已配置所有者、使用新版 Root 更新器的设备。工作仅涉及配置文件、管理命令和转发确认界面。

## 什么时候备份

通过网页提交的签名应用在验证基线和候选包、取得业务库和转发库停写锁后，先保存配置快照，再执行原有 SQLite 备份和安装。离线系统补丁在写入前也调用配置快照。快照失败时停止本次安装。只有新版更新器提供此能力，普通应用更新无法替换旧 Root 工具。

文件保存在本机应用分区 `/var/lib/rustsimhub/rustsimhub-v1/system/app/config-snapshots`。目录权限为 0700，文件为 0600，Root 独占。快照含可能带 Wi-Fi 密码的 NetworkManager 配置和转发匹配条件，**未额外加密，禁止上传或放进诊断包**。文件校验用于发现损坏。设备、板型、数据库代次或所有者变更后拒绝使用旧快照。

仅保留最近一次保存的 `current` 和一次恢复前的 `before-restore`。与应用程序回退槽、数据库备份分开管理。单个配置文件替换采用同步写入和同目录原子重命名。不会恢复或回放短信、电话、录音、转发任务或数据库。

## 维护命令

取得设备所有者授权，确认无通话和安装任务、有本地恢复入口后，进入受控维护时段。先停用更新定时器并停止 Core 及相关写入方。网络文件恢复需使用本机维护入口并暂停 NetworkManager，避免远程断联和并发写入。未取得停写锁时工具拒绝操作。以下每行是可独立选择的操作，勿整段执行。

| 参数 | 用途 |
|---|---|
| `config-snapshot status` | 只核验最近快照，显示时间、配置索引与内容摘要前缀、配对数量和规则数量。无地址、账号或口令 |
| `config-snapshot save` | 手动保存当前状态，替换上次快照。计划恢复时不要先执行此项 |
| `config-snapshot restore system` | 仅恢复自动更新、测试通道及对等下载偏好 |
| `config-snapshot restore network 1` | 恢复索引 1 的现有网络配置，要求文件名和连接 UUID 一致。保留 USB 救援配置，不重建已删除的网络 |
| `config-snapshot restore airsim` 或 `config-snapshot restore nas` | 只恢复已有相同配对组的音频采样率，不改开关、确认游标或凭据 |
| `config-snapshot restore forwarding` | 仅准备待确认的转发规则。启动后由所有者在转发页面关闭总开关，点击“恢复备份规则”并核对。通道、凭据或所有者已变时拒绝恢复，恢复后仍需手动启用 |
| `config-snapshot undo-status` | 查看恢复前的快照 |
| `config-snapshot undo system` | 使用恢复前快照恢复系统偏好。其他组与 restore 使用相同参数，同样遵守确认要求 |

在设备上用 `/usr/libexec/rustsimhub/rustsimhub-update` 加表中参数调用。恢复前确认目标组，单项完成后重新启动原服务并核对联网和业务。没有通用路径、任意命令或无鉴权的远程恢复入口。撤销的授权、已删除的通道、设备私钥、PIN、证书、API 口令和客户端配对密钥均不能通过此机制重新生效。变更设备或配对后须重新授权。

## 验证与限制

隔离验证命令如下。

```sh
cargo test --locked --all-features -p rustsimhub-update -p rustsimhub-forwarder -p rustsimhub-core --lib --bins snapshot
node tools/test-web-forwarding.mjs
```

已验证快照权限、完整性、跨所有者拒绝、网络配置替换保护、配对密钥不回写、转发凭据不随规则导出和网页取消操作。硬件升级、断电、网络重连及实际设备的选择性恢复仍待授权验收。
