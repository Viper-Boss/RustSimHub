# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the real workspace with loopback-only, synthetic Owner reports."""
import json
import os
from pathlib import Path
import sys
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright


def check(browser, origin, width):
    context = browser.new_context(viewport={"width": width, "height": 1050}, service_workers="block")
    context.add_init_script("""
        window.fixtureCopies = [];
        Object.defineProperty(navigator, 'clipboard', {value: {writeText: async data => {
            if (window.blockCopy) throw Error('SYNTHETIC_PRIVATE');
            window.fixtureCopies.push(data);
        }}});
    """)
    calls, errors = [], []
    sample = dict(contract=1, source="engine", generation=7, age_ms=12, enabled="on",
                  service="running", path="relay", dht="unknown", rx_bytes="18446744073709551615",
                  tx_bytes="1536", peer_count=1, rtt_ms=26, last_error=None)

    def intercept(route):
        url = route.request.url
        if not url.startswith(origin + "/"):
            errors.append("non-fixture request")
            route.abort()
            return
        if url == origin + "/api/v2":
            req = route.request.post_data_json
            op = req["command"]["op"]
            if "nkn" in op:
                calls.append(op)
                if op != "nkn_status":
                    errors.append("unexpected NKN operation")
                    route.abort()
                    return
                provider = dict(contract=1, core_instance="a" * 64, supervisor_state="ready",
                                owners=dict(manual=True, remote=False, statistics=False), root_generation=7,
                                original_process_exit_verified=False, status=dict(sample, sequence=len(calls)))
                result = dict(available=True, configuration_api=True, remote_control_supported=False,
                              revision="0", provider=provider)
                route.fulfill(json=dict(protocol=2, id=req["id"], result=result))
                return
        route.continue_()

    context.route("**/*", intercept)
    try:
        page = context.new_page()
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.goto(origin)
        page.locator("#loginUsername").fill("fixture-owner")
        page.locator("#loginPassword").fill("fixture-password")
        page.locator("#passwordLogin").click()
        page.locator("#page-overview.active .device-hero").wait_for()
        page.evaluate("location.hash='tools'")
        panel = page.locator("#nknControls")
        read = panel.get_by_role("button", name="只读核对引擎状态")
        diagnose = panel.get_by_role("button", name="一键诊断并复制")
        path = panel.locator(".nkn-link")
        rx = panel.locator('[data-nkn-metric="rx_bytes"]')
        expect(read).to_be_visible()
        expect(rx).to_have_text("未知")
        assert calls == []
        read.click()
        expect(path).to_have_text("中继")
        expect(panel.locator(".nkn-service")).to_contain_text("DHT 未知")
        expect(panel.locator(".nkn-metrics dd")).to_have_text(["16 EiB", "1.5 KiB", "26 ms", "1"])
        expect(panel.get_by_role("button", name="请求开启远程功能")).to_be_disabled()
        panel.locator("summary").click()
        expect(panel.locator(".nkn-facts")).to_contain_text("18446744073709551615 B")
        expect(panel.locator(".nkn-facts")).to_contain_text("不代表用户数")
        for theme in ("light", "arctic", "ember", "violet", "rose", "porcelain", "dark"):
            page.evaluate("theme => document.documentElement.dataset.theme=theme", theme)
            assert panel.evaluate("""el=>[el, ...el.querySelectorAll('dd,p,button')].every(
                item => item.scrollWidth <= item.clientWidth + 1)"""), (width, theme)
            assert panel.locator("button:visible").evaluate_all("""items => items.length > 0 &&
                items.every(item => item.offsetWidth >= 44 && item.offsetHeight >= 44)"""), (width, theme)
        if os.getenv("RSH_NKN_CAPTURE"):
            panel.locator("summary").click()
            panel.screenshot(path=str(Path(os.environ["RSH_NKN_CAPTURE"]) / f"nkn-{width}.png"))
        assert calls == ["nkn_status"]
        diagnose.click()
        expect(panel.get_by_role("status")).to_contain_text("已复制脱敏")
        copies = page.evaluate("window.fixtureCopies")
        assert len(copies) == 1 and calls == ["nkn_status"] * 2
        report = json.loads(copies[0])
        assert report["status"]["rx_bytes"] == sample["rx_bytes"]
        assert report["status"]["rtt_ms"] == 26 and report["public_connectivity_verified"] is False
        assert all(key not in copies[0] for key in ("aaaaaaaa", "token", "core_instance", "endpoint"))
        page.evaluate("window.blockCopy=true")
        sample.update(path="direct", dht="connected", rtt_ms=None, rx_bytes="0")
        diagnose.click()
        expect(panel.get_by_role("status")).to_contain_text("手动复制")
        expect(path).to_have_text("直连")
        expect(rx).to_have_text("0 B")
        expect(panel.locator(".nkn-service")).to_contain_text("DHT 已连接")
        fallback = panel.locator(".nkn-copy")
        assert json.loads(fallback.input_value())["status"]["rtt_ms"] is None
        sample.update(path="offline", dht="disconnected", peer_count=0, last_error="engine_unavailable")
        read.click()
        expect(path).to_have_text("不可达")
        expect(panel.locator(".nkn-guidance")).to_have_text("引擎不可用")
        expect(fallback).to_be_hidden()
        assert fallback.input_value() == ""
        sample["last_error"] = "SYNTHETIC_PRIVATE"
        diagnose.click()
        expect(rx).to_have_text("未知")
        expect(panel.get_by_role("status")).to_contain_text("未返回可核验")
        assert "SYNTHETIC_PRIVATE" not in panel.inner_text() and len(page.evaluate("window.fixtureCopies")) == 1
        sample.update(path="relay", last_error=None, age_ms=3900, peer_count=1)
        diagnose.click()
        expect(path).to_have_text("中继")
        expect(fallback).to_be_visible()
        expect(path).to_have_text("已过期", timeout=4500)
        expect(rx).to_have_text("未知")
        expect(fallback).to_be_hidden()
        expect(panel.get_by_role("status")).to_contain_text("诊断已过期")
        expect(panel.get_by_role("button", name="释放手动运行请求")).to_be_disabled()
        assert calls == ["nkn_status"] * 6 and not errors, errors
        page.evaluate("location.hash='account'")
        page.locator("#accountLogout").wait_for()
        page.evaluate("location.hash='tools'")
        expect(path).to_have_text("待核对")
        assert calls == ["nkn_status"] * 6
        print("PASS NKN status, privacy, fallback, expiry and passive navigation", width)
    finally:
        context.close()


def main():
    origin = sys.argv[1]
    parsed = urlsplit(origin)
    assert parsed.scheme == "http" and parsed.hostname == "127.0.0.1" and parsed.port
    with sync_playwright() as playwright:
        with playwright.chromium.launch(
            executable_path=os.getenv("WEB3_WEB_CHROMIUM"), headless=True
        ) as browser:
            context = browser.new_context()
            try:
                response = context.request.post(origin + "/fixture", data={
                    "mode": "ready", "reset": True,
                    "consoleData": {"head": 40, "deleted": [], "visibility": "0", "realm": "fixture", "line": 7}
                })
                assert response.ok
            finally:
                context.close()
            for width in (320, 390, 1440):
                check(browser, origin, width)


if __name__ == "__main__":
    main()
