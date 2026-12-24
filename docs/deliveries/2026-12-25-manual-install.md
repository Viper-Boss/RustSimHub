# 在线下载和手动安装

RustSimHub 应用 217 构建源码 7f684a863862c04417130ec935c7b0c19c693ac4，NasSimHub 原生 v1.16.0-rc.9 构建源码 03bb6ade5f28be8512f76c39caba45773138688e。分别包含上游 #347、#67 的改动。未合入尚在审阅的 #348。

默认检查正式版并后台下载，安装始终由用户发起。保留已保存的通道及下载偏好，切回正式版时移除测试版安装入口。设备端继续限定 Wi-Fi。点击前重新检查所有者会话及候选版本，拒绝重复点击或回退过的版本。NAS 停用原自动安装试点，确认前默认不选中任何棒子。已授权的棒子可直接使用受限升级权限，无需保存或重复发送管理员原始密码。遇到异常停止批次。

常驻更新器仅在非受管进程确认退出时丢弃本轮进程快照并重新完整采集，最多三次。真实读取错误、受管进程消失、清单不完整及原有时效检查仍失败关闭。此项覆盖了 216 回退时可能出现的一种竞争条件，尚无实机证据确认唯一成因。

## 已验证

- cargo test --locked --offline -p rustsimhub-core -p rustsimhub-auth -p rustsimhub-update -p rustsimhub-edge --all-features 通过 917 项，忽略 37 项。node tools/test-web-auto-update.mjs 及 node tools/test-web-update-package.mjs 通过。
- NAS 的 npm --prefix web test 通过 793 项契约与 106 项运行时测试。npm --prefix web run build 通过。devicetls、rustsimbt、rustsimlan、httpapi、autoupdate 和 siphub 六个 Go 包通过，更新模块 go vet 和针对性 go test -race 通过。原生安装和飞牛布局的 Python 测试共 12 项通过。
- 两种板型应用及 UFI003 v02 常驻更新器分别离线签名并验签。NAS 两种架构构建测试通过，ARM64 候选经本机发布密钥签名。用三个实际签名应用包和模拟 GitHub 接口验证正式通道不下载候选、测试通道后台下载并验签、重启缓存复验和切回正式通道。原生安装器复核缓存、解包、架构和版本通过。

## 验收边界

仅限本机构建与隔离测试，未发布、未写入设备或 NAS。未验证真实网络正式发布、切换、重启、恢复和真机免密升级。下次获得明确授权后先核验 NAS 目录、SIP 与回退备份，再单台验证常驻更新器和应用。不得重用 216 或自动继续下一台。固定里程碑维持 81.5%。
