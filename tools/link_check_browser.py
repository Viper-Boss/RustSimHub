# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the signed-in network page of the local console fixture only."""
import os
from pathlib import Path

from playwright.sync_api import expect


def check_link_check(page):
    assert page.url.startswith("http://127.0.0.1:") and page.url.endswith("#network")
    panel = page.locator("#linkCheck")
    summary = panel.locator("summary")
    details = panel.locator("details")
    attempted = []

    def observe(request):
        if request.method == "POST" and request.url.endswith("/api/v2"):
            command = request.post_data_json.get("command", {})
            attempted.append(command.get("op", ""))

    page.on("request", observe)
    try:
        expect(summary).to_be_visible()
        expect(summary).to_contain_text("Wi-Fi 已连接")
        assert not details.evaluate("node => node.open")
        summary.press("Enter")
        statuses = panel.locator(".lc-status")
        expect(statuses).to_have_text(["设备已响应", "已连接", "上游未知", "卡已就绪", "未报告"])
        expect(panel.locator(".lc-footer")).to_contain_text("未测试外网")
        assert panel.evaluate("""node => [...node.querySelectorAll('*')].every(el =>
            !el.clientWidth || el.scrollWidth <= el.clientWidth + 1)""")
        assert not panel.locator("input,select,form").count()
        shot = os.environ.get("RSH_DESK_SHOTS")
        if shot:
            folder = Path(shot)
            folder.mkdir(exist_ok=True, parents=True)
            panel.screenshot(path=folder / f"link-check-{page.viewport_size['width']}.png",
                             animations="disabled")
        for label, target in [
            ("管理 Wi-Fi", ".wifi-card"),
            ("流量限额", "#cellularStatus"),
            ("访问路径", ".path-card"),
            ("网络接口", ".network-details-card"),
        ]:
            panel.get_by_role("button", name=label, exact=True).click()
            page.wait_for_function(
                "s => document.activeElement === document.querySelector(s).closest('.card')", arg=target)
            assert details.evaluate("node => node.open")
        panel.get_by_role("link", name="查看 SIM", exact=True).click()
        expect(page.locator("#page-sim")).to_be_visible()
        page.evaluate("location.hash = 'network'")
        expect(panel).to_be_visible()
        panel.get_by_role("link", name="USB 供网设置", exact=True).click()
        expect(page.locator("#page-settings")).to_be_visible()
        expect(page.locator(".usb-share-card")).to_be_focused()
        page.evaluate("location.hash = 'network'")
        expect(panel).to_be_visible()
        summary.click()
        assert not details.evaluate("node => node.open")
        assert not any(op.startswith(("set_", "prepare_", "submit_", "network_test", "wifi_scan",
                                      "usb_share_set", "wifi_trial")) for op in attempted), attempted
    finally:
        page.remove_listener("request", observe)
