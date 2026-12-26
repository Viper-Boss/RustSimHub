# 串口状态输出与正常重启

基线 `85eb26dd0da9701264fdeccba2349b4bd4c8b745`。本次只调整 Linux 管理器状态输出。保留串口登录、日志、关机超时、停止顺序和现有基带配置。不更改内核启动参数或 PMIC。

## 现场证据

一台设备曾在关机 308 秒后仍未完成。停止串口登录服务后，多个无关服务之间反复出现约 31 秒间隔。等待列表里的短信转发服务不足以说明故障来源。使用下列设置并对当前管理器调用 `SetShowStatus` 后，执行了一次空闲状态下的正常重启。健康记录为正常关机 2 秒，串口登录停止耗时 227 毫秒，转发服务停止耗时 674 毫秒，约 41 秒后可重新连接。启动 ID 已变化，串口登录和日志正常，IMS 已注册，蜂窝语音可用。没有拨号。一次成功无法排除长时间运行后再次发生。

## 安装与回退

- 新系统由公共 overlay 安装 `/etc/systemd/system.conf.d/85-rustsimhub-headless.conf`。通用镜像和双槽镜像在构建前检查文件内容、权限、属主与链接。A/B 组装要求两份镜像报告均有对应验收标记。
- 存量 A/B 维护使用[安装脚本](2026-12-25-web-retention.md)或[同版本签名系统补丁](ab-health-system-patch.md)。两条路径都将设置应用到当前管理器，不需要重启 PID 1。已存在且内容相同的文件原样保留。遇到同名冲突或不安全链接立即停止。补丁只作用于当前系统槽，另一槽随新镜像更新。普通网页应用升级不会写入该配置。
- 安装后查看 `systemctl show -p ShowStatus --value` 应返回 `no`。若下次开机重新出现状态提示，检查 `systemd-analyze cat-config systemd/system.conf` 和内核参数是否覆盖设置。仅当此文件为本次新增且未被修改时才可移除它，随后重新加载管理器配置，并通过管理器接口恢复维护前的运行时设置。不要降低补丁版本下限。
- 现场验收的是同内容配置。此次提交未刷写完整镜像，未向其他设备下发补丁，不宣称双板型重复重启、断电恢复、实机通话或全镜像回读已验收。

## Linux 隔离测试

- 按 [A/B 选择器编译和隔离测试](2026-12-25-web-retention.md) 设置 `RSH_AB_SELECTOR_COMMAND` 后，运行 `python3 -B -m unittest discover -s tools/system -p 'test_*.py'`，279 项通过。包括合成 A/B ext4 镜像回读、镜像声明缺失、配置冲突、符号链接、重复安装和激活失败回退。
- `cargo test --locked --offline --all-features -p rustsimhub-update`，198 项通过，24 项按套件标记忽略。默认板型和 `ufi001c-release` 分别执行 `--bin rustsimhub-update system_patch`，各 4 项通过。涵盖错误板型、补丁版本、模板篡改、重载失败回退和目录限制。
- `cargo fmt -p rustsimhub-update -- --check` 和 `cargo clippy --locked --offline -p rustsimhub-update --all-targets --all-features -- -D warnings` 通过。
