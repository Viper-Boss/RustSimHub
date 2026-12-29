# 通信工作台与连接体检

基于 [#368](https://github.com/Viper-Boss/RustSimHub/pull/368) 的 `47b6c1d5`，产品提交为 [62234b68acec6a043d6129f7fc7cd62fb220dae7](https://github.com/Viper-Boss/RustSimHub/commit/62234b68acec6a043d6129f7fc7cd62fb220dae7)。本次为 1.235 后续开发版，尚未签发、部署或操作实机。固定里程碑保持 **81.5%**。

## 四项交付

| 入口 | 可以做什么 | 边界 |
| --- | --- | --- |
| 短信和电话 → 通讯录 | 收藏、查找、导入导出 UTF-8 名片，选择联系人填入号码。短信可按正文、发件人或联系人检索，并可限制为当前 SIM。 | 本机通讯录按设备和浏览器身份分开，最多 100 个号码。换收件人需确认已有草稿。检索页预览不改未读状态。 |
| 写短信 | 根据正文估算 GSM 或 Unicode 分段，在光标处插入常用语。 | 最多保存 12 条，仅在用户明确保存后写入本机。分段只作估计，实际计费以运营商为准。 |
| 电话 → 最近通话 | 按未接、呼入、呼出分类，按号码或本机联系人筛选，显示可核实的通话时间。 | 只筛已加载记录。进入多选时重置筛选，防止误删。列表不附号码，获授权的电话页单批最多查询 16 个号码。 |
| 网络 → 连接体检 | 分开查看管理入口、Wi-Fi、上游、SIM 与蜂窝数据，直接定位相关设置。 | 复用已有状态，数据过期和缺失时显示未知。不会主动探测互联网、启用蜂窝数据或切换网络。 |

## 数据一致性

- `sms_search` 需要短信读取权限，限定当前 SIM 时还要有状态读取权限。单次最多检查 256 条、返回 16 条。翻页使用上次扫描位置和可见性版本。记录被移动、恢复或 SIM 更换时，拒绝不一致的查询。搜索词最长 64 个字符。
- `call_numbers` 需要通话读取权限。后端核对数据库代次、线路和记录可见性，前端核对返回顺序和当前会话。测试通过 17 条合成记录验证首批 16 条、翻页 1 条。旧接口仍可按条读取。
- 联系人和常用语保留在当前浏览器。写入前复核最新数据，避免两个标签页互相覆盖。测试覆盖中文输入法、迟到回执、错误权限和退出后重登。

## 验证

- 隔离回环环境执行 `cargo test --locked --offline --workspace --all-features --no-fail-fast`，2,248 项通过，44 项默认忽略。`cargo fmt --all -- --check` 和 `cargo clippy --locked --offline --workspace --all-targets --all-features -- -D warnings` 通过。Cargo 另提示依赖 proc-macro-error2 2.0.1 存在未来兼容性警告。
- `node tools/test-web-workspace-state.mjs`、console-browser 工作流的八组独立 Node 检查及 `python tools/test-web-call-recorder.py` 通过。浏览器专项命令为 `RSH_DESK_ONLY=1 RSH_WORKSPACE_ONLY=1 RSH_WORKSPACE_WIDTHS=390,1440,320,960,1536,2400 node tools/test-web-console-browser.mjs`，六种尺寸和对应主题均通过，使用回环服务及合成数据。
- `python3 tools/audit-source.py --revision HEAD` 在产品提交检查 2,325 个文件通过。截图、固件、密钥和真实设备信息未加入提交。
- UFI001C 与 UFI003 共 8 个 AArch64 程序离线构建并核验 SHA-256，未签名。使用 `python3 -IB tools/test-arm-console-isolated.py <未签名程序目录>` 在私有回环内通过 6 组验证，核对 HTTPS 首页和 29 个静态资源、短信检索、通话批量接口、记录失效、错误会话、并发保存及重启隔离。ARM64 使用空库，合成记录和翻页由 Rust 存储与浏览器用例覆盖。
- `python tools/progress/build.py --check`、`node tools/progress/test-dashboard.mjs` 和进度工具 24 项单元测试通过。

## 余项口径

本轮四项功能的代码已经提交。看板沿用原来的动作编号和里程碑权重，WEB-03 和 NET-03 追加了离线证据。用下表核对 [剩余动作](../progress/remaining.md)，不能据此推断仍有 149 个功能需要从头开发。

| 范围 | 前置动作均已完成 | 仍依赖其他动作 | 未验收合计 |
| --- | ---: | ---: | ---: |
| 可离线处理 | 38 | 44 | 82 |
| 需外部条件 | 28 | 39 | 67 |
| 合计 | 66 | 83 | 149 |

统计只包括非 done、非 parked 动作。按 `offline_delegable` 区分离线范围，按 `dependencies` 是否全部处于 done 判断依赖。实际分工仍以成员任务书为准。未验收包含 118 项待办、28 项进行中、3 项等待用户配合，另 9 项搁置或按需扩展不计入。

## 下一步

合并时保留 #368 的前置提交。实机阶段先用备用设备核对安装、回退和既有记录，再验收换卡隔离、通话界面和网络状态。短信实际发送、话音质量和真实蜂窝流量均未纳入本次模拟测试。
