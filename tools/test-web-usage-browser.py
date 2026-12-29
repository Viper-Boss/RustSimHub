# SPDX-License-Identifier: AGPL-3.0-only
"""Use the existing loopback console fixture and synthetic counts in both UIs."""
import os
import re
import sys
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright


def check(browser, origin, width):
    context = browser.new_context(
        viewport={"width": width, "height": 980}, service_workers="block"
    )
    reads = []
    permissions = []
    errors = []

    def route(request):
        url = request.request.url
        if not url.startswith(origin + "/"):
            errors.append("non-fixture URL")
            request.abort()
        elif url == origin + "/api/usage-count/v1":
            assert request.request.method == "POST" and request.request.post_data_json == {}
            reads.append(url)
            request.fulfill(json={"source": "domestic", "counts": [1, 2, 3]})
        elif url == origin + "/api/v2":
            command = request.request.post_data_json["command"]
            if command["op"].startswith("usage_") or command["op"] == "set_nkn_enabled":
                permissions.append((command["op"], command.get("enabled")))
            request.continue_()
        else:
            request.continue_()

    context.route("**/*", route)
    try:
        classic = context.new_page()
        classic.on("pageerror", lambda error: errors.append(str(error)))
        classic.goto(origin + "/classic")
        expect(classic.locator("html")).to_have_attribute("data-page", "login")
        expect(classic.locator("#side-usage [data-count]").first).to_have_text("1")
        toggle = classic.locator("#side-usage [data-count-auto]")
        expect(toggle).to_be_checked()
        toggle.uncheck()
        expect(classic.locator("#side-usage [data-status]")).to_contain_text("已关闭")
        before = len(reads)
        assert before == 1
        classic.reload()
        expect(classic.locator("html")).to_have_attribute("data-page", "login")
        expect(toggle).not_to_be_checked()
        assert classic.evaluate("document.documentElement.scrollWidth <= innerWidth")
        page = context.new_page()
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(origin)
        page.locator("#loginUsername").fill("fixture-owner")
        page.locator("#loginPassword").fill("fixture-password")
        page.locator("#passwordLogin").click()
        page.locator("#page-overview.active .device-hero").wait_for()
        page.evaluate("location.hash='tools'")
        panel = page.locator("#nknToolsCounts")
        enabled = panel.locator("[data-count-auto]")
        expect(enabled).to_be_visible()
        expect(enabled).not_to_be_checked()
        expect(panel.locator("[data-status]")).to_contain_text("自动查询已关闭")
        assert len(reads) == before
        panel.locator("[data-refresh]").click()
        expect(panel.locator("[data-status]")).to_have_text(re.compile("^国内节点"))
        expect(page.locator("#nknTopbarCounts [data-status]")).to_have_text(panel.locator("[data-status]").text_content())
        expect(panel.locator("[data-count]")).to_have_text(["1", "2", "3"])
        assert len(reads) == before + 1
        expect(enabled).not_to_be_checked()
        enabled.check()
        expect(toggle).to_be_checked()
        enabled.uncheck()
        expect(toggle).not_to_be_checked()
        count = len(reads)
        assert permissions == []
        panel.locator("summary").click()
        grant = panel.locator("#usageParticipation")
        for choice in (True, False):
            grant.get_by_role("checkbox").set_checked(choice)
            page.once("dialog", lambda dialog: dialog.accept())
            grant.get_by_role("button", name="保存设备签到选择").click()
            expect(grant.get_by_role("status")).to_contain_text(
                "参与授权已保存" if choice else "不参与的授权已保存"
            )
        expect(enabled).not_to_be_checked()
        assert panel.evaluate("el => el.scrollWidth <= el.clientWidth")
        page.evaluate("location.hash='account'")
        # Logout commits the IndexedDB deletion before reloading. The old
        # document briefly exposes its form, then discards any input.
        with page.expect_event("domcontentloaded"):
            page.locator("#accountLogout").click()
        expect(page.locator("#passwordLogin")).to_be_enabled()
        page.locator("#loginUsername").fill("fixture-owner")
        page.locator("#loginPassword").fill("fixture-password")
        page.locator("#passwordLogin").click()
        expect(page.locator("html")).to_have_attribute("data-session", "signed-in")
        page.evaluate("location.hash='tools'")
        expect(enabled).to_be_visible()
        expect(enabled).not_to_be_checked()
        if not grant.is_visible():
            panel.locator("summary").click()
        grant.get_by_role("button", name="登录并读取上报授权").click()
        expect(grant).to_contain_text("当前不参与安装上报")
        expect(grant.get_by_role("checkbox")).not_to_be_checked()
        assert len(reads) == count
        assert [v for op, v in permissions if op == "usage_participation_set"] == [True, False]
        assert all(op.startswith("usage_participation_") for op, _ in permissions)
        assert panel.evaluate("el => el.scrollWidth <= el.clientWidth") and not errors, errors
        print("PASS usage preferences, Owner opt-out and login in classic and workspace", width)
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
                reply = context.request.post(origin + "/fixture", data={
                    "mode": "ready", "reset": True,
                    "consoleData": {"head": 40, "deleted": [], "visibility": "0", "realm": "fixture", "line": 7}
                })
                assert reply.ok
            finally:
                context.close()
            for width in (320, 390, 1440):
                check(browser, origin, width)


if __name__ == "__main__":
    main()
