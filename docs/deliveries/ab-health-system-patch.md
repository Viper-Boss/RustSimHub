# A/B 试启动与已安装系统的签名补丁

基线 `7604482384c1d0a6af141ca6e779596acb3e1e47`。固定里程碑保持 81.5%。此处的固件槽是 Linux 根文件系统 A 和 B，和网页保留的三个应用版本独立。

## 试启动何时确认

- initramfs 中原有的选择器在交出候选槽之前消耗一次尝试机会。试启动最多两次。次数用尽后，下一次选择已确认的旧槽，撤销失败槽的可选标记。
- 将检查定时器挂到早期启动事务。即使共享存储未就绪，试启动也能在进入 systemd 后获得检查机会。默认在启动约 30 秒后开始。30 秒是计时器起点，极早期内核挂起仍需独立恢复条件。
- 核对实际根分区、槽名、启动代次和状态。确认共享存储、应用组、Core、Edge、状态分区和本地身份探测正常。已启用上传绑定时额外检查绑定源与目标。连续两次通过才确认该代次。
- 单个服务查询和探测有明确超时。最多采样 24 次，按开机单调时间限制窗口。启动服务超时会由 systemd 的停止后回调复核。仅当前试启动代次仍有效时才申请正常重启，稳定槽、过期记录、普通手动停止均不会触发该回调重启。没有强制重启、断电或写原始基带的操作。
- 查看 `/run/rustsimhub-ab-result`，三列依次为槽、代次、状态。稳定槽为 stable，候选检查中为 trial，确认后为 confirmed。失败状态包括 unhealthy、timeout、confirmation_failed 和 rejected。上一次启动的原因可在 `journalctl -b -1 -u rustsimhub-ab-health.service` 查询，依赖设备保留日志。

## 维护端受限补丁

旧版网页应用包不包含根文件系统服务。此处由本地 Root 在维护窗口运行，命令不从网页或 NAS 接受任意路径或脚本。旧设备缺少该命令时，先在可信维护机上从同一已审核提交构建对应板型更新器，独立核实可执行文件来源、签名和摘要，再以独立临时程序运行。不要将补丁自带的文件充当验签工具，不覆盖当前更新器。

在维护机上使用对应板型构建的 `rustsimhub-update`，UFI001C 启用 `ufi001c-release`，UFI003 V02 使用默认板型。以下命令需要 Root。生产签名在维护方离线环境完成，密钥不下发到设备。补丁版本为独立、严格递增的正整数。

```sh
rustsimhub-update make-system-patch "$SEED_FILE" "$PATCH_EPOCH" "$NEW_OUTPUT"
```

补丁含格式、独立签名域、板型、版本、固定目标的内容及权限和 Ed25519 签名。设备只认可已安装的 `/usr/share/rustsimhub/release.public`，验签之后还要逐字节匹配同一版本更新器内置的模板。支持范围限于 A/B 健康检查、存储启动依赖、历史空目录保护、设备健康采样、关机观测和[串口状态输出保护](headless-reboot.md)。更新器会校验完整模板集合。维护时使用与新补丁同一提交构建的更新器，旧更新器不会接受新增模板。拒绝未审核的同名文件、未知旧版、符号链接跳转和权限异常。已存在的附加启动前保护保持原样。

1. 确认系统已稳定启动，备份可读、维护窗口和现场恢复条件可用。须先确认没有通话、待发业务或正在进行的更新。
2. 将已签名补丁单独放在设备的 `/run/rustsimhub-system.rshpatch`，Root 属主，权限 0600，仅一个硬链接。运行下面的检查命令。
3. 暂停自动升级，按现有维护流程停写应用，保持 A/B 存储服务正常。执行应用命令。配置快照失败会中止操作。

```sh
rustsimhub-update inspect-system-patch
rustsimhub-update apply-system-patch
```

4. 检查输出的板型、版本和实际变更项数量。命令只更新运行中的根文件系统，重新加载并核验依赖。不会自动重启或启动应用。按原维护流程恢复业务。下次经批准重启后验收挂载、健康报告、通话和转发。

版本下限按根槽保存在 `/etc/systemd/system/.rustsimhub-patch-epoch`。普通失败按倒序恢复改动前的文件。断电时可能已替换部分文件，此时需在现场核对并用原签名包续装，不能宣称多文件断电原子性。版本记录已提交后禁止重放。不会写入备用槽、启动选择记录、GPT、原始基带或校准分区。完整生产镜像更换、不同旧版迁移和断电恢复都需要后续实机验收。

## 隔离验证

```sh
work=$(mktemp -d)
cc -O2 -Wall -Wextra -Werror native/ab-boot-control/select.c -o "$work/select"
sudo env RSH_AB_SELECTOR_COMMAND="$work/select" python3 -m unittest discover -s tools/system -p test_ab_runtime.py
cargo test --locked -p rustsimhub-update --bin rustsimhub-update system_patch
cargo test --locked -p rustsimhub-update --bin rustsimhub-update --features ufi001c-release system_patch
```

普通文件中的 8 MiB 模拟账本和真实 C 选择器联验，覆盖两次健康失败后回到旧槽并保持稳定、错误根分区、陈旧代次、超时回调和上传绑定异常。补丁使用离线测试密钥及临时目录，覆盖非法路径、签名、错误板型、版本重放、模板不符、文件冲突、回读和加载失败恢复。未签发生产包，未操作实机。
