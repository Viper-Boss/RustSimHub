# REMOTE-03　远程 API 权限与媒体预授权

2026-12-29，分支 `codex/next-five-offline`，基线 `3f1a413c442330ccc23aedb90fcace650b8f5988`。按[原验收](../progress/progress.json)复核 [NKN-06](2026-12-29-six-nkn.md) 与[既有远程路由](member-a-bound-sessions-and-core-routing.md)，建议按离线范围销项，由主线统一登记。固定里程碑沿用 81.5%。

## 授权与凭据

- `crates/core/src/nkn_host.rs` 的原入口核对内核对端、绑定的设备和已配对公钥代次、实际 Noise 传输、成员证明与父租约。`crates/auth/src/nkn_session.rs` 在验证成功后为该作用域生成进程内临时密钥。远端仍按协议收到 64 位十六进制凭据。Core 采用现有 HMAC-SHA256 库，将该凭据和会话标识映射至原 Auth 令牌。只有这一条普通 Auth 会话，存储中只登记其摘要。握手凭据不能直接向本机 Auth 请求业务或续期。另一条连接即使用同一已配对公钥，也不能拿旧凭据获得授权。
- `crates/auth/src/lib.rs` 和 `crates/core/src/nkn_business.rs` 在原会话上复核绑定、注册信息和时限。续期上限仍受原通道截止时间限制。分发前只换入与该通道对应的 Core 令牌，保留原命令字段和请求 ID，由原处理器再次执行权限、线路、操作和租约检查。没有新增基于来源 IP 或 Origin 的放行条件。
- 远程入口分别要求短信读取、短信发送、通话读取、通话控制的原始许可。媒体信令和兑换还需同时拥有通话控制与媒体许可。仅有状态权限时不能读短信、取通话状态、查询发送或拨号操作、预授权媒体。原远程目录中通知已读、短信删除、恢复、批量及文件夹写入、删除或清空通话记录没有单独的远程写授权，本轮收回至本机入口。本机处理逻辑保持不变。
- `crates/core/src/calls.rs` 与 `crates/core/src/media_ipc.rs` 在签发时保存原凭据的作用域。预授权和租约回执区分本机、原连接、同账号第二条连接。兑换和心跳核对同一作用域，错误来源不能消耗本来的票据。原有本机回执格式和单次兑换规则保留。撤销已配对客户端会同步失效其远程作用域，使已发放的媒体许可立即失效。

## 本轮实测

WSL 独立源码副本使用 Rust 1.98.0、离线依赖与独立构建目录。在基线中仅覆盖本项涉及的九个源码和夹具文件，逐文件 `cmp` 一致。下列筛选范围存在交集，结果不相加。

| 命令 | 通过 | 忽略 |
| --- | ---: | ---: |
| `cargo test --locked --offline --all-features -p rustsimhub-auth --lib` | 137 | 0 |
| `cargo test --locked --offline --all-features -p rustsimhub-auth --lib nkn_session::` | 11 | 0 |
| `cargo test --locked --offline --all-features -p rustsimhub-core --bin rustsimhub-core nkn_` | 13 | 4 |
| `cargo test --locked --offline --all-features -p rustsimhub-core --bin rustsimhub-core calls::checks::` | 35 | 2 |
| `cargo test --locked --offline -p rustsimhub-auth --lib` | 48 | 0 |
| `cargo test --locked --offline -p rustsimhub-core --bin rustsimhub-core calls::checks::` | 26 | 1 |

`cargo clippy --offline --locked --all-features -p rustsimhub-core -p rustsimhub-auth --all-targets --no-deps -- -D warnings`、改动文件 `rustfmt --edition 2021 --config skip_children=true --check` 和 `git diff --check` 通过。

1. `crates/auth/src/nkn_session/tests.rs` 分别覆盖未知公钥、旧代次、客户端撤权、成员退役、线路变化、原连接截止、Auth 过期及续期上限。到期测试在内部夹具推进或设置截止时间，无需修改系统时钟。
2. `crates/core/src/calls_checks.rs` 以真实认证、成员证明和两条同账号连接测试。将正确票据与对端密钥交给错误账号、同账号第二条连接或本机端，均遭拒绝，原连接随后可以兑换。反向使用本机票据同样被拒。关闭原 Noise 会话和直接执行 Auth 撤权，均使留存的原媒体许可在下一次心跳前失效。原 `calls_remote_media_tests.rs` 的错误对端、缺许可、错误及过期租约、预授权后发票和撤权测试也通过。语音后端使用私有 D-Bus 合成夹具。
3. 从上表全特性 Core 的测试二进制执行 `strip --strip-debug`，与 `crates/core/tests/fixtures/nkn_secure_runner.py` 只读挂入临时 Bubblewrap。独立 PID、网络、IPC、UTS 命名空间，无业务网络，临时目录使用 tmpfs。容器内执行 `python3 -B /runner.py /test-core`。实际运行 `crates/core/src/nkn_uid_tests.rs` 中的两个独立角色入口，Core 一次和客户端十六次，合计 **17 次执行通过**。七个非准入 UID 被拒。正确握手走原 Core Health 并返回成功。另测未配对、错误 pin、错误成员证明、旧密文及凭据、篡改、断连、撤权、本机控制和状态角色访问短信、通话、媒体的拒绝。短信发送和通话控制用查询操作权限的合法报文验证，没有提交发送或拨号。

其余需完整 SDK、NAS 或远程原生媒体进程的忽略项未在本次运行。未连接设备、未运行公网业务、未启用蜂窝、未安装服务、未发生实际短信或通话。跨网 NAT、IPv6、TLS-only 及媒体实测仍留待独立验收。
