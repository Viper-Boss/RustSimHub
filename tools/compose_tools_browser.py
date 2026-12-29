# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the editor in the signed-in, synthetic loopback workspace."""
from urllib.parse import urlsplit

from playwright.sync_api import expect


def check_compose_tools(page):
    """Start on Messages with a fresh draft and no pending operation."""
    assert urlsplit(page.url).hostname == "127.0.0.1"
    viewport = page.viewport_size
    theme = page.locator("html").get_attribute("data-theme")
    modal = page.locator("#composeModal")
    body = page.locator("#smsBody")
    root = page.locator("#composeTools")
    toggle = root.locator("#composePhrasesToggle")
    save = root.locator("#composePhraseSave")
    rows = root.locator(".compose-phrase")
    status = root.locator(".compose-phrase-status")
    expect(modal).to_be_hidden()
    expect(body).to_have_value("")
    expect(page.locator("#smsRecipient")).to_have_value("")
    page.locator("#composeButton").click()
    expect(toggle).to_be_enabled()
    expect(root.locator("#composePhrases")).to_be_hidden()
    for text, parts, used, capacity in (
        ("A"*160, 1, 160, 160), ("^"*81, 2, 10, 153),
        ("汉"*71, 2, 4, 67), ("🙂"*36, 2, 6, 67),
    ):
        body.fill(text)
        expect(root.locator("strong")).to_contain_text(f"约 {parts} 段")
        assert root.locator("progress").evaluate("p => [p.value,p.max]") == [used, capacity]
    phrase = "模拟短语🙂\n<em>文本</em>"
    body.fill(phrase)
    toggle.click()
    expect(save).to_be_enabled()
    expect(rows).to_have_count(0)
    save.click()
    expect(rows).to_have_count(1)
    expect(save).to_be_disabled()
    assert rows.locator("bdi").text_content() == phrase
    assert rows.locator("em").count() == 0
    modal.locator('[aria-label="关闭"]').click()
    expect(rows).to_have_count(0)
    page.locator("#composeButton").click()
    expect(body).to_have_value(phrase)
    expect(toggle).to_have_attribute("aria-expanded", "false")
    toggle.click()
    expect(rows).to_have_count(1)
    body.fill("汉"*1366)
    expect(root.locator("strong")).to_contain_text("超出 2 字节")
    expect(save).to_be_disabled()
    rows.locator(".compose-insert").click()
    expect(status).to_contain_text("正文已保留")
    expect(body).to_have_value("汉"*1366)
    try:
        if viewport:
            page.set_viewport_size({"width": 320, "height": 760})
        for name in ("dark", "arctic", "ember", "violet", "rose", "porcelain"):
            page.locator("html").evaluate("(el,name) => el.dataset.theme = name", name)
            assert root.evaluate("""root => {
                const dialog = root.closest('.modal');
                const bounds = dialog.getBoundingClientRect();
                const sizes = [...root.querySelectorAll('button')].map(b => b.getBoundingClientRect());
                return dialog.scrollWidth <= dialog.clientWidth + 1 &&
                    root.scrollWidth <= root.clientWidth + 1 &&
                    sizes.every(b => b.width >= 44 && b.height >= 44 &&
                        b.left >= bounds.left && b.right <= bounds.right);
            }"""), name
    finally:
        page.locator("html").evaluate("(el,name) => el.dataset.theme = name", theme)
        if viewport:
            page.set_viewport_size(viewport)
    body.fill("甲乙丙")
    body.evaluate("el => el.setSelectionRange(0,2)")
    rows.locator(".compose-insert").click()
    expect(body).to_have_value("甲乙"+phrase+"丙")
    expect(body).to_be_focused()
    expect(page.locator("#smsCount")).to_have_text(str(len(body.input_value().encode("utf-8"))))
    expect(page.locator("#smsRecipient")).to_have_value("")
    expect(page.locator("#sendSms")).to_be_disabled()
    toggle.click()
    expect(rows).to_have_count(1)
    # A previous test may have stubbed confirm. Scope the answer to this deletion.
    rows.locator(".compose-remove").evaluate("""button => {
        const previous = window.confirm;
        try {
            window.confirm = question => question === '从当前浏览器删除这条常用语？';
            button.click();
        } finally { window.confirm = previous; }
    }""")
    expect(status).to_have_text("已删除")
    expect(rows).to_have_count(0)
    expect(body).to_have_value("甲乙"+phrase+"丙")
    body.fill("")
    modal.locator('[aria-label="关闭"]').click()
    expect(modal).to_be_hidden()
    print("PASS SMS estimates, scoped phrases, caret insertion and 320px six-theme layout")
