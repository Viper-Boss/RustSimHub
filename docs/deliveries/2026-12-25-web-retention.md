# 网页升级与版本保留

基线 `8805567b5867004bb020afb428ba399515782672`。固定里程碑沿用 81.5%。

## 设备所有者

在经典或新版网页的「自动更新设置」中打开「自动下载新版本」。可再勾选「下一次自动安装」。网页保持在前台且本次登录有效时，设备经 Wi-Fi 下载并验签后，网页只提交一次安装。更换版本目标、修改设置、刷新或退出会取消预约。等待期间可取消勾选。安装已提交后由设备接管，关页不能取消已提交的请求。未预约时继续手动确认。不要在通话中进行升级。

设备每次确认新应用后保留当前版本及最近两版已确认应用。历史不足两版时按实际数量展示。后台仅回收账本已列出、通过校验且无引用的旧应用。未列入清单的目录、待确认版本和回退槽不参与自动清理。手动删除回退副本会减少可用数量。

## 接入条件

同一业务格式下，受管转发与热点配网两种启动方式均可使用网页更新。两端升级需要同时安装匹配的 Core、Edge 和 Root 更新器。请保留原有转发或热点配置。不要把热点服务装到仅转发设备上。

在受控维护时段，从同一份已核实源码的 `firmware/system/update-health` 部署下列文件，属主 root，权限 0644。遇到同名不同内容先停止。

| 源文件 | 安装位置 |
|---|---|
| tmpfiles.conf | /etc/tmpfiles.d/rustsimhub-update-health.conf |
| web-update-tmpfiles.conf | /etc/tmpfiles.d/rustsimhub-web-update.conf |
| 56-web-update-health.conf | /etc/systemd/system/rustsimhub-core.service.d/56-web-update-health.conf |
| rustsimhub-web-update.service | /etc/systemd/system/rustsimhub-web-update.service |
| rustsimhub-web-update.timer | /etc/systemd/system/rustsimhub-web-update.timer |

确认应用分区已正确挂载且没有待处理请求，再用 systemd-tmpfiles 创建两份配置定义的目录，重载 systemd，在空闲时启动新版应用。用 `rustsimhub-update check-web-health` 验证运行态，成功后启用网页更新定时器并核对第一次服务的退出码及保留清单。若失败，先停止定时器并还原本次新增配置，保留回执和业务数据。不要同时启用旧的 55 配置。

### 独立应用分区

启用定时器前，用 `stat -c '%d %n' /opt/rustsimhub/{versions,web-update,web-update/inbox,web-update/backup}` 比较设备号。四项必须相同。若版本目录位于独立分区，而上传目录仍在根分区，更新器会拒绝处理。请保留这项保护。

以下为使用独立应用分区设备的挂载示例。先用 `mountpoint` 核实应用分区已挂载，检查版本目录和实际选中版本。确认没有升级请求、候选版本或未处理的回执。目标目录若非空，不要直接覆盖或遮蔽。仅在原目录为空或只有空的 inbox 和 backup 子目录时继续。

在应用分区创建 `web-upload-spool`，属主 root，权限 0755。创建其子目录 `inbox`（986:986，0700）和 `backup`（root，0700）。用 `unit=$(systemd-escape --path --suffix=mount /opt/rustsimhub/web-update)` 取得单元名，以下内容存入 `/etc/systemd/system/` 下的同名单元，属主 root，权限 0644。

```ini
[Unit]
Description=RustSimHub signed web update spool on the application partition
RequiresMountsFor=/var/lib/rustsimhub/rustsimhub-v1/system/app
Before=rustsimhub-core.service rustsimhub-web-update.service

[Mount]
What=/var/lib/rustsimhub/rustsimhub-v1/system/app/web-upload-spool
Where=/opt/rustsimhub/web-update
Type=none
Options=bind

[Install]
WantedBy=local-fs.target
```

执行 `systemctl daemon-reload`，再用 `systemctl enable --now "$unit"` 启用上一步取得的挂载单元。复核源和目标的设备号及 inode 相同。Core 的挂载命名空间在启动时创建，因此必须在这个挂载生效后启动新版 Core。原来已满足同分区条件的设备无需新增挂载。

升级后核对 `check-web-health`、定时器的 active/enabled 状态、服务最近一次结果及应用分区余量。检查 `system/web-update/backups.json` 中的版本与运行版本和回退清单相符，并核对 `cleanup.json`。早期版本若出现在 unlisted 中，需所有者单独核实并清理。禁止按目录日期或名称直接删除。

## 验证

2026-12-26 实机记录。两种板型均通过签名安装从 225 升级至 226，核对了系统更新器、网页资源、运行程序与保留的 225、224 两份回退包。受管转发设备与热点设备均通过 `rustsimhub-update check-web-health`。在独立应用分区上复现上传目录跨分区时的拒绝，按上文配置后，原生维护服务可生成清单并回收允许清理的旧应用。历史包的一次性迁移只纳入已核验签名、同板型、早于最旧回退且没有活动引用的应用。常规自动清理仍限于系统登记的可回收范围。

在并发诊断时观察到维护服务单次 Busy，下一轮定时执行自行成功。一次额外的健康基线检查返回 Core Integrity，随后三个独立样本通过。遇到此类拒绝应保留原状态、排查业务是否就绪并复检，禁止跳过完整性校验或盲目重发安装。

本次由维护端安装匹配的应用和系统更新器。网页预约安装已通过自动化测试。后续需用更高版本的正式更新源实测完整的下载、提交和试运行过程。

开发验证覆盖转发模式、完整热点模式、混合配置拒绝、回退槽保护、连续六次确认与重复清理，以及网页会话切换、断网与并发轮询。可运行 cargo test --locked --all-features -p rustsimhub-update -p rustsimhub-core --lib --bins 和 tools 下的 test-web-auto-update.mjs、test-web-update-package.mjs。测试不代表已完成真实断电恢复或跨版本在线发布验收。
