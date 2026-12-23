# 已知限制 · Known limitations

本页由 `tools/release/limits.json` 生成，同样的内容会写进签名的发行清单。
标 ● 的条目解决前只能发布预览版。　[中文](#中文)　·　[English](#english)

Generated from `tools/release/limits.json`; the same text goes into every signed release manifest. Only preview releases are possible while any ● item is open.

## 中文

| | 限制 | 板型 | 涉及操作 |
| :---: | --- | --- | --- |
| ● | 从原厂系统到首次开机的完整 Windows 安装流程还没有走通验证。 | UFI001C | 初装 |
| ● | UFI003_MB_V02 还没有公开整机包，目前只能升级已装好的设备。 | UFI003_MB_V02 | 初装 |
|  | UFI001C 只在 4 GB 存储上验证过，没有 8 GB 的安装文件。 | UFI001C | 初装 |
|  | 部分原厂引导程序不兼容。RustFlashKit 提示引导不匹配时必须停止，不能强行写入。 | UFI003_MB_V02, UFI001C | 初装 |
|  | 9008 模式所需的 Firehose 加载器不随发行提供，须自行准备与板型匹配的文件。 | UFI003_MB_V02, UFI001C | 初装, 恢复 |
|  | 初装会清除原系统数据，没有从原厂系统迁移短信或设置的功能。 | UFI003_MB_V02, UFI001C | 初装 |
| ● | 用整机备份恢复系统分区尚未在真机上完整验证。 | UFI003_MB_V02, UFI001C | 初装, 恢复 |
| ● | 写入过程中真实断电后的恢复只做过模拟测试，操作期间不要断电。 | UFI003_MB_V02, UFI001C | 全部 |
|  | 网页只升级应用，不升级内核、引导和系统分区。整机在线升级未提供。 | UFI003_MB_V02, UFI001C | 升级 |
|  | 设备拒绝安装比当前更旧的应用，不能用旧包手动降级。 | UFI003_MB_V02, UFI001C | 升级 |
| ● | 手机热点配网还没有完成真机验收，首次设置请使用 USB。 | UFI003_MB_V02, UFI001C | 初装 |
|  | 控制台使用自签名证书，浏览器首次会提示风险，须先核对证书再继续。 | UFI003_MB_V02, UFI001C | 初装 |
|  | 能收短信不代表能打电话。VoLTE 取决于运营商、SIM 和板型的语音配置，部分组合不可用。 | UFI003_MB_V02, UFI001C | 全部 |
|  | 普通蜂窝数据默认关闭，流量相关功能尚未完成实测。 | UFI003_MB_V02, UFI001C | 全部 |

## English

| | Limitation | Boards | Applies to |
| :---: | --- | --- | --- |
| ● | The full Windows path from factory firmware to first boot has not been verified. | UFI001C | install |
| ● | There is no public system package for UFI003_MB_V02 yet. Only sticks that already run RustSimHub can be upgraded. | UFI003_MB_V02 | install |
|  | UFI001C has been verified with 4 GB storage only. There are no install files for 8 GB. | UFI001C | install |
|  | Some factory boot chains are incompatible. Stop when RustFlashKit reports a boot mismatch; never force the write. | UFI003_MB_V02, UFI001C | install |
|  | The Firehose loader for 9008 mode is not included. Supply one that matches the board. | UFI003_MB_V02, UFI001C | install, recover |
|  | A first install erases the old system. Messages and settings are not migrated from factory firmware. | UFI003_MB_V02, UFI001C | install |
| ● | Restoring the system partitions from a full backup has not been fully verified on a real stick. | UFI003_MB_V02, UFI001C | install, recover |
| ● | Recovery from a real power cut during writing has only been simulated. Do not interrupt power. | UFI003_MB_V02, UFI001C | all |
|  | The web console upgrades the application only, not the kernel, boot chain or system partitions. There is no online system update. | UFI003_MB_V02, UFI001C | upgrade |
|  | The stick refuses applications older than the installed one, so a manual downgrade is not possible. | UFI003_MB_V02, UFI001C | upgrade |
| ● | Setup through the phone hotspot has not passed device acceptance. Use USB for the first setup. | UFI003_MB_V02, UFI001C | install |
|  | The console uses a self-signed certificate, so the browser warns at first. Check the certificate before continuing. | UFI003_MB_V02, UFI001C | install |
|  | Receiving messages does not mean calls work. VoLTE depends on the carrier, the SIM and the voice profile of the board. | UFI003_MB_V02, UFI001C | all |
|  | Mobile data is off by default and data features have not been tested on a live plan. | UFI003_MB_V02, UFI001C | all |
