# STAT-07 · 确认失败与跨窗口隔离

基线 `3f1a413c442330ccc23aedb90fcace650b8f5988`，固定里程碑 81.5%。使用既有 Rust 统计状态机、Go 定时程序和本地模拟节点。未启用计时器、读取设备身份或连接主网。

## 修复与负对照

- 旧实现先查询节点，准备重发时才复核本地交易。用初始交易的相同回执重启，分别改动窗口、独立统计身份、序号或清掉已尝试交易的摘要。四种输入在修改前均未通过新断言，其中三种再次提交。现在先以原窗口、当前公钥和原序号重建未签名交易，核对固定摘要。四种异常均保持原未决记录，状态为 unknown，节点请求数为零。保留旧版无摘要且无尝试记录的初始格式。
- 按固定 NKN 依赖的 api/common/errcode 与 HTTP JSON-RPC 约定，仅 gettransaction 的 -44001 表示未找到交易。旧实现把节点内部错误也当作未找到，模拟拒绝后错误消耗提交机会。现在 -45001 及通用 RPC 拒绝都返回 node_unavailable，保留待核对交易和次数。不能以此判断链上已失败。
- 分别把 24 小时、30 天、90 天窗口推进到续期边界。边界当天仍有效，跨过一个块且节点离线时没有提交，恢复后只续订对应主题与期限。已有覆盖继续核验迟到结果、时间倒退、重启后限次、失联、取消、默认关闭及三窗口互斥。

## 验证

在 WSL 的离线模块缓存中使用 Go 1.25.7。真实签名流程只使用测试临时目录内生成的统计身份。节点及响应由测试提供。

```sh
cd tools/nkn-usage-checkin
go test -mod=readonly -race -count=1 -timeout=60s -v ./...
go vet -mod=readonly ./...
CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go test -c -mod=readonly -o "$OUT/checkin-arm64.test" .
qemu-aarch64 "$OUT/checkin-arm64.test" -test.v
cd ../..
cargo test --offline --locked --all-features -p rustsimhub-usage-stats
```

Go 竞态和 ARM64 模拟分别 18 项通过，vet 通过。Rust 独立网络空间 102 项通过。上述结果不重复计入全工作区测试。STAT-08 的真实 NKN 试验需另外安排。
