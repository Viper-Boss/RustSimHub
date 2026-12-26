# 公开身份查询偶发拒绝

## 现场现象和定位

在一台 1.229 设备上，通过固定证书交替使用当前局域网 IP、设备域名和 USB Host 发起同源身份查询，每个入口各 12 次。34 次返回一致的设备公钥，另有 2 次 HTTP 200 但业务结果为 `denied`。没有提交密码。核心和网页服务均为活动状态，重启计数为 0。

旧版在处理公开的 `Identity` 时也尝试获取会话锁。并发任务持锁时，`try_lock` 返回的繁忙状态经默认错误分支变成 `denied`。在真实 Unix 套接字请求测试中保持会话锁被占用，旧代码稳定返回该结果。此前试安装的一次异常未保存原始响应，无法逐笔追溯。

## 修复与边界

源码 `bf12abd5120da8c2a801b6f098692baf851d2afc` 在核心启动时从已校验的身份实例读取 32 字节公钥，网页和 NKN 的公开身份请求都可使用，只在当前核心进程内有效。首次设置是否可用仍实时查询。会话锁因线程异常而失效时仍拒绝请求。未缓存口令、授权结果或会话，未改变登录挑战和权限要求。

## 验证

- `cargo test --offline --locked -p rustsimhub-core --bin rustsimhub-core public_identity_` 通过 3 项。覆盖并发持锁、未授权拒绝、首次设置状态、异常锁和 IPC 用户检查。
- `cargo test --offline --locked -p rustsimhub-core -p rustsimhub-auth -p rustsimhub-edge --features rustsimhub-edge/airsim-voble,rustsimhub-core/disable-opensource-notice` 通过 541 项，忽略 6 项。
- `cargo clippy --offline --locked -p rustsimhub-core --all-targets --features disable-opensource-notice -- -D warnings` 通过。
- 修复范围限于设备公钥读取。登录凭据校验和其他业务的拒绝仍按各自规则处理，长期并发观察待验。固定里程碑保持 81.5%。

## 1.230 实机结果

- 仅在报告异常的一台 UFI001C 上安装。安装前确认无通话、核对原版本与回退、备份回读数据库。按板型签名、验签和试运行，核对 46 个网页资源后确认健康。回退版本 1.229、1.227，无待确认候选。未更换设备身份或修改管理员设置。
- 同一客户端通过固定 TLS 证书，以相同间隔交替发送公开身份查询，不开启失败重试。升级前 34/36 成功，升级后 IP、设备域名、USB Host 各 24/24 成功，合计 72/72。请求 ID、协议、签名算法和公钥均核对通过，公钥与升级前一致。混用 Host 和 Origin 仍返回 403。USB Host 使用现有连接模拟，未插拔 USB，未提交管理员口令。
- 单独启用 `nkn-session-candidate` 编译测试时，既有 UID 测试缺少存储迁移依赖。按仓库 CI 的 `product-providers-candidate` 组合复核，3 项身份专项通过，同一持锁用例独立重复 50/50 通过。未进行 NKN 公网实测。
- 本次验证覆盖公钥读取的锁竞争，不推断未留原始响应的旧故障。其他设备仍需在后续固件更新时获取此次修复。
