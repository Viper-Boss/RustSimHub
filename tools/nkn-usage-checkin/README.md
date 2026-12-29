# NKN 活跃安装签到

本服务按 [NKNGuard 的订阅续期方式](https://github.com/Viper-Boss/nknguard/blob/c32952d7586676fec10f71a30b22969cb24881f3/docs/USAGE_STATS.md) 为 RustSimHub 统计活跃安装。窗口和主题遵循 [RustSimHub 统计协议](../../docs/usage-stats/PROTOCOL.md)。控制台通过 NKN 的公开查询显示已经确认的订阅数量。

维护人员在设备上明确启用计时器后，系统会生成一个独立的随机统计签名密钥。每个窗口的订阅约每天续期一次，手续费固定为零。订阅公开统计公钥、主题和过期高度。服务不发送 SIM、短信、设备序列号或远程连接凭据。DNS、HTTPS 查询和提交固定走 wlan0。关闭服务后已有的订阅随区块自然到期。

每次启动都先用当前统计公钥、窗口和交易序号核对未决摘要。不匹配时保留原记录并报告 `unknown`，不向任何节点查询或重发。旧版尚无摘要的初始记录继续按原窗口恢复。节点查询交易时，只有明确的 `UNKNOWN_TRANSACTION` 才进入原交易的后续核对。内部错误、超时和响应不符均不会消耗重试次数。

## 查看结果

维护人员可用 Root 读取 `/var/lib/private/rustsimhub-usage-checkin/state.json`。`result` 是当前结果，`since` 是进入该结果的时间。结果变化时也会写入 `journalctl -u rustsimhub-usage-checkin.service`。

| `result` | 含义 |
| --- | --- |
| `node_unavailable` | 节点不可达、落后或没有给出可用答复。不代表链上失败 |
| `submitted` | 节点已接收交易，尚未入块 |
| `confirmed` | 节点显示原交易已入块，或三个窗口都在有效期内 |
| `unknown` | 交易可能已经上链，也可能没有 |

`pending` 保存未决交易的窗口、nonce 和摘要。网络恢复后先按摘要查询原交易。

- 原交易已入块时，直接处理下一个窗口。
- nonce 尚未使用且节点没有这笔交易时，按 1、2、4 分钟的最短间隔重发完全相同的原交易。含首次在内最多发送 4 次。每次发送前先保存 `attempts` 和 `last_attempt`。重启或时钟回拨不会重置次数。达到上限后只查询原交易和链上状态，仍无证据时保留 `unknown`。旧版未记录次数，升级后从首次尝试开始计数。
- nonce 已使用但查不到原交易时，核对该窗口的订阅。仍未生效就等待 30 个区块，约 10 分钟，再用新 nonce 续期。原交易此时已不可能入块。

`confirmed` 只依据所查询节点的答复，不含独立的区块证明。

## 构建与安装

在本目录用 Go 1.25.7 构建和测试。模块版本和校验值记录在 go.mod 与 go.sum。

```sh
go test -mod=readonly ./...
CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -mod=readonly -trimpath -o rustsimhub-usage-checkin .
```

制作工厂系统树时，用与签名应用完全相同的归档、提交和归档 SHA-256 准备签到组件。先用 Go 1.25.7 下载 go.sum 锁定的依赖缓存，再执行离线构建。

```sh
python3 tools/nkn-usage-checkin/build.py \
  --archive "$archive" --revision "$revision" --source "$archive_sha256" \
  --output "$usage_checkin_artifacts"
```

给 `tools/compose-system-tree.py` 增加 `--usage-checkin-artifacts "$usage_checkin_artifacts"`。系统树会带上程序、复核的依赖许可证、服务与计时器。镜像不带统计身份，计时器保持关闭。所有者同意参与后，维护人员可在设备上启用计时器。

升级已有安装前，维护人员须先按下节停止旧计时器和正在运行的旧服务。旧程序不检查停用标志。校验 ARM64 产物后，同步升级相同源码版本的 Core、Core 准备脚本、签到程序、服务单元和计时器。确认 Core 准备脚本已经运行，只在所有者同意、控制目录正常且没有停用标志时启用计时器。以下命令仅是已完成 Core 配套升级后的签到组件安装步骤。

```sh
install -m 0755 rustsimhub-usage-checkin /usr/local/libexec/rustsimhub-usage-checkin
install -m 0644 rustsimhub-usage-checkin.service rustsimhub-usage-checkin.timer /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now rustsimhub-usage-checkin.timer
```

## 停用与核对

所有者在“工具 → NKN 活跃安装估计 → 设备签到授权与隐私”取消勾选并保存后，配套签到服务会中止正在进行的查询，停止后续提交。已经到达节点的交易无法撤回，先前的订阅仍可能公开至到期，未决交易会留待下次启用时核对。保存参与只会允许已经启用的计时器在后续触发时签到，不会安装、启用或启动计时器。退出登录不会改变已保存的选择。“本浏览器自动查询”单独控制该地址的公开计数，关闭后仍可手动查询。

Core 以自己的身份独占写入 `state/usage-checkin-control`。服务通过只读挂载检查 `/run/rustsimhub-usage-control/disabled` 的存在性，不读取授权账本或标志内容。配套目录应由 Core 用户（UID 986）持有，权限为 `0711`。目录缺失、异常或存在停用标志时，不生成统计身份、不查询或提交。未曾保存选择的旧设备沿用原计时器设置。若已有旧授权账本但缺少控制目录，先保持停止，待所有者明确重新保存选择。请勿手工删除停用标志。

维护人员要升级或彻底关闭计时器时，先取消后续触发，再停止当前执行。以下命令仅供已获授权的设备维护，不应在普通开发机执行。

```sh
systemctl disable --now rustsimhub-usage-checkin.timer
systemctl stop rustsimhub-usage-checkin.service
systemctl show rustsimhub-usage-checkin.timer -p ActiveState -p UnitFileState
systemctl show rustsimhub-usage-checkin.service -p ActiveState -p MainPID
```

核对计时器为 `inactive` 和 `disabled`，服务为 `inactive` 且 `MainPID=0`。停止只针对这个签到程序，不会关闭远程接入或手动启动的共享引擎。保留状态目录、独立统计身份和未确认交易。若发送后收到停用信号，节点可能已接收，重新启用时先查询原摘要。已公开的订阅可能一直保留至链上到期。
