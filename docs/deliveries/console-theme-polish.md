# 控制台配色、登录与网络页复核

基于主线 `5845a854d9dca0cb55676b72b7481f6de220929a`。本次只调整默认控制台和网页测试，不改变认证、网络连接权限及固件版本。

- 主题选择框在小屏上压缩预览，保留主题名称、选中标记和完成按钮。保存失败时明确告知本次选择仅临时生效。
- 登录密码默认遮盖，支持临时查看及大写锁定提示。提交或页面进入后台时恢复遮盖，保留原有密码清空和会话流程。
- 修复宽屏样式覆盖手机双列布局的问题。390 像素宽时下载和上传卡片各占 178 像素，连接状态在小屏可见。
- 区分未扫描、扫描中、空列表和读取失败。重试成功后移除旧失败提示。开放网络不再显示锁图标，选择权限仍由原逻辑决定。

## 验证

使用临时 Edge 配置、回环模拟接口与实际网页资源。未使用个人资料或真实设备。以下命令按 POSIX 环境变量写法记录，另需指定测试 Python 和 Chromium 路径。

- `RSH_MOBILE_ONLY=1 node tools/test-web-console-browser.mjs` 通过。320、360、390、430 宽度下检查六种配色的登录页和 17 个业务页。另验 568 × 320 横屏、切换主题、密码显隐、Wi-Fi 扫描失败后重试以及开放网络图标。
- `RSH_WORKSPACE_ONLY=1 RSH_DAILY_CONSOLE_ONLY=1 RSH_WORKSPACE_WIDTHS=320,390,960,1440 node tools/test-web-console-browser.mjs` 通过。覆盖电话布局、登录、第 29 天恢复及第 30 天过期。
- 按顺序执行 `TZ=UTC node tools/test-web-名称.mjs` 的 console、console-fencing、workspace-state、workspace-events、network、wifi、daily-phone、daily-sms 共 8 组通过。console-fencing 的固定时间断言在 UTC+8 下相差八小时，按 UTC 复跑通过，未修改时间逻辑。
- 额外通过模拟浏览器在 320、390、568、768、1024、1366 宽度逐个切换配色，确认两张速率卡等宽，重试后列表与提示一致。补齐历史通话测试数据对应的详情响应，未放松通话控制断言。

## 2026-12-27 · 合并与单机试装

- [PR #365](https://github.com/Viper-Boss/RustSimHub/pull/365) 同步 #366 时保留双方交接记录。提交 `4f24e59aa541d390ad66fbd9d49354abbb9b69f5` 通过 17 项云端检查，另有两项发布任务按条件跳过。通过 `gh pr view 365` 和 GitHub 提交接口回读合并提交 `b02357ac0b967556573be4834a68886146968ae4`，源码树与通过检查的提交相同。
- 初次检查有一次签到确认超时，同步主线后出现一次 LED 采样超时。原样执行 `cargo test --offline --locked -p rustsimhub-usage-stats --test check_in` 和 `python3 -m unittest discover -s tools/field -p test_readonly_snapshot.py` 各三轮，每轮分别通过 25 项和 5 项。未改阈值，云端重跑通过。两次超时的触发条件未确认。
- ARM64 离线构建恢复后，使用 `sha256sum -c SHA256SUMS` 校验同一源码树的产物。通过 `tools/product-release/signed_release.py` 的签名和离线准入检查。仅在一台 UFI001C 从 1.234 升级至 1.235，保留原维护组件和两份回退 1.234、1.232。安装前已检查通话空闲并逐文件校验数据库备份。
- IP、设备名和 USB 地址对应的登录页和身份接口均返回 200，身份与升级前一致。来源不匹配的请求返回 403。试运行和确认后分别核对 46 个 HTTPS 资源，均与构建输入一致。确认后没有待启动版本，已驻网，Wi-Fi、转发及语音服务运行正常。
- 本轮未在设备提交密码、拨号、切换网络或更新其他设备。下一步由试用者核对触控、横屏配色和弱网扫描反馈。固定里程碑仍为 81.5%。
