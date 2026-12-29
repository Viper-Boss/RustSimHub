# SPDX-License-Identifier: AGPL-3.0-only
"""Production controls, synthetic records only. No modem or remote requests."""
import os
from pathlib import Path

from playwright.sync_api import expect

REALM = "00000000-0000-4000-8000-000000000010"
SAMPLE = [
    ("5550102", "明天九点在北门集合，返程车票已经订好了。"),
    ("5550104", "车票订单已更新。请在出发前确认乘车人信息，记得带好证件。"),
    ("5550102", "已收到车票，周五见！"),
    ("5550103", "上周的车票报销已完成。"),
    ("5550101", "早上好 <b>车票</b>，请确认行程。"),
    ("5550102", "已出发。"),
]


def verify_communications(page, width):
    assert page.url.startswith("http://127.0.0.1:")
    shot = os.environ.get("RSH_DESK_SHOTS")
    page.set_default_timeout(6500)
    page.evaluate("theme => document.documentElement.dataset.theme=theme",
                  {320:'dark',390:'violet',960:'arctic',1440:'porcelain',1536:'rose',2400:'ember'}.get(width,'dark'))
    log = []
    def shot_of(name):
        overflow = page.evaluate("""() => [...document.querySelectorAll('.modal-backdrop.open:not([inert]) .modal, .modal-backdrop.open:not([inert]) .desk-results, .modal-backdrop.open:not([inert]) #contactRows, .modal-backdrop.open:not([inert]) #archivePreview')]
          .filter(n=>n.clientWidth&&n.scrollWidth>n.clientWidth+1).map(n=>[n.id,n.className,n.scrollWidth,n.clientWidth])""")
        assert not overflow, (width,name,overflow)
        if shot:
            page.wait_for_timeout(300)
            folder = Path(shot)
            folder.mkdir(exist_ok=True, parents=True)
            page.screenshot(path=folder / f"{name}-{width}.png",animations='disabled')

    def summary(i):
        sender, text = SAMPLE[i]
        return dict(id=f"00000000-0000-4000-8001-{i:012}",line=7,binary=False,read=False,
                    display=dict(timestamp=f"2026-12-{24-i}T09:15:00+08:00",preview=text,sender=sender))

    def network(route):
        req = route.request.post_data_json
        command = req.get("command", {})
        op = command.get("op")
        log.append(op)
        if op == "inbox_recent":
            data = dict(messages=[summary(i) for i in range(len(SAMPLE))],cursor=dict(db_epoch=REALM,seq="10"),
                        total=len(SAMPLE),visibility_seq="0")
        elif op == 'sms_search':
            q = command["query"]
            assert command.get("token")
            term = q["term"]
            if term == "已过期":
                data = dict(error="records_changed")
            elif term == "拒绝":
                data = dict(error="denied")
            else:
                matches = [i for i,(sender, text) in enumerate(SAMPLE) if
                           (sender == term if q['field']=='exact_sender' else
                            term in {'body':text,'sender':sender,'any':sender+text}[q['field']])]
                before = q.get('before')
                if before:
                    assert before == dict(db_epoch=REALM,seq="12") and q['visibility_seq'] == "0"
                    matches = matches[3:]
                data = dict(messages=[summary(i) for i in matches[:3]],has_more=len(matches)>3,
                            cursor=dict(db_epoch=REALM,seq="12" if not before else "8"),visibility_seq="0")
        elif op == 'sms_detail':
            i = int(command['sms_id'].split('-')[-1])
            row = summary(i)
            data = dict(summary=row,sender=row['display']['sender'],timestamp=row['display']['timestamp'],
                        text=SAMPLE[i][1],data=[])
        else:
            route.fallback()
            return
        route.fulfill(json=dict(protocol=2,id=req['id'],result=data))

    page.route("**/api/v2",network)
    find = page.locator
    try:
        page.evaluate("location.hash = 'messages'")
        find("#page-messages.active").wait_for()
        find("#messageList [data-message]").first.wait_for(state='attached')
        find("[data-refresh-page]").first.evaluate('el=>el.click()')
        page.wait_for_function("() => document.querySelector('#messageList').textContent.includes('5550102')")
        find("#smsBook").click()
        find("#contactNew").click()
        find("#contactName").fill("周宁")
        find("#contactTel").fill("555-0102")
        find("#saveFavorite").click()
        expect(find("#contactRows")).to_contain_text("周宁")
        find("#bookFile").set_input_files(dict(name="local.vcf", mimeType="text/vcard",
            buffer="".join(f"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{name}\r\nTEL:{number}\r\nEND:VCARD\r\n"
                          for name,number in [("同事 · 小林","5550101"),("工作室","5550103"),("行程通知","5550104"),("重复","5550102")]).encode()))
        expect(find("#bookPreviewTitle")).to_contain_text("3 个号码")
        find("#bookConfirm").click()
        expect(find("#contactRows .book-row")).to_have_count(4)
        shot_of("contacts")
        find("#contactFilter").fill("周")
        expect(find("#contactRows .book-row")).to_have_count(1)
        find("[data-close=contactsModal]").click()
        find("#messageSearch").fill("周宁")
        expect(find("#messageList [data-message]")).to_have_count(3)
        find("#messageSearch").fill("车票")
        assert not log.count('sms_search')
        find("#messageSearch").press('Enter')
        results = find("#archiveHits .desk-hit")
        expect(results).to_have_count(3)
        assert log.count('sms_search') == 1
        find("#archiveMore").click()
        expect(results).to_have_count(5)
        results.nth(1).click()
        expect(find("#archivePreview .desk-body")).to_contain_text("车票订单")
        assert find("#archivePreview mark").count() and not log.count("notification_read")
        shot_of("archive")
        if width<=760:
            find("#archivePreview .desk-back").click()
        results.nth(4).click()
        expect(find("#archivePreview .desk-body")).to_contain_text("<b>车票</b>")
        assert not find("#archivePreview .desk-body b").count()
        find("#archivePreview").get_by_text("回复",exact=True).click()
        expect(find("#smsRecipient")).to_have_value("5550101")
        find("#smsBody").fill("车票收到，谢谢！")
        shot_of("compose")
        find("#composeBook").click()
        expect(find("#contactRows .book-row")).to_have_count(4)
        page.once("dialog",lambda d:d.dismiss())
        find("#contactRows .book-row").filter(has_text="周宁").get_by_text("选择",exact=True).click()
        expect(find("#smsRecipient")).to_have_value("5550101")
        page.once("dialog",lambda d:d.accept())
        find("#contactRows .book-row").filter(has_text="周宁").get_by_text("选择",exact=True).click()
        expect(find("#smsRecipient")).to_have_value("5550102")
        expect(find("#smsBody")).to_have_value("车票收到，谢谢！")
        find("#smsBody").fill("")
        find("#smsRecipient").fill("")
        find("#composeModal [aria-label=关闭]").click()
        find("#archiveTerm").fill("拒绝")
        find("#archiveSubmit").click()
        expect(find("#archiveStatus")).to_contain_text("读取权限")
        assert not find("#archiveHits").text_content() and not find("#archivePreview").text_content()
        find("#archiveTerm").fill("已过期")
        find("#archiveSubmit").click()
        expect(find("#archiveStatus")).to_contain_text("已变化")
        page.keyboard.press('Escape')
        expect(find("#archiveTerm")).to_have_value("")
        assert not set(log).intersection(['prepare_sms','submit_sms','prepare_call','submit_call','notification_read'])
    finally:
        page.unroute("**/api/v2",network)
    from compose_tools_browser import check_compose_tools
    from call_library_browser import check_call_library
    from link_check_browser import check_link_check
    check_compose_tools(page)
    page.evaluate("location.hash='phone'")
    find("#page-phone.active").wait_for()
    check_call_library(page, "周宁")
    shot_of("phone")
    page.evaluate("location.hash='network'")
    find("#page-network.active").wait_for()
    check_link_check(page)
    shot_of("network")
