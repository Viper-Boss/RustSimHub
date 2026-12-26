# 棒子直连家庭 SIP 座机

源码提交 `81645e220be6b3835a4ed9250f161ac617250593`。参考 NasSimHub 的家庭分机和选线方式，棒子直接负责注册、群响、抢接与语音，无需常开 NAS 或单独部署交换机。[话机选型与配置](../SIP-HOME-PHONES.md)

## 本轮实现

- 所有者在「设置 → 家庭座机 · SIP」启用 1 至 3 台座机，分机号 201 至 203。默认关闭，仅在 Wi-Fi 私网地址和直连子网提供 UDP 5060。分机密码独立生成，网页仅在创建时返回。重新生成后旧分机失效。关闭服务会撤销网关授权。
- SIP Digest 支持 SHA-256 与 MD5，使用带时限的单次质询。注册和外呼均须验证。仅经已注册的来源发起外呼，使用 `9` 或 `*1*` 前缀。内部控制请求不能从网页提交。
- 来电发给全部已注册分机。首个有效应答竞争现有蜂窝租约，取消其他分机的振铃。对迟到的成功应答发送 ACK 和 BYE。外呼 INVITE 重传不重复拨号。SIP 不占用未接听来电，未取得控制权时不能结束网页或其他客户端的通话。
- RTP 与 PCM 双向转换，支持 8 kHz G.711 A 律和 μ 律、电话事件去重及媒体租约检查。仅接收获胜分机协商的地址和端口。语音未加密，限可信局域网。单 SIM 单通话，本轮不含内线互拨和转接。

## 验证记录

- `cargo test --locked --offline -p rustsimhub-core -p rustsimhub-edge -p rustsimhub-wire --features rustsimhub-edge/airsim-voble` 通过 535 项，默认忽略 7 项。Core 用模拟调制解调器验证所有者权限、配置重载、抢接、无权发按键和挂机、重置与关闭。
- `cargo test --locked --offline -p rustsimhub-edge sip_three_udp_phones` 额外连续通过 3 轮。三台回环 UDP 话机分别注册，202 先接、201 迟到，验证 201、203 停响、仅一次接听、双向非静音 PCM/RTP、按键重传去重、跨分机挂机拒绝，以及外呼重传、接通和挂机。此测试使用模拟 Core 与 PCM 工作进程。
- `cargo test --locked --offline -p rustsimhub-edge sip_sipp_register -- --ignored` 单独运行了默认忽略项中的一项，独立 SIPp 3.7.7 客户端完成注册。未用 SIPp 测试真实呼叫。
- `cargo fmt --all -- --check`、`cargo check --offline --locked -p rustsimhub-core --no-default-features`、`cargo clippy --workspace --locked --all-targets --all-features --offline -- -D warnings` 通过。依赖 proc-macro-error2 2.0.1 有未来版本兼容提示。
- `cargo build --locked --offline --release --target aarch64-unknown-linux-gnu --jobs 2 -p rustsimhub-core -p rustsimhub-edge --features rustsimhub-edge/airsim-voble,rustsimhub-core/disable-opensource-notice` 完成，两份 ELF 均为 ARM64。
- `RSH_WORKSPACE_ONLY=1 RSH_WORKSPACE_WIDTHS=320,390,1440 node tools/test-web-console-browser.mjs` 使用独立 Edge 浏览器和模拟后端，三个宽度均通过开启、注册状态、隐藏密码、关闭及布局检查。

## 首轮离线验证边界

未签名、未写设备、未拨真实号码。下一步用有通话能力的棒子和标准 SIP 话机测试同网段注册、来电轮流抢接、双向听音、语音菜单、多轮挂机重拨、与网页通话互斥和换网重注册。固定里程碑保持 81.5%。

## 同步 IMS 主线后的复查

合入 #361 的 IMS 与语音观测，保留两项功能和各自的交付记录。注册和呼叫均用 digest_auth 0.3.1 计算 SIP 质询响应，保留一次性质询、来源限制、协商算法限制和恒定时间比较。复跑上述三个包的测试通过 536 项，默认忽略 7 项。另行运行独立 SIPp 注册通过，三包全目标严格 Clippy 通过。固件实机安装和话机听音分别记录。

## 1.232 单机安装与复核

[PR #360](https://github.com/Viper-Boss/RustSimHub/pull/360) 的提交 `d2246d1e33fcdb1fd3c354a6b5926c2a4a70e9a1` 通过 17 项 GitHub 检查，publish、deploy 跳过。合并提交 `dfb371eb7d879bb7df52a46fa7d788c20c3c0368` 与构建输入的 Git 树均为 `0703fa302671e650d2f265e79d7dacded74b3d15`。

- ARM64 家用版六个文件经 `sha256sum -c SHA256SUMS` 核对。使用 `tools/product-release/signed_release.py` 和 QEMU 运行目标板验签、异板拒绝及签名负例。安装前核对空闲状态和数据库副本。
- 一台 UFI001C 试运行健康确认后，新连接回读确认版本及最低版本号均为 232，无待确认候选，可回退到 231 和 228。试运行和确认后均比对了 46 个网页资源。
- 局域网 IP、设备名和 USB 三个入口各复核两次，设备身份一致，错误来源被拒绝。核心、网页服务重启计数为零，IMS 和语音服务正常。SIP 默认关闭，未监听 UDP 5060。
- 未生成真实分机凭据，未拨号。真机注册、蜂窝来电多机抢接、双向通话与语音菜单仍待话机验证。其余设备未升级，固定里程碑保持 81.5%。

## 1.232 追加两台验证

沿用上述同一源码及 UFI001C 包，另为 UFI003 签名，目标板验签和异板拒绝均通过。两台从 1.231 逐台升级，更新前确认空闲并比对数据库备份。UFI001C 保留 1.231 和 1.230，UFI003 保留 1.231 和 1.228。另有一台按要求跳过。

试运行与重新连接后逐台核对 46 个网页资源。每台对局域网 IP、设备名及 USB 地址各做两轮身份查询，均与升级前各自的身份一致。核心和网页服务重启计数为零，转发、IMS、语音、更新检查与签到正常，未开启蜂窝数据或 SIP，未拨号。累计三台已确认。下一步仍为实物话机和蜂窝通话验收。

## 1.232 最后一台补装

此前暂缓的一台 UFI003 已用同一份签名包从 1.231 升至 1.232。安装前确认通话空闲，备份数据库并比对通过。试运行和重新连接后各核对 46 个网页资源，设备已确认版本 232，无待确认候选，保留 231、228 两份回退。

局域网 IP、设备名和 USB 地址各复查两次，身份与升级前一致。IP 和设备名的 HTTP 跳转通过，错误来源被拒绝。核心与网页服务无异常重启，转发、IMS、语音、更新检查及签到服务正常。SIP 保持关闭。累计四台完成安装，实物话机注册、抢接及蜂窝双向听音仍待验证。

## 1.232 公开发布

[GitHub Releases v1.232](https://github.com/Viper-Boss/RustSimHub/releases/tag/v1.232) 对应合并提交 `dfb371eb7d879bb7df52a46fa7d788c20c3c0368`。离线执行 `cargo build --offline --locked --release --target aarch64-unknown-linux-gnu`，保留公开版开源声明、重映射编译路径。与实机家用版源码树相同，二进制不同。公开版未另行安装到实机。

两个板型分别用 `signed_release.py` 制包并检查异板拒绝，使用 `update_feed.py --channel stable --tag v1.232` 生成签名索引。ARM64 更新器在断网环境完成 8 项演练。每种板型分别验证 219 → 232、219 → 227 → 228 → 232 的确认与未确认回退，核对版本下限及保留版本签名。

仅上传两份固件、两份兼容清单、公钥、开源声明、签名索引和校验清单。用 `gh release download v1.232` 下载 8 份附件，复核 SHA-256、签名、载荷清单、许可证原文、索引和敏感信息标记。真实 SIP 话机通话验收仍待开展。
