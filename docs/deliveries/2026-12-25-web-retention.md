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

## 验证

开发验证覆盖转发模式、完整热点模式、混合配置拒绝、回退槽保护、连续六次确认与重复清理，以及网页会话切换、断网与并发轮询。可运行 cargo test --locked --all-features -p rustsimhub-update -p rustsimhub-core --lib --bins 和 tools 下的 test-web-auto-update.mjs、test-web-update-package.mjs。测试不代表已完成真实断电恢复或跨版本在线发布验收。
