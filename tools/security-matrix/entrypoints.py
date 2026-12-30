#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Inventory drift check for the offline review, independent of runtime authorization."""
from pathlib import Path
import argparse
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
REPORT = ROOT / "docs/security/entrypoints-20261229.md"
# Groups describe the admission boundary; each operation still checks its own ACL.
GROUPS = [
    ("卡内短信与基础通讯录", "SimRecords", "SimRecords", "仅设备网页 Owner，校验当前线路和卡片，修改或删除还须匹配记录版本，无发送接口"),
    ("设备管理页 · 统计参与与收据", "UsageParticipationStatus", "UsageStatsQuery", "Owner 授权与请求绑定，禁用后不以旧代次发起新请求"),
    ("更新管理页", "SubmitUpdateUpload", "UpdatePreferences", "Owner 的预览、提交和回执分离，版本与磁盘检查另行执行"),
    ("远程连接管理页", "NknStatus", "SetNknEnabled", "按能力及 Owner 代次核对，关闭不能从旧请求恢复"),
    ("恢复钥匙管理", "RecoveryGrant", "RecoveryRequest", "recent Owner 和代次，按钥匙撤销"),
    ("发现与只读公钥", "Identity", "Identity", "公开设备公钥不赋予会话"),
    ("短信转发页", "ForwardingStatus", "ForwardingHistoryRequest", "读取和写入分开，配置或测试须核对 Owner、回执与服务代次"),
    ("控制台与预付费提醒", "ConfigurationIndicator", "PrepaidReset", "会话、通知来源与卡代次，配置重置另验权限"),
    ("NAS 兼容调用", "BindLegacy", "LegacyRead", "Owner 管理绑定，仅读已授予部分，撤销后旧绑定失效"),
    ("首次设置、登录及续期", "SetupChallenge", "RenewSession", "分流可信设置与现有身份，挑战只用一次，撤销后不可续期"),
    ("状态与 SIM 管理页", "Health", "SetDeviceBadge", "状态和敏感设置分权，换卡、撤销或身份变更时重新核验"),
    ("设备和网络页", "LineStatus", "SetWifiPreference", "按状态、诊断或网络管理权限读取，偏好写入另验版本"),
    ("热点向导", "SetupApStatus", "SetupApWifiCommitStatus", "绑定配置会话及试连操作，取消或到期退出"),
    ("网络设置", "NetworkDiagnostics", "WifiCancel", "网络管理权限和指定线路，限额及数据开关核验授权和请求"),
    ("短信提交", "PrepareSms", "SmsOperation", "sms.send，绑定身份、线路和操作号，未知先查询"),
    ("收件箱和回收站", "Inbox", "InboxEvents", "sms.read，当前卡搜索另验 status.read，管理操作单独验权"),
    ("历史导入视图", "HistorySources", "RevokeHistory", "独立历史授权，撤销后重新读取权限"),
    ("通话列表及记录", "Calls", "CallStatus", "calls.read，清理另验 Owner，取号核对库与线路"),
    ("通话控制与媒体代理", "PrepareCall", "CheckMediaLease", "calls.control 和媒体授权分离，票据与租约失效即停"),
    ("配对、蓝牙和 USB 供网", "OpenPairing", "BluetoothModeSet", "设备状态与 Owner 写操作分权，切换代次或关闭后失效"),
    ("座机配置及话机代理", "SipStatus", "SipAgent", "Owner 管理账号，分机线路与通话授权单独检查"),
    ("AirSIM 和 NAS 代理", "AirsimStatus", "NasBluetooth", "管理、配对与设备命令分离，按对端绑定、代次、媒体租约撤销"),
    ("客户端登记", "PendingPairings", "Revoke", "申请无业务权限，Owner 批准或撤销，重新核对代次"),
]


def source(name):
    return (ROOT / name).read_text("utf-8")


def inventory():
    block = source("crates/wire/src/auth.rs").split("pub enum AuthCommand {", 1)[1].split("\n}", 1)[0]
    names = re.findall(r"^    ([A-Z]\w*)", block, re.M)
    groups, used = [], []
    for label, first, last, note in GROUPS:
        entries = names[names.index(first):names.index(last)+1]
        if not entries:
            raise ValueError(label)
        groups.append(f"| {label} | {note} | " + "、".join(f"\x60{n}\x60" for n in entries) + " |")
        used += entries
    if used != names or len(set(names)) != len(names):
        raise ValueError("unclassified or repeated AuthCommand")
    edge = source("crates/edge/src/linux.rs")
    routes = re.findall(r"\.route\(\s*([^,]+),\s*([\w:]+)\(", edge)
    if len(routes) != edge.count(".route("):
        raise ValueError("unclassified Edge route")
    entries = []
    for path, handler in routes:
        if "::" in path:
            module, symbol = path.split("::")
            code = source(f"crates/edge/src/linux/{module}.rs")
            path = re.search(rf'const {symbol}: &str = "([^"]+)"', code)[1]
        else:
            path = path.strip('"')
        entries.append(f"- \x60{path}\x60 ({handler})")
    units = sorted(subprocess.check_output(
        ["git", "ls-files", "firmware/system/*.service"], cwd=ROOT, text=True).splitlines())
    if not units or not routes:
        raise ValueError("missing route or service inventory")
    lines = ["# 受限入口与撤销对照", "",
             "生成命令为 \x60python tools/security-matrix/entrypoints.py --write\x60。默认只检查变更。"
             "按协议声明顺序列出调用方与权限组，权限细节见[接口矩阵](interface-inventory.md)和"
             "[本轮复核](../deliveries/2026-12-29-offline-security.md)。这是源码快照，未启用的候选也在表中。", "",
             f"## Core 命令（{len(names)}）", "",
             "| 调用方 | 权限边界及失效条件 | 命令 |", "|---|---|---|", *groups, "",
             "## Edge 路由（含静态页面）", "", *entries, "",
             "## 固件服务声明", "",
             "清单包括基础单元和可选覆盖。运行用户、能力、允许写入路径和启动命令以各单元及产品覆盖为准。", ""]
    for name in units:
        config = source(name).splitlines()
        fields = [x for x in config if x.startswith(("User=", "CapabilityBoundingSet=", "ReadWritePaths="))]
        lines.append(f"- [{name}](../../{name}) " + " ".join(f"\x60{x}\x60" for x in fields))
    return "\n".join(lines).rstrip().replace(" \n", "\n") + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    data = inventory().encode()
    if args.write:
        REPORT.write_bytes(data)
    elif REPORT.read_bytes() != data:
        raise SystemExit("review new entries before refreshing the inventory")
    print("Entry inventory checked")
