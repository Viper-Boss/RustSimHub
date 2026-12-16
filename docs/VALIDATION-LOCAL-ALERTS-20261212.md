# RustSimHub 本地告警复核与回归记录

2026-12-12。**设备丙 运行已确认的签名应用 169。下文的追加修复保存在本地分支，尚未装机或推送。** [设备安装及逐页验证](VALIDATION-CONSOLE-UI-INTEGRATION-20261211.md)另列。

## 核对范围与结论

用 GitHub CLI 只读查询仓库开放告警，按规则、清单和位置归类。GitHub 默认分支 `d4dbd0e0a68b23d72ce3ff938e60a5ec02b3a1f6` 与本地设备集成分支有差异，核对时按代码内容对应。远端状态由后续重新扫描决定，本次没有操作告警状态，也没有改动仓库设置。

| 来源 | 开放条数 | 本地处理 |
| --- | ---: | --- |
| [Dependabot](https://github.com/Viper-Boss/RustSimHub/security/dependabot) | 29 | 全部属于 `tools/nkn-build/sdk-evaluation/go.mod`。按已报版本区间修订评估模板和锁文件，保留旧版对照测试。 |
| [CodeQL](https://github.com/Viper-Boss/RustSimHub/security/code-scanning) | 119 | 10 条网页、9 条 Python、1 条 Go、99 条 Rust。见下表。 |
| [密钥扫描](https://github.com/Viper-Boss/RustSimHub/security/secret-scanning) | 0 | 查询时无开放告警。未读取或导出任何密钥正文。 |

### 依赖变更

| 清单依赖 | 条数 | 本地处理 |
| --- | ---: | --- |
| `golang.org/x/crypto` | 17 | 升至 `v0.52.0` |
| `golang.org/x/net` | 3 | 升至 `v0.55.0` |
| `gorilla/websocket` | 1 | 升至 `v1.5.3`。仓库中的[独立补丁对照](../tools/nkn-build/sdk-websocket-security/README.md)仍保留。达到告警下限不能代替该项行为验证。 |
| `pion/dtls/v2` | 7 | 通过 WebRTC `v4.2.29` 迁移到 `dtls/v3 v3.1.16`，高于本批[公告修复下限](https://github.com/advisories/GHSA-cqhp-ggp7-58qj)。 |
| `pion/stun/v2` | 1 | 迁移到 `stun/v4 v4.0.1`，移出[原公告涉及的旧分支](https://github.com/advisories/GHSA-34rh-wp3j-6cxc)。 |

这里的模块用于 SDK 评估。未改变生产引擎的依赖策略、已签发的应用或真实设备的远程服务。完整 SDK 实际模块图已核对旧 DTLS 和 STUN v2 均未编入。WebSocket 旧版仅用于临时对照。

### 代码扫描的逐类判断

| 规则涉及位置 | 条数 | 处理及依据 |
| --- | ---: | --- |
| 进度看板的 DOM 写入 | 10 | 5 个源位置和生成 HTML 的 5 个对应位置改为 DOM 节点、文本节点与受限证据链接。保留筛选、折叠、跳转和动画。 |
| Python 本地浏览器工具、测试 TLS | 4 | 只允许约定的响应字段和值，固定静态资源 MIME 类型，按真实响应内容计算长度。测试服务明确 TLS 最低版本 1.2。 |
| Python 摘要及测试存储 | 5 | 两项 SHA-256 用于文件完整性。其余三项是合成检测样文、临时系统账号占位值。保留签名兼容性和测试，不关闭规则。 |
| Go 本地服务组号 | 1 | 在建立监听前验证目标组号、[整数表示范围](https://codeql.github.com/codeql-query-help/go/go-incorrect-integer-conversion/)和保留值。32 位及 64 位测试通过。 |
| Rust 请求解析 | 4 | 现有接口有类型、总帧长度及未知字段检查。补充小型查询的独立上限、网络测试模式枚举、网卡名和令牌格式校验，媒体与 Wire 共用请求编号检查。 |
| Rust 测试输出 | 5 | 去掉一处断言失败时的凭据样文。其余四项是合成 UID 测试用例编号，保留用例对照。 |
| Rust 固定加密值 | 90 | 72 条在测试路径，16 条在文件内测试模块。另两条在运行时拼装的协议 nonce 和使用前由系统随机源填充的缓冲区。本批位置未见硬编码生产密钥。 |

## 实际功能修复

- 手机端读短信时提前返回，取消尚未完成的详情显示与已读操作。拒绝访问时清空记录、计数、分页及详情。临时读取失败时保留上次内容、显示提示并停用批量清理，恢复后重新启用。
- 拨号与接听等待麦克风、准备回执或提交标记时，切页后取消尚未提交的操作。已提交的通话继续接收租约、维持音频和响应挂断。
- 登出后阻止延迟完成的初始化重新启动轮询。进程加载跟随页面生命周期，读取失败后筛选不能重新显示旧记录。

## 本地验证与复现

- 37 组独立 Node 测试通过，另跑 `node tools/test-web-console-browser.mjs`，新版 320、390、960、1440、1536、2400 像素和经典版四档均通过。390 和 1440 各覆盖 17 个页面的 axe 检查。浏览器测试使用签名模拟响应。独立配网工具的 WASM 恢复会话需要专用构建环境，未纳入本轮通过项。
- 浏览器临时加载 4 个本地修复文件，以 169 的真实 HTTPS 只读接口再走 17 个页面。1536、390、320 像素均无横向溢出、页面异常或被白名单拦截的写操作。未向设备写入补丁。
- `node tools/progress/test-dashboard.mjs`、`python tools/progress/build.py --check`、`python -B tools/test-browser-qa-metadata.py` 通过，进度看板两档实际点测通过。
- WSL 默认网络下绑定回环的 5 项转发器用例失败。在独立网络命名空间内只启用回环，执行 `cargo +1.98.0 test --locked --offline -p rustsimhub-wire -p rustsimhub-edge -p rustsimhub-forwarder --features rustsimhub-edge/airsim-voble`，239 项通过。另用 `tools/test-forwarding-storage-full.py` 在隔离 2 MiB 内存盘上执行默认跳过的满盘恢复测试，通过。未放宽生产网络绑定检查。
- Go 的 rootguard 包单测、386 组号边界测试和 ARM64 包构建通过。
- SDK 评估、精简构建、WebSocket 三组离线回归通过，覆盖模块校验、race、vet、AMD64 实跑和 ARM64 编译。升级 Pion 前后，精简版两架构各自的模块清单和二进制摘要保持一致，均不包含 Pion。一次 WebSocket 回环连接失败后，原断言和超时下整套重跑通过，原二进制该用例再跑 20 次通过。
- 本地补丁的 Core、Edge、Forwarder 与 simhubctl 均在 WSL 离线交叉编译，ELF 目标为 AArch64。本轮没有对这些补丁签发新的设备版本。

## 后续复核

仅在另行决定公开同步后才可确认 GitHub 对本批补丁的识别结果。仍需区分 SDK 评估工具与实际设备依赖。应用 169 缺少 SIM、真实配对和转发对端等条件，实际通信与业务写入验收单独保留。
