# 已配置 A/B 槽的固件缓存校验

基线为 `5845a854d9dca0cb55676b72b7481f6de220929a`。旧版提取服务只检查共享目录，Linux 槽中已有固件的设备仍可能重复进入提取流程。新版通用镜像继续按原流程首次提取。本次提供已完成配置的旧槽专用维护路径。

## 适用条件

- 仅在已确认的稳定槽上操作。先核对机型、挂载、配置快照、维护授权、升级状态、通话空闲以及现有 Linux 脚本和单元的备份。
- 必须具备有效的通用安装请求、槽缓存及已安装副本，旧共享目录不存在。仅适用于缺少路径选择器、旧提取单元没有其他覆盖项的旧槽。
- 验证程序只读取 Linux 文件和挂载元数据。系统单元限制为只读文件系统、私有设备目录，禁止获取新权限。不会调用原始分区提取程序或启动无线处理器。

## 维护及回退

1. 从 `firmware/system/overlay/usr/local/libexec/` 取 `rustsimhub-firmware-cache-path` 和 `rustsimhub-device-firmware`。将前者原名、后者以 `rustsimhub-slot-cache-verify` 安装在 `/usr/local/libexec/`，均为 root 所有、0755，禁止覆盖现有文件。
2. 仅运行 `rustsimhub-slot-cache-verify --check-installed`。先检查请求、目录和清单，再校验缓存及安装副本的文件名、类型、权限和摘要。失败立即停止，保留诊断，不运行无参数加载程序。
3. 预检通过才可将 `tools/system/legacy-slot-cache/85-verified-slot.conf` 以 root 所有、0644 放入 `/etc/systemd/system/rustsimhub-firmware-extract.service.d/`。重读 systemd，确认唯一启动命令是上述只读校验。仅启动原先失败的提取单元，检查退出码、无线服务进程与管理连接。
4. 如需回退，先核对新增文件的内容，再移除本次新增的覆盖项及两个配套文件并重读 systemd。保留所有原始脚本、缓存和安装副本。不要手动重跑旧提取程序。换槽或整机升级前复核适用条件，不要把覆盖项带到未配置的新槽。

## 验收边界

- Linux 隔离环境编译 A/B 选择器后执行 `python3 -B -m unittest discover -s tools/system`，282 项通过。覆盖只读校验、缺件、链接、清单截断、不同内容和错误权限。
- 一台已配置设备已现场验证。两份副本逐文件一致，受限单元返回成功，启动标识与无线、网络、通信服务进程保持不变，局域网管理在线且 SIM 已注册。
- 搜网阶段管理链路提前恢复由 NasSimHub 单独处理。此次未做完整重启复测、运营商注册耗时对照或新镜像刷写。保留原固定进度。
