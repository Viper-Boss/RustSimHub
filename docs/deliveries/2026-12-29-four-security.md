# SEC-05 · ARM64 依赖、通告和许可证清单

本次按“可追踪 SBOM 和许可证清单”交付。基础输入为主线 `131ea1bec57bb5dadef5506a079aa4fec801c379`。范围是下列构建样本。没有签发固件，未取得设备的运行时文件。[证据清单](../dependencies/arm64-evidence.json) 的 `release_approved` 固定为 false。安全通告处置、发布时提供的完整版权材料和最终签认保留在 SEC-07。

## 如何核查一个组件

1. [ARM64 锁定清单](../dependencies/arm64-inventory.json) 给出两个 Cargo 入口的默认平台元数据、版本、声明许可和来源，含 349 项，其中 25 项工作区包。复算 324 个上游 .crate 的 SHA-256，按包名和版本检索 `rust_texts`。包括内嵌在 bech32 源码中的声明和 LICENSES 子目录。该列表可能包含构建或测试依赖，不能直接作为每个可执行文件的静态链接表。
2. 对未附独立文本的包，按归档内 .cargo_vcs_info.json 的完整提交查找[上游许可证](../dependencies/rust-license-sources.json)，从固定提交取回文件并重算摘要。322 项有文本或源码中的许可段落可追溯。intl_pluralrules 7.0.2、io_tee 0.1.1 只取得 Cargo 声明和上游位置，`rust_declaration_only` 保留这两项。发行前需补齐所选许可及所需声明。
3. 四份 go.mod 共 38 个不同条目。一个工作区本地替换单列，37 份外部模块按归档路径和内容重算 Go h1，逐个提取通知文件摘要。使用 `go version -m` 复核 ARM64 二进制。签到程序 Go 1.25.7 链接 37 个外部模块，受管引擎 Go 1.27.3 链接 16 个，受限启动程序没有外部依赖。三处本地修改依赖单列，不用公开模块和校验代替补丁。后两件采用 [NKN-10 已复核的构建](2026-12-29-five-release.md)，保留其准备时的基线和输入清单摘要。该次准备包含同一批引擎修改，程序不声称与本次主线重新构建逐字节相同。
4. 重建主线八件 ARM64 程序，含两个板型的更新器。用 readelf 静态读取 11 件程序的直接 NEEDED，按 `runtime_bindings` 查到 [Debian 锁](../../firmware/base-system.lock.json) 中的包版本、来源、包摘要和版权文件。按锁下载 libasound2t64、libc6、libgcc-s1 和版权文件所在的 gcc-14-base，校验 SHA-256 后只读包内文件。ALSA 的动态依赖和随附的 [Opus 声明](../../licenses/Opus-COPYING.txt) 分开核对。未验证任意动态加载的插件和目标设备实际安装版本。
5. RustSimHub 保留 [AGPL-3.0-only](../../LICENSE) 和[复用说明](../../NOTICE.md)。提供修改版网络服务时需向远程交互用户提供对应源码入口，交付二进制时需一并准备相应源码、补丁、构建与安装资料及第三方声明。NKN 引擎、启动程序和签到工具包含 Go 实现。交付需保留实际生成的 Go 运行库与各模块通知、上游许可及变更信息，不用摘要替代许可正文。内核与各原装模块的来源和许可见 [UPD-07](2026-12-29-four-kernel.md)。

## 版本通告筛查

使用 [OSV 数据导出](https://google.github.io/osv.dev/data/) 的 [crates.io](https://osv-vulnerabilities.storage.googleapis.com/crates.io/all.zip) 与 [Go](https://osv-vulnerabilities.storage.googleapis.com/Go/all.zip) 快照。仅下载公开数据库，版本匹配在本地完成。以证据中的快照 SHA-256、记录数和最后修改时间标识本次输入，最新导出会滚动。按 [OSV 格式](https://ossf.github.io/osv-schema/) 排除撤回记录，匹配明确列举的版本和 SemVer 区间，无法判定的范围进入 review。

- Rust 库 3,373 条，16 组版本与通告 ID 匹配。
- Go 库 10,292 条，含两个标准库版本，共 71 组匹配，41 组需要人工核查。
- 数量含不同来源别名、同一通告的不同版本以及可能未链接的声明依赖，不是漏洞数。按清单中的组件、版本和 ID 逐项定位。SEC-07 需优先复核实际链接的运行库和引擎模块，处理上游更新、可达性与两个文本缺口，再复建并复筛。没有用缺少通告、缺少文本或区间未知得出通过结论。

## 复验

使用 Linux、Python 3.11 以上、Cargo 缓存、Go 模块缓存与 dpkg-deb、readelf。INPUTS 内放入上述两个导出文件，分别命名为 osv-crates.io.zip 和 osv-Go.zip，四个 Debian 包命名为包名.deb。根据上游许可证索引将原文放在 INPUTS/license-cache4/包名-版本/上游路径。ARM 目录含同源 source.tar、public 和 resident，USAGE 是 tools/nkn-usage-checkin/build.py 的输出，MANAGED 为受管 SDK 的构建目录。工具只接收本地受控构建输入。

```sh
python3 -B tools/dependencies/arm_inventory.py
python3 -B tools/dependencies/arm_evidence.py --arm "$ARM" --usage "$USAGE" \
  --managed "$MANAGED" --inputs "$INPUTS" --cargo-cache "$CARGO_ARCHIVES" \
  --go-cache "$CHECKIN_MOD_CACHE" --go-cache "$GOMODCACHE" > "$OUT"
cmp "$OUT" docs/dependencies/arm64-evidence.json
python3 -B -m unittest discover -s tools/dependencies -p 'test*.py'
```

同输入重算一致。Windows 下既有符号链接测试无创建权限，WSL 下全套 14 项通过。首次交叉构建复用旧 CMake 目录时 Opus 安装路径错误被普通用户权限拒绝，重新配置后在交叉构建目录内完成，无系统安装。
