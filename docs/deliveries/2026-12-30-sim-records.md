# 卡内记录与短信容量

本次基于主线 #383 和 #384 的交付记录。保持原里程碑与分母。以下行为属于候选代码，未向在用设备下发。

## 收件与容量

- 设备模式在观察到有效的已注册 SIM 后检查 ModemManager 的默认收件位置，支持 ME 时切到棒子并回读。每 30 秒复查，未开放任意存储切换接口。旧卡内记录不搬迁。设备不支持 ME、服务拒绝或初始化未完成时，实际位置以卡内短信页的回读为准。
- 新系统由网络代理拉起短信槽位采样定时器，启动约一分钟后开始，随后每次完成约三分钟后再次采样。首页进度条按使用槽位计，长短信可能占多个槽位。达到 80%、只剩三个槽位、超过 45 个槽位或已满时提示。无有效采样、换卡或退出时不展示旧用量。
- 对已收短信核对当前卡、线路、ModemManager 对象、发件人、时间、载荷和转发回执。至少一个真实转发通道确认成功后，从最近一次成功算起满七天清理 SIM 或 ME 原件，保留网页收件箱。容量采样超过 45 个槽位时，SIM 原件可在七天内清理，每个有效新样本提前清理最多 20 条，按成功时间从早到晚处理。无成功凭据的记录不清理，已丢失凭据或无法唯一识别时可能需要人工核对。已有回收站逻辑不变。

## 手动操作

- 仅设备网页所有者可操作。短信页和首页可查看 ModemManager 报告为 SM 的记录，未完整组装的分片不单独操作。编辑收发原件会另存未发送草稿，编辑已有草稿先验证新副本，再移除旧稿。需要可用槽位。二进制内容不可编辑。手动确认删除卡内短信不会删除本机历史。
- 电话页按槽位分页读取 SIM 基础通讯录。固件沿用受限 SIM 服务与系统 qmi-proxy，固定访问第一卡槽的 EF_ADN，核对卡片与记录版本，写后回读。支持基础号码和常用 GSM 字符、UCS-2 姓名。超长、扩展或不能安全解码的记录拒绝写入。没有兼容基础电话簿的卡暂不支持。未开放任意命令、文件路径或原始写入。
- 手动写入未获确认时先刷新，不能保证异常掉电时草稿替换具有原子性。无自动发送或重提。

## 验证记录

WSL 独立源码副本，使用合成消息、临时 SQLite、私有 D-Bus 对端和 Unix 套接字模拟卡片。相关 Rust 测试共 42 项通过，覆盖第 45/46 槽、容量过期、20 条限制、回执缺失、内容变化、换卡、权限、旧版本拒绝、草稿另存和通讯录写后回读。

```sh
cargo test --offline --locked -p rustsimhub-core --bin rustsimhub-core sim_
cargo test --offline --locked -p rustsimhub-storage -p rustsimhub-forwarder -p rustsimhub-wire --lib sim_
cargo test --offline --locked -p rustsimhub-network-agent sms_storage
cargo check --offline --locked -p rustsimhub-edge
cargo fmt --all -- --check
cargo clippy --offline --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --offline --locked -p rustsimhub-core -p rustsimhub-wire -p rustsimhub-forwarder -p rustsimhub-storage --tests -- -D warnings
node tools/test-web-network.mjs
node tools/test-web-daily-sms.mjs
node tools/test-web-daily-phone.mjs
node tools/test-web-forwarding.mjs
RSH_WORKSPACE_ONLY=1 RSH_DAILY_CONSOLE_ONLY=1 node tools/test-web-console-browser.mjs
```

浏览器使用本机 Edge 与隔离接口，320、390、960、1440、1536、2400 像素均通过容量、打开、编辑、删除和确认流程。网页与 Core 分层测试。以上不代表 ARM 编译、实体卡写入、真实短信到达或完整固件验收。

下一步在获准的备用卡上验证 ME 路由、默认存储跨重启、卡内草稿与联系人编辑删除、满卡实际释放。旧系统单独更新业务二进制时还需确认容量定时器已启用。未执行任何实卡写入、发信、分区或签名安装。

## 提交后复核

首轮云端检查发现新命令尚未在权限清单分类。现已将 SimRecords 登记为设备网页所有者专用，复核网络代理单元仅新增定时器依赖后更新其摘要。原权限、硬化配置和拒绝断言保持不变。入口清单检查、7 项安全矩阵测试和工作区状态回归均通过，另核对 Rust 工作流其余 21 组网页脚本通过。
