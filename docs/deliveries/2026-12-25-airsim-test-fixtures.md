# AirSIM 测试夹具复核

按主线 `96aa4e86937e2cd25c193937209e95bc6851f5ba` 核对了 13 条扫描结果。12 条涉及合成请求中固定或按计数器生成的 nonce，1 条涉及测试失败时的诊断输出。三个模块均受 `#[cfg(test)]` 限制。这批样本中未发现真实凭据。

模拟手机为每次控制请求和新音频连接生成独立的随机值。回执测试使用该次请求的实际值，重放测试仍重复使用同一条已签名请求。保留 AirSIM 0.9.12 上游固定报文和验签断言，另行校验动态生成的报文格式与签名。拒绝用例在失败时仅报告用例名或索引。

仅修改测试代码。生产协议、发布依赖和扫描规则均保持原样。

## 本地复验

- `cargo fmt --all -- --check` 通过。
- `cargo clippy --offline --locked --all-targets --all-features -p rustsimhub-core -p rustsimhub-airsim -- -D warnings` 通过。
- `cargo test --locked --offline -p rustsimhub-core -p rustsimhub-airsim --all-features` 通过 541 项，按测试配置跳过 12 项。

GitHub 复扫与设备验收另行记录。固定里程碑维持 81.5%。
