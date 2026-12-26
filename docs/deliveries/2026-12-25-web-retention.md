# 网页升级与版本保留

基线 `8805567b5867004bb020afb428ba399515782672`。固定里程碑沿用 81.5%。

## 设备所有者

在经典或新版网页的「自动更新设置」中打开「自动下载新版本」。可再勾选「下一次自动安装」。网页保持在前台且本次登录有效时，设备经 Wi-Fi 下载并验签后，网页只提交一次安装。更换版本目标、修改设置、刷新或退出会取消预约。等待期间可取消勾选。安装已提交后由设备接管，关页不能取消已提交的请求。未预约时继续手动确认。不要在通话中进行升级。

设备每次确认新应用后保留当前版本及最近两版已确认应用。历史不足两版时按实际数量展示。后台仅回收账本已列出、通过校验且无引用的旧应用。未列入清单的目录、待确认版本和回退槽不参与自动清理。手动删除回退副本会减少可用数量。

## 接入条件

同一业务格式下，受管转发与热点配网两种启动方式均可使用网页更新。两端升级需要同时安装匹配的 Core、Edge 和 Root 更新器。请保留原有转发或热点配置。不要把热点服务装到仅转发设备上。

**独立 RSH_APPS 分区的 A/B 设备先完成下节的挂载准备和核验，再安装下列配置。**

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

仅适用于已有独立 RSH_APPS 的 A/B 系统。普通同分区安装不需要增加挂载。先核实当前应用、备份、回退槽及维护窗口。确认无通话、候选版本、待处理请求或未处理回执，网页更新服务和定时器已停止。若已有定制的启动前检查，保留原文件并只运行最后的 `--check`，异常时停止安装。

使用已核实源码的 `firmware/system/update-health` 目录，在受信任的 root 目录中保留脚本和三份模板。先安装依赖再启用挂载。每步失败立即停止，保留原有数据，切勿单独复制挂载单元。

```sh
set -eu
unit=$(systemd-escape --path --suffix=mount /opt/rustsimhub/web-update)
sh ./install-boot-order.sh --apply
systemctl enable --now "$unit"
sh ./install-boot-order.sh --check
```

脚本核对当前分区、版本绑定、上传目录和 systemd 依赖。当前安装程序同时安装[开关机串口状态输出设置](headless-reboot.md)，检查模式要求有效的 ShowStatus=no。遇到内容冲突不会替换旧文件。安装阶段验证失败会撤销本次新增的单元文件。启用挂载是独立步骤，若启用或核验失败，勿继续部署服务或定时器。先对照维护前的备份核查挂载和启用状态。Core 的挂载命名空间在启动时创建，需在挂载生效后启动新版 Core。

### A/B 镜像与启动回归

`tools/compose-system-tree.py` 将两份依赖写入 A/B 根文件系统。共享存储在 local-fs.target 之前运行。网页上传挂载显式依赖该服务成功完成，未选择网页升级的系统不自动启用该挂载。构建时核对依赖内容、权限和类型，`verify_ab_flash_inputs.py` 要求两个槽的镜像报告均通过检查。旧报告需从核实过的源码重新构建。

早期安装可能在配置分区中的应用挂载点下留下空目录。挂载前只对已确认的 RSH_APPS 布局处理已知空占位目录，先核实整个目录树的类型、权限和属主，再逐项使用 rmdir。发现文件、未知目录、链接或子挂载就停止，保留数据供人工核对。

Linux 隔离验证使用以下命令。在可供测试低权限用户遍历的临时目录运行。

```sh
set -eu
work=$(mktemp -d)
cc -O2 -Wall -Wextra -Werror native/ab-boot-control/select.c -o "$work/ab-select"
sudo env TMPDIR=/var/tmp RSH_AB_SELECTOR_COMMAND="$work/ab-select" python3 -m unittest discover -s tools/system -p 'test_*.py'
```

系统测试 267 项通过，含真实 systemd 事务检查、两份临时 ext4 文件系统读回、模拟安装失败回滚、空占位目录与已有文件保护。尚未进行完整生产镜像刷写、断电恢复和双槽实机回读。未签发正式包，固定里程碑仍为 81.5%。

升级后核对 `check-web-health`、定时器的 active/enabled 状态、服务最近一次结果及应用分区余量。检查 `system/web-update/backups.json` 中的版本与运行版本和回退清单相符，并核对 `cleanup.json`。早期版本若出现在 unlisted 中，需所有者单独核实并清理。禁止按目录日期或名称直接删除。

## 验证

2026-12-26 实机记录。两种板型均通过签名安装从 225 升级至 226，核对了系统更新器、网页资源、运行程序与保留的 225、224 两份回退包。受管转发设备与热点设备均通过 `rustsimhub-update check-web-health`。在独立应用分区上复现上传目录跨分区时的拒绝，按上文配置后，原生维护服务可生成清单并回收允许清理的旧应用。历史包的一次性迁移只纳入已核验签名、同板型、早于最旧回退且没有活动引用的应用。常规自动清理仍限于系统登记的可回收范围。

在并发诊断时观察到维护服务单次 Busy，下一轮定时执行自行成功。一次额外的健康基线检查返回 Core Integrity，随后三个独立样本通过。遇到此类拒绝应保留原状态、排查业务是否就绪并复检，禁止跳过完整性校验或盲目重发安装。

本次由维护端安装匹配的应用和系统更新器。网页预约安装已通过自动化测试。后续需用更高版本的正式更新源实测完整的下载、提交和试运行过程。

开发验证覆盖转发模式、完整热点模式、混合配置拒绝、回退槽保护、连续六次确认与重复清理，以及网页会话切换、断网与并发轮询。可运行 cargo test --locked --all-features -p rustsimhub-update -p rustsimhub-core --lib --bins 和 tools 下的 test-web-auto-update.mjs、test-web-update-package.mjs。测试不代表已完成真实断电恢复或跨版本在线发布验收。
