# IMS 与通话观测

设备通过固定的本地套接字提供只读查询，Core 没有新增硬件权限。系统镜像需安装 overlay 内的 rustsimhub-ims-check、rustsimhub-ims.socket、rustsimhub-ims@.service，并启用该 socket。语音观察器由 tools/system/speech.c 构建，安装到 /usr/local/libexec/rustsimhub-speech，启用 rustsimhub-speech.service。升级已有设备时先安装这两个独立系统组件，再切换签名应用包。容器和旧镜像缺少观察器时应显示检测异常。

正常每五分钟检测，异常在 30 秒、90 秒后重试，随后恢复五分钟间隔。重新驻网、换卡及网络变化丢弃旧值。携带当前线路代次的已配对 NAS 可以提前触发，最短间隔 15 秒。两个漫游样本的 ROW_Generic_3GPP 配置没有公布 IMSA，两个归属网样本的 Gen_3GPP 配置返回注册可用。样本不足以推断因果，未切换运营商配置。

通话使用独立 libqmi 共享代理 Voice v02 观察器订阅呼叫和编码事件，仅输出单路通话的时间、方向、承载和编码枚举。忽略多方、未匹配和过期结果。协议字段参考 [Voice v02](https://github.com/bcyj/android_tools_leeco_msm8996/blob/master/qmi/services/voice_service_v02.h)。

验证使用 cargo test -p rustsimhub-core -p rustsimhub-airsim -p rustsimhub-edge，534 通过、6 忽略。cc -DTEST tools/system/speech.c 通过解析、错配与截断回归。真实运营商通话中的承载、编码和长通话质量仍需实测。
