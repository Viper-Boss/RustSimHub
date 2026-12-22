# 内部系统树的板级集成

此层把已锁定Debian基础树、六个Rust生产程序、固定服务账户和UFI003板级文件组合到新的Linux目录，不能直接刷机。`tools/compose-system-tree.py`读取已提交overlay、核对基础锁/完整树及程序摘要，不运行传入程序，不修改基础输入、不访问设备、不生成boot/分区镜像。

```sh
sudo python3 tools/compose-system-tree.py \
  --base /private/verified-base-output \
  --artifacts /private/verified-arm64-programs \
  --out /private/new-system-tree
```

如需工厂系统树包含独立 NKN 活跃安装签到组件，在签名应用组合里附加 `--usage-checkin-artifacts`。该组件与签名应用使用同一份源归档，计时器由设备所有者同意后启用。见[签到组件构建与授权启用](../../tools/nkn-usage-checkin/README.md)。

实际可用状态以外部`SYSTEM-CANDIDATE.json`为准。失败保留`COMPOSITION.FAILED`；不复用、修补或自动删除失败目录。输出明确`flash_allowed=false`、`release_ready=false`、`recovery_verified=false`。可选`--signed-application`、`--release-public`和`--updater-artifacts`一起接入签名启动组；再以`--native-artifacts`指定同源Native构建才标记native_media_installed=true，核验源归档/程序摘要及真实签名。媒体仍需每设备显式配置，不从旧包推定；此树不是完整产品验收结果。

组合工具显式设置新建公开程序目录0755、公开来源元数据0644及私有版本目录0700，支持调用者使用umask077；既有基础目录权限保持，不能为解决服务执行失败而递归放开私有目录。新候选必须做实际非Root ARM运行与只读systemd依赖检查，不能仅凭组合/隐私审计通过就称服务可运行。

## 板级启动顺序

`rustsimhub-status-led.service`由独立Rust程序控制固定UFI003的红/绿/蓝三个sysfs通道，空capability且只开放这三个目录写入，不使用任意GPIO接口。`/etc/rustsimhub/status-led.conf`仅接受`auto`或`off`，须Root0644、单链接普通文件。系统组合时通过`--status-led-artifacts`显式提供同组成源码的ARM构建及摘要才启用服务；不能启用不存在的灯控程序。颜色、优先级、短租约、未读动画和GPIO亮度限制见[指示灯约定](../../docs/status-led.md)。Core/更新器事件接线和实机验收以HANDOFF最新记录为准，不把策略测试当成真实业务已接入，也不把sysfs读回当作肉眼混色确认。

`var-lib-rustsimhub.mount`按GPT标签NSHSTATE挂到`/var/lib/rustsimhub`，不格式化。只支持当前实测UFI003布局：mmcblk0p15、264159个512字节扇区、ext4/NSHSTATE、rw且不是根文件系统。检查失败时拒绝进入目录/固件准备，禁止向根文件系统临时目录悄悄降级。

`rustsimhub-firstboot`检查板型/挂载和固定Core986、Edge985、Media984、IPC987。挂载根目录收紧为root:root/0700，避免旧NAS服务UID在新发行版中被其他守护程序复用后访问旧文件；不更改旧文件内容及各自owner。只在`rustsimhub-v1`新命名空间创建私有Core/Edge/Media子目录。已有目录的链接、owner或mode不符直接拒绝，不递归chown/repair，不创建业务身份、设置code或认领窗口。

USB serial在独立root私有目录中生成并同步保存。重启或重建根系统继续使用原值；合法pending续用，损坏/链接/冲突拒绝，不自动重新生成。USB NCM从该serial派生稳定MAC，不再依赖会随rootfs重建变化的machine-id。USB输入先验证，有任何已有gadget都拒绝重配。开发VID/PID沿用原项目开发值，未解决正式产品分配。

固件加载从同一NSHSTATE内原`.private-firmware`验证自有bundle白名单/摘要，禁止任意路径、配置注入、不同既有固件覆盖和NV/校准分区写入；没有bundle时不假造硬件就绪。随后rmtfs/qrtr启动，仅允许两个已知offline remoteproc启动，running不重启、crashed拒绝强制处理。NetworkManager/ModemManager的drop-in按此顺序等待。

NetworkManager的system-connections目录单独绑定到持久分区中root:root/0700的networkmanager目录。首启只从不可变公开模板种入USB profile，原子pending发布并同步；已有合法私有文件保留原内容，包含NM正常补充的UUID/时间戳，不重新覆盖。Wi-Fi口令由NM写入其root私有目录，不进入通用镜像或Core文件。损坏pending和链接拒绝；现有普通蜂窝APN不自动导入。此持久化尚未通过新的完整系统实机启动，不能据此声称掉电或rootfs升级的配网保持已验收。

新树保留空持久挂载点，不打入任何身份、业务库、网络密码、维护公钥、SSH host keys、设置码或厂商固件。原NSHSTATE的数据不由组合器复制到镜像。现有板在换系统前仍必须完成当前恢复门禁；旧系统回退时还要核对挂载根目录owner（原旧系统firstboot会重新设置旧服务owner），不能把rootfs回刷等同于持久数据状态已回退。

来源与原始SHA见`reuse-provenance.json`及顶层NOTICE，复用部分为AGPL-3.0-only。新增目录/标识准备和树组合工具同为AGPL-3.0-only。内核、Debian包和厂商固件不因此重新许可。

SSH维护层新增独立持久主机密钥准备和公钥认证配置；首启只创建空ssh-access，安装器显式提供维护公钥，缺失时SSH拒绝启动。完整pending目录可续用，损坏或冲突拒绝，保留主机身份。可信初始化/Root私有交付及候选namespace中的合成SSH登录/撤销已通过；真实NSHSTATE安装、实际维护钥匙交付与新系统维护登录尚未验收，见docs/persistent-ssh-maintenance.md。原724fc09候选树不原地修改，最新组合以HANDOFF.md为准。

本机隔离测试：`sudo python3 -m unittest discover -s tools/system -p 'test_*.py'`。固件/radio测试复用真实脚本并仅替换固定设备路径；目录准备测试只用一次性目录/合成旧数据，测试挂载守卫失败不写、旧文件内容/owner保持、稳定serial及pending续用、链接/错误owner拒绝。不能代替真实启动、USB链路或恢复验收。

当前共44项隔离测试，含严格umask下服务UID真实执行、既有私有目录保持/链接拒绝、归档守卫、SSH材料、可信初装及应用恢复失败路径。已组合树的程序运行可用`tools/test-base-runtime.py --system-tree --base .../rootfs --artifacts ... --report /private/new-result.json`验证：执行factory的实际安装路径，核对Root0555/摘要/来源，并确认树前后未变。该检查不启动服务组。正式Core/Media/Edge签名组实机硬退出回退证据见docs/VALIDATION-MEDIA-STARTUP-P6K.md；仍未完成板级独立开机。
# 2026-11-07 通用刷机包首启

`rustsimhub-firmware-extract`和`rustsimhub-generic-install`只有在NSHSTATE存在固定请求标记时才运行，已有设备不受影响。前者只读提取设备自己的固件，后者用设备自己的值调用现有可信初装。尚未在真机启动，见[通用刷机包](../../docs/generic-flash-pack.md)。

# 2026-10-23 联通语音可选启动适配

Root网络组件内的Rust有限QMI代理工具、`rustsimhub-carrier-voice.service`和
`rustsimhub-rmtfs-profile`补齐旧系统的两个启动入口，见
[P4C](../../docs/VALIDATION-CARRIER-STARTUP-P4C.md)。默认不带启用标记或私有profile；
启用须先核对本机备份、板型、摘要和无活动呼叫。只读shadow与本次上电语音偏好
不等同于修改硬件NV；尚未完成的冷启动和语音验收不能记为通过。

## UFI003 电信 VoLTE 可选启动适配

设备维护人员可以为已完成本机验证的 UFI003 启用电信只读副本。通用镜像默认从原分区只读启动，设备专属副本由本机维护流程提供。

- 本机文件存放在 `/var/lib/rustsimhub/.private-modem/ct-volte`。副本应来自同一台设备，包含 `modem_fs1`、`modem_fs2`、`modem_fsc`、`modem_fsg` 和仅列出这四个文件的 `SHA256SUMS`。
- `device-cid.sha256` 保存当前设备 `/sys/class/block/mmcblk0/device/cid` 文件的 SHA-256 摘要，格式为 64 个小写十六进制字符加换行。私有目录为 root:root 0700，副本文件、摘要与启用标记为 root:root 0600，文件须为单链接普通文件。
- 启用标记为 `/var/lib/rustsimhub/rustsimhub-v1/system/telecom-volte.enabled`，内容为 `RustSimHub.Ufi003.Telecom.VoLTE.v1`。完成布置后先执行 `/usr/local/libexec/rustsimhub-rmtfs-profile --check`。与联通标记冲突或校验失败时，开机使用原分区只读路径，检查命令返回失败。停用电信标记后，于下一次启动使用原路径。
- 此模式沿用本机语音偏好，普通蜂窝上网仍由独立的上网配置控制。已有本机 systemd 启动覆盖时，迁移须先验副本、留存原启动配置，再于空闲窗口验证重启。

实机与源码的验收范围见[电信语音和短信恢复](../../docs/deliveries/2026-12-22-telecom-volte.md)。
