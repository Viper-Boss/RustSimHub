# SPDX-License-Identifier: AGPL-3.0-only
"""Check the signed-in phone workspace of the loopback console fixture."""
from playwright.sync_api import expect


def check_call_library(page, contact_name=None):
    assert page.url.startswith("http://127.0.0.1:") and page.url.endswith("#phone")
    find = page.locator
    library = find("#callLibrary")
    search = library.locator("input")
    rows = find("#callHistory [data-call-detail]")
    labels = find("#callHistory [data-call-select]")
    tools = find("#phoneRecordTools")
    was_open = tools.evaluate("el => el.open")
    initial = [dict(id=f"00000000-0000-4000-8002-{i:012}", line=7, number=f"55501{i:02}",
                    direction=1 if i % 2 == 0 else 2, missed=i in (2, 16),
                    state="active" if i == 0 else "ended") for i in range(17)]
    initial[2]["ended_at"] = 1750000000
    actions = []
    batches = []
    realm = "00000000-0000-4000-8002-000000000099"

    def fixture(route):
        request = route.request.post_data_json
        command = request["command"]
        op = command["op"]
        if op in ("clear_call_history", "delete_call_history", "notification_read", "prepare_call", "submit_call"):
            actions.append(op)
            route.abort()
        elif op == "calls_recent":
            more = command.get("before")
            rows = initial[16:] if more else initial[:16]
            result = dict(calls=[{k: v for k, v in row.items() if k != "number"} for row in rows],
                          total=17, number_lookup_api=True, cursor=dict(db_epoch=realm, seq="1" if more else "2"))
            route.fulfill(json=dict(protocol=2, id=request["id"], result=result))
        elif op == "call_numbers":
            records = command["records"]
            assert command["db_epoch"] == realm and 1 <= len(records) <= 16
            by_id = {row["id"]: row["number"] for row in initial}
            assert all(r == dict(id=r["id"], line=7) for r in records)
            batches.append(len(records))
            result = dict(db_epoch=realm, records=[dict(r, number=by_id[r["id"]]) for r in records])
            route.fulfill(json=dict(protocol=2, id=request["id"], result=result))
        else:
            route.fallback()

    def kind(value):
        return library.locator(f'[data-call-kind="{value}"]')

    def refresh():
        find("#refreshButton").evaluate("button => button.click()")

    def check_width():
        overflow = library.evaluate("""el => [el, ...el.querySelectorAll('button, .call-filters, .call-types, .call-filter-summary')]
            .filter(node => node.clientWidth && node.scrollWidth > node.clientWidth + 1)
            .map(node => [node.className, node.scrollWidth, node.clientWidth])""")
        assert not overflow, overflow
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")

    page.route("**/api/v2", fixture)
    try:
        refresh()
        expect(rows).to_have_count(16)
        expect(library).to_contain_text("已加载 16 / 17 条")
        check_width()
        kind("in").click()
        expect(rows).to_have_count(8)
        kind("out").click()
        expect(rows).to_have_count(8)
        kind("missed").click()
        expect(rows).to_have_count(1)
        expect(rows).to_contain_text("结束 2025/")
        if contact_name:
            search.fill(contact_name)
            expect(rows).to_have_count(1)
            expect(rows).to_contain_text(contact_name)
        search.fill("５５５-０１１６")
        search.press("Enter")
        expect(rows).to_have_count(0)
        expect(library).to_contain_text("暂无匹配")
        check_width()
        find("#moreCalls").click()
        expect(rows).to_have_count(1)
        expect(rows).to_contain_text("5550116")
        expect(find("#moreCalls")).to_be_hidden()
        search.fill("")
        expect(rows).to_have_count(2)
        refresh()
        expect(rows).to_have_count(2)
        expect(kind("missed")).to_have_attribute("aria-pressed", "true")
        tools.evaluate("el => el.open = true")
        find("#callSelect").click()
        expect(search).to_be_disabled()
        expect(kind("all")).to_have_attribute("aria-pressed", "true")
        expect(library.locator("[data-call-kind]:enabled")).to_have_count(0)
        expect(labels).to_have_count(16)
        expect(rows).to_have_count(1)
        find("#callAllShown").click()
        expect(find("#callHistory [data-call-select]:checked")).to_have_count(16)
        expect(library).to_contain_text("已选 16 条")
        check_width()
        find("#callSelect").click()
        expect(search).to_be_enabled()
        expect(rows).to_have_count(17)
        search.fill("5550102")
        expect(rows).to_have_count(1)
        library.locator(".call-filter-reset").click()
        expect(search).to_be_focused()
        expect(rows).to_have_count(17)
        assert not actions, actions
        assert batches == [16, 1], batches
    finally:
        page.unroute("**/api/v2", fixture)
        tools.evaluate("(el, open) => el.open = open", was_open)
    refresh()
    expect(rows).to_have_count(2)
    print("PASS call history search, paging, classification, selection and reset", page.viewport_size["width"])
