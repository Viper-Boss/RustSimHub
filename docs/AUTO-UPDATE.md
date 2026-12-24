# 在线更新

默认自动下载正式版，安装由所有者点击。切回正式版后，先前的测试包会从可安装列表移除。电脑和手机界面都显示同一个目标版本，安装回执未确认前不会重复提交。回退后需使用更高版本。

设备在后台查找、下载并验证新版安装包。网页顶栏的圆圈会随下载转动，下载并验签完成后变成“更新”按钮，**点一下才会安装**。

## 版本编号

从下一版 1.219 起，首页、系统信息、升级和恢复页面统一展示“大版本.迭代号”。大版本目前为 1。运行中已签名清单的 epoch 218 显示为 1.218，下一次签发使用整数 219，显示为 1.219。分隔符后的数字是整数迭代号，不能按小数或字符串排序。未提供清单时允许回退到有效的 RUSTSIMHUB_BUILD_EPOCH，无可用版本时标为未知，不能改用 Cargo 包版本。

签名清单、安装请求、版本下限、文件名以及和 NAS 的数字协议继续使用整数 epoch。公开发布标题与用户界面使用统一的两段编号。

## 行为

- 开机约 1 分钟后检查，之后每 6 小时一次，失败时 30 分钟后重试。
- 只走 Wi-Fi：所有连接（含 DNS、HTTPS、BT）都绑定 `wlan0` 及其地址。没有 Wi-Fi 时不检查，不会改走蜂窝。
- 来源先是内置的 `Viper-Boss/RustSimHub` GitHub Releases；失败或 30 秒内平均低于 32 KB/s 时改用 BT，BT 也不行再回到 GitHub。
- 下载的包放在 Edge 私有的 `/var/tmp`，重启服务后需要重新下载；会先确认下载后仍剩 48 MB 以上空间。
- 设置（只有所有者能改）：自动下载默认开，BT 互传默认关，接收测试版默认关。Core 保存在自己的状态目录 `update-preferences.json`。文件损坏时停止下载和分享，直到所有者重新保存。

**BT 互传会让其他节点看到你的公网 IP。** 只分享后台从发布渠道下载并验签的安装包，上传限速 128 KB/s，关闭开关立即停止。监听 TCP 47577；没有端口映射也能下载，但网络里要有至少一个可以连入的节点。

## 安全边界

- GitHub 或 feed 只决定去哪里下载。文件必须通过设备内置发布公钥的 Ed25519 验签、型号和逐文件哈希检查才会显示“更新”。
- 点击“更新”后，字节重新验证一次，再走与网页上传相同的 `SubmitUpdateUpload`：Core 检查所有者权限，root 更新器再验证签名、型号、防回滚下限，失败回退逻辑不变。
- Edge 没有新增权限，也不能自行安装。
- `/api/update/v1/auto` 要求所有者会话。浏览器经 `/api/v2` 发送 `update_preferences` 会被拒绝。

## 运行版本检查

选中版本前，常驻更新器先验签，再通过已校验的文件描述符将公开的 `manifest.json` 和 `manifest.sig` 同步为只读。暂存中的签名保持 0600。若页面提示无法核验当前版本，请检查 Edge 的只读挂载是否包含两份可读文件以及发布公钥。禁止跳过签名检查。

## 型号

两种型号的安装包使用同一个 Edge 程序，所以 Edge 不能用编译时的型号判断安装包。现在它读取当前已安装、签名有效的清单得知型号。
在此之前（含 epoch 208）的 Edge 只接受 `ufi003-v02`，**UFI001C 上的网页上传、NAS 下发和自动更新都会报验证失败**，需要先用原有的维护方式把 UFI001C 升到包含本修改的版本一次。root 更新器始终只接受自己编译时的型号。

## 发布者要做的事

两种型号都打包签名后，在保管发布密钥的离线机器上生成 feed，与 `.rshapp` 一起上传到同一个 Release：

```bash
python3 tools/product-release/update_feed.py --channel beta --tag RELEASE_TAG --seed RELEASE_SEED --output . rustsimhub-ufi003-v02-EPOCH.rshapp rustsimhub-ufi001c-EPOCH.rshapp
```

GitHub 预发布版用 `beta`，正式版用 `stable`。工具会确认安装包与 feed 使用同一密钥，且文件名与清单一致。
没有 feed 的 Release 仍可从 GitHub 下载，但不能用 BT。第一台读到 feed 的设备会把它存入 DHT（BEP 44），此后访问不了 GitHub 的设备也能发现新版本。

## 实现

`crates/bt` 是独立实现的小型 BitTorrent v1 客户端（BEP 3、5、9、10、43、44；IPv4/TCP；无 tracker），协议与 NasSimHub 的 `internal/btlite` 相同。分块固定 256 KiB，`info` 只含四个必需字段，任何一端对同一文件都得到相同的 infohash。
后台任务在 `crates/edge/src/linux/auto_update.rs`，网页在 `crates/edge/src/web/auto-update.js`。
