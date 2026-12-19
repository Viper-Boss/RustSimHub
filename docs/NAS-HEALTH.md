# NAS 遥测与脱敏快照 · Fleet telemetry

在设备控制台顶部点击盾牌，打开只包含版本、运行时间、温度、内存及两处分区可用量的独立视图。截图前确认标题为「脱敏快照」。这是打开时的读数，返回控制台后恢复原页面。温度达到 75 °C 或应用空间不超过 32 MiB 时提示检查。最终能否升级由设备签名更新器判断。

已配对 NAS 的状态响应增加可选字段。应用和数据分区分别使用 app_storage_* 与 data_storage_* 字节数。access_technologies、observer_reconnects 和 observer_storage_errors 仅在当前驻网线路的观察样本有效时返回。LTE 不代表已注册 IMS。计数是观察器进程累计值，不能推断某条消息失败。

Use the shield in the device header to open a numeric-only snapshot. The paired NAS receives separate app and data capacity readings and fresh radio information. Missing values are unknown. Radio access technology is independent of call bearer and IMS registration.

## SIM 状态 · SIM state

NAS 的 `/api/status` 单独提供 `sim_state`。只使用生成同一份响应的线路观察结果。卡号脱敏不影响判断。缺少此字段的旧设备不能据此推断已拔卡。

| sim_state | sim_inserted | 含义 / Meaning |
| --- | --- | --- |
| ready | true | 就绪 / Ready |
| locked | true | 需要解锁 / Locked |
| observing | true | 正在识别 / Observing |
| absent | false | 未检测到 SIM / Absent |
| unavailable | null | 暂无可靠读数 / Unknown |

## 离线核验

- WSL 中执行 `cargo test --locked --offline -p rustsimhub-core -p rustsimhub-edge -p rustsimhub-airsim -p rustsimhub-update`，615 项通过，28 项忽略。升级归档测试使用独立本地 Git 快照。
- `node tools/test-web-workspace-state.mjs` 通过，覆盖脱敏字段、阈值和异常容量。工作区事件、控制台、电话、短信、升级、NAS、媒体与转发脚本通过。
- `node tools/test-web-app-assembly.mjs` 使用隔离 Chromium 验证 320、390、1280 像素页面和挂载失败对照。
- 未向设备写入。待双端部署后验证四线路、实际收发、通话、换链与升级回退。
