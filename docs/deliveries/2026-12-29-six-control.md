# STAT-06 · 定时签到的停用与隔离

基线 `132d3280a90046ad3102b135268938119e143b41`。与[浏览器、Core 和签到入口](2026-12-29-six-stats.md)配套。原先网页停用统计没有约束独立启动的系统定时任务。

## 设备端生效条件

- 新系统由 Core 准备脚本以服务身份建立专用目录，保持上级状态目录权限 0700。启用定时任务仍须独立配置且已完成安装。旧系统已有参与账本、缺少控制目录时，准备脚本不会擅自恢复签到，需所有者重新确认。
- Core 负责持久化停用标记。服务启动前核对目录及标记，动态用户仅挂载该目录的只读视图，可核对标记是否存在，无法列目录、读标记内容或访问 Core 账本。运行中由签到入口再次核对，已提交的公开订阅按原有效期到期。
- 镜像组合检查拒绝扩大挂载范围。现有设备需要匹配版本的维护文件、签到程序和 Core 才能获得整套行为。单独替换网页不能更新系统服务。

## 离线复核

在 WSL Linux 的独立网络、挂载和 PID 空间中，分别运行以下命令。仅使用合成目录与测试身份。

```sh
python3 -EBs -m unittest discover -s tools/system -p 'test_usage_control.py'
python3 -EBs -m unittest discover -s tools/system -p 'test_composition_permissions.py'
sh -n firmware/system/overlay/usr/local/libexec/rustsimhub-core-prepare
python3 -EBs tools/test-offline-network-contracts.py
```

控制目录 2 项、组合权限 6 项、离线网络契约 3 项通过，脚本语法通过。初版在 WSL 的 bubblewrap 中通过，但 GitHub Ubuntu 在 setresuid 时报错。改用 unshare 保留原 UID 映射，临时根下只读挂载运行库和程序，chroot 降权到两个独立身份执行原断言，整套运行时再现 umask 077 使夹具系统目录无法遍历，修正临时根中的空目录权限。WSL 分别以 077 和 022 复测 2+6 项通过。无关迁移程序用占位件。另用 `systemd-analyze verify --root=<临时根目录>` 校验 service 和 timer 的语法与依赖，采用占位执行文件和最小 target。未启动真实签到服务，未联系主网或写入设备。
