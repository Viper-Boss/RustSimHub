# 声音中继搭建

设备和手机不在同一网络、又不能直接连通时，声音可以经自己的中继服务器转发。声音在浏览器和设备之间加密，中继看不到内容。

目前只经过隔离测试，默认安装包不含此功能，见[交付说明](../deliveries/2026-12-25-remote-call.md)。

## 需要准备

- 一台有公网 IPv4 的 Linux 服务器，安装 coturn 4.6 或更高版本
- 指向它的域名，以及该域名的证书、私钥和签发它的根证书
- 带中继功能的设备程序

## 步骤

1. 在自己的电脑上生成配置。云主机网卡上是内网地址时，再加 `--private-address <内网 IPv4>`。

   ```bash
   python3 tools/turn-relay/setup.py --hostname relay.example.org --address <公网 IPv4> --certificate fullchain.pem --key privkey.pem --ca root.pem --out .private/turn-relay
   ```

2. 把 `turnserver.conf`、`fullchain.pem`、`privkey.pem` 放到服务器的 `/etc/turnserver`，只允许 coturn 账户读取，并让 coturn 使用这份配置。
3. 服务器防火墙放行 TCP 5349。转发端口只在服务器内部使用，不需要对外开放。
4. 把 `remote.json` 放到设备的 `/var/lib/rustsimhub/rustsimhub-v1/media/`，属主为 `rustsimhub-media`，权限 `0600`。
5. 用 `rustsimhub-media` 账户检查能否连上。成功时显示 `remote_relay reachable=true`，不会打开声音。

   ```bash
   rustsimhub-audio-alsa --check-remote-relay /var/lib/rustsimhub/rustsimhub-v1/media/remote.json
   ```

6. 没有通话时重启媒体服务。通话页出现「声音线路」就表示可用。

停用时删除 `remote.json` 并重启媒体服务。局域网通话不受影响。

两份生成的文件都含密钥，不要提交到仓库或发给别人。怀疑泄露时，用新目录重新生成，并同时替换两端。

证书到期前要更新服务器上的证书。只要根证书不变，设备端不用改。
