# SPDX-License-Identifier: AGPL-3.0-only
"""Fresh ephemeral Chromium profiles, loopback synthetic API, actual HTML and ESM."""
import json, os, sys, time, urllib.request
from pathlib import Path
import web_mobile_audit
from playwright.sync_api import expect, sync_playwright
origin=sys.argv[1]
assert origin.startswith('http://127.0.0.1:')
def fixture(mode=None, **fields):
    data=None if mode is None else json.dumps(dict(mode=mode,**fields)).encode()
    with urllib.request.urlopen(urllib.request.Request(origin+'/fixture',data=data,headers={'Content-Type':'application/json'}),timeout=5) as r:return json.load(r)
def click(page,id):page.locator('#'+id).evaluate('(e)=>e.click()')
def wait_rows(page,n):page.wait_for_function('(n)=>document.querySelectorAll("#c-mail-list button").length===n',arg=n)
def login(page,pin):
    page.evaluate("document.getElementById('c-legacy').hidden=false;document.getElementById('c-legacy').classList.add('debug');for(const n of document.getElementById('c-legacy').children)n.classList.remove('page-off');document.querySelectorAll('details').forEach(e=>e.open=true)")
    page.fill('#pin',pin);page.evaluate("document.querySelectorAll('details[data-configuration]').forEach(e=>e.open=false)");click(page,'daily-login')
    page.wait_for_function("()=>document.querySelector('#notice').textContent.includes('已登录')&&document.getElementById('c-legacy').hidden")
def console_nav(page, width, route_name):
    if width >= 768:
        selectors = {
            'home': '.side [data-go="dashboard"]',
            'inbox': '.side [data-go="comms"]:not([data-go-tab])',
            'phone': '.side [data-go="comms"][data-go-tab="2"]',
        }
    else:
        selectors = {
            'home': '.m-nav [data-mnav="dashboard"]',
            'inbox': '.m-nav [data-mnav="messages"]',
            'phone': '.m-nav [data-mnav="phone"]',
        }
    button = page.locator(selectors[route_name])
    button.click()
    assert button.get_attribute('aria-current')=='page', route_name

def check_appearance(page, width):
    console_nav(page, width, 'home')
    if width >= 768:
        assert page.locator('.console-hero-art').is_visible()
        assert page.locator('#c-gauge-percent').text_content()=='—'
        page.locator('.console-hero-actions [data-go-tab="1"]').click()
    else:
        console_nav(page, width, 'inbox')
        page.locator('#v-mcomm [data-tab="1"]').click()
    assert page.locator('#v-compose').is_visible()
    console_nav(page, width, 'phone')
    assert page.locator('#v-phone').is_visible()
    if width >= 768:
        page.locator('.side [data-go="settings"][data-go-tab="3"]').click()
        assert page.locator('#c-legacy').is_visible()
        page.locator('#c-theme').click()
    else:
        page.locator('.m-nav [data-mnav="more"]').click()
        page.locator('#v-more [data-go="settings"]').click()
        page.locator('#c-tabs button').filter(has_text='外观').click()
    for theme in ('light','arctic','ember','violet','rose','dark'):
        button=page.locator(f'[data-theme-mode="{theme}"]')
        button.click()
        assert button.get_attribute('aria-pressed')=='true', theme
        assert page.locator('html').get_attribute('data-theme')==theme, theme
        assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), f'theme overflow {width} {theme}'

def verify_history_access(page, width):
    panel = page.locator('#historyAccess')
    panel.locator('summary').click()
    target = panel.locator('select')
    grant = page.locator('#historyGrant')
    user = page.locator('#historyUser')
    everyone = page.locator('#historyAllUsers')
    def read(key):
        page.locator('#historyClients').click()
        target.wait_for()
        assert target.locator('option').count() == 3
        target.select_option(key * 32)
        assert grant.is_disabled() and not everyone.is_checked() and not user.input_value()
        page.locator('#historyTypes input[value=sms]').check()
        assert grant.is_disabled()
    def notice(text):
        page.wait_for_function("(s) => document.querySelector('#historyAccessState').textContent.includes(s)",arg=text)
    def submitted():
        return [c['op'] for c in fixture()['calls'][start:] if c['op'] in ('grant_history','revoke_history')]
    start = len(fixture()['calls'])
    read('02')
    assert everyone.is_hidden() and page.locator('#historyTypes input').count()==1
    user.fill('旧'*43)
    assert grant.is_disabled()
    user.fill('sample-owner')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),width
    page.once('dialog',lambda dialog:dialog.dismiss())
    grant.click()
    assert not submitted()
    page.once('dialog',lambda dialog:dialog.accept())
    grant.click()
    notice('已更新')
    assert submitted()==['grant_history']
    if width==390:
        read('01')
        everyone.check()
        assert user.is_disabled()
        fixture('archive-changed')
        page.once('dialog',lambda dialog:dialog.accept())
        grant.click()
        notice('未提交')
        assert submitted()==['grant_history']
        for mode, text in [('archive-wrong-generation','未确认'),('archive-denied','拒绝'),('archive-ready','已更新')]:
            fixture(mode)
            read('01')
            everyone.check()
            page.once('dialog',lambda dialog:dialog.accept())
            grant.click()
            notice(text)
        read('01')
        page.once('dialog',lambda dialog:dialog.accept())
        page.locator('#historyRevoke').click()
        notice('已撤销')
        assert submitted()==['grant_history']*4+['revoke_history']
        read('02')
        user.fill('sample-owner')
    print('PASS workspace history delegation and target checks',width)

def verify_call_paging(page):
    fixture('paged-calls')
    page.locator('#refreshButton').evaluate('b=>b.click()')
    page.wait_for_function("() => document.querySelectorAll('#callHistory [data-call-detail]').length===16")
    page.evaluate("""() => {
        document.querySelector('#allCalls').click();
        document.querySelector('#moreCalls').click();
    }""")
    page.wait_for_function("() => document.querySelectorAll('#callHistory [data-call-detail]').length===18")
    assert page.locator('#allCalls').is_disabled() and page.locator('#moreCalls').is_hidden()
    assert page.locator('#callHistory .live').count()>0
    fixture('paged-calls-ended')
    page.locator('#refreshButton').evaluate('b=>b.click()')
    page.wait_for_function("() => !document.querySelector('#callHistory .live')")
    assert page.locator('#callHistory [data-call-detail]').count()==18
    fixture('paged-calls-new')
    page.locator('#refreshButton').evaluate('b=>b.click()')
    page.wait_for_function("() => document.querySelector('#callHistory [data-call-detail]').dataset.callDetail.endsWith('019')")
    assert page.locator('#callHistory [data-call-detail]').count()==16
    assert page.locator('#allCalls').is_enabled() and page.locator('#moreCalls').is_visible()
    fixture('ready')
    page.locator('#refreshButton').evaluate('b=>b.click()')
    page.wait_for_function("() => document.querySelectorAll('#callHistory [data-call-detail]').length===2")
    print('PASS call paging and live history refresh')

def verify_archive(page, width):
    fixture('archive-ready')
    page.locator('#page-tools a[href="#history"]').click()
    page.wait_for_url('**/#history')
    rows = page.locator('#historyList button')
    state = page.locator('#historyState')
    def status(part):
        page.wait_for_function("(s) => document.querySelector('#historyState').textContent.includes(s)",arg=part)
    status('16 条')
    assert rows.count()==16 and '收藏' in rows.first.inner_text()
    assert page.locator('#historyEntity option').all_text_contents()==['短信','通话']
    page.locator('#historyMore').click()
    status('17 条')
    assert rows.count()==17 and page.locator('#historyMore').is_hidden()
    rows.nth(1).click()
    page.get_by_text('fixture-time',exact=True).wait_for()
    assert 'must stay hidden' not in page.locator('#historyDetail').inner_text()
    verify_history_access(page,width)
    fixture('archive-slow')
    def detail(request):
        return request.url==origin+'/api/v2' and request.post_data_json['command']['op']=='history_detail'
    with page.expect_request(detail):
        rows.last.click()
    with page.expect_response(lambda res:detail(res.request) and res.request.post_data_json['command']['entity']=='sms'):
        page.locator('#historySource').select_option('b'*64)
    status('1 条')
    assert page.locator('#historyPermissions').is_hidden() and not page.locator('#historyUser').input_value()
    assert page.locator('#historyDetail').is_hidden()
    assert page.locator('#historyEntity option').all_text_contents()==['联系人']
    fixture('archive-ready')
    rows.first.click()
    page.get_by_text('模拟联系人',exact=True).wait_for()
    page.get_by_text('000000',exact=True).wait_for()
    page.locator('#historyDetail').get_by_role('button',name='返回已选记录').click()
    assert page.locator('#historyDetail').is_hidden()
    assert rows.first.evaluate('(el) => document.activeElement===el')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),width
    page.locator('#historySource').select_option('a'*64)
    page.locator('#historyEntity').select_option('calls')
    status('暂无历史记录')
    assert rows.count()==0 and page.locator('#historyDetail').is_hidden()
    if width == 390:
        page.locator('#historyEntity').select_option('sms')
        status('16 条')
        fixture('archive-busy')
        page.locator('#historyMore').click()
        status('稍后重试')
        assert rows.count()==16 and page.locator('#historyMore').is_enabled()
        fixture('archive-mismatch')
        page.locator('#historyMore').click()
        status('刷新来源')
        assert rows.count()==0 and page.locator('#historyDetail').is_hidden()
        fixture('archive-denied')
        page.locator('#historyRead').click()
        status('16 条')
        rows.first.click()
        status('刷新来源')
        assert rows.count()==0 and page.locator('#historySource').is_disabled()
        fixture('archive-empty')
        page.locator('#historyRead').click()
        status('没有可读取')
        assert page.locator('#historyMore').is_hidden()
    fixture('ready')
    page.locator('#historyRead').click()
    status('未提供历史记录服务')
    page.locator('#page-history a[href="#tools"]').click()
    page.wait_for_url('**/#tools')

def verify_sms_comparison(page, width):
    current_id = '00000000-0000-4000-8000-000000000040'
    prior_id = '00000000-0000-4000-8000-000000000039'
    current_row = page.locator(f'#messageList [data-message="{current_id}"]')
    prior_row = page.locator(f'#messageList [data-message="{prior_id}"]')
    detail = page.locator('#messageDetail')
    comparison = page.locator('#sms-comparison')
    summary = comparison.locator('summary').first
    raw = comparison.locator('#sms-comparison-raw')
    current = comparison.locator('#sms-comparison-current')
    prior = comparison.locator('#sms-comparison-prior')
    compare = comparison.locator('#sms-compare')

    current_row.click()
    detail.locator('.message-body').filter(has_text='模拟当前短信').wait_for()
    summary.filter(has_text='相似短信核对').wait_for()
    assert detail.locator('.detail-top [data-detail-action="reply"]').is_visible()
    assert detail.locator('#message-copy-body').is_visible()
    assert comparison.get_attribute('open') is None
    assert compare.is_hidden() and current.is_hidden() and prior.is_hidden()
    assert raw.is_hidden()

    detail_reads = sum(call['op']=='sms_detail' for call in fixture()['calls'])
    summary.focus()
    page.keyboard.press('Enter')
    compare.wait_for()
    assert comparison.get_attribute('open') is not None
    assert '模拟当前短信' in current.inner_text()
    assert '模拟候选旧短信' not in prior.inner_text()
    assert sum(call['op']=='sms_detail' for call in fixture()['calls'])==detail_reads

    def reads_candidate(response):
        if not response.url.endswith('/api/v2'):
            return False
        command = response.request.post_data_json.get('command', {})
        return command.get('op')=='sms_detail' and command.get('sms_id')==prior_id

    with page.expect_response(reads_candidate):
        compare.click()
    prior.filter(has_text='模拟候选旧短信').wait_for()
    assert raw.get_attribute('open') is None
    raw.locator('summary').click()
    raw.locator('pre').first.wait_for()
    raw_values = raw.locator('pre').evaluate_all('nodes => nodes.map(node => JSON.parse(node.textContent))')
    assert [row['id'] for row in raw_values]==[current_id, prior_id]
    raw.locator('summary').click()
    assert raw.locator('pre').first.is_hidden()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), width

    out = Path('.local/workspace-console')
    out.mkdir(parents=True, exist_ok=True)
    page.locator('#messagesWorkspace').screenshot(path=str(out/f'sms-comparison-{width}.png'),animations='disabled')

    if width <= 760:
        detail.locator('[data-message-back]').click()
    prior_row.click()
    detail.locator('.message-body').filter(has_text='模拟候选旧短信').wait_for()
    assert comparison.is_hidden()
    if width <= 760:
        detail.locator('[data-message-back]').click()
    current_row.click()
    summary.wait_for()
    assert comparison.get_attribute('open') is None
    assert raw.get_attribute('open') is None
    summary.click()
    compare.wait_for()
    assert '模拟当前短信' in current.inner_text()
    assert '模拟候选旧短信' not in prior.inner_text()
    print(f'PASS SMS comparison {width}px: collapsed reading view, explicit candidate read, raw detail and selection reset')


def verify_sms_management(page, width):
    fixture('sms-management',consoleData=dict(deleted=list(range(1,18)),visibility='2'))
    page.locator('#trashButton').click()
    page.wait_for_function("() => document.querySelectorAll('#trash-list .sms-row').length===16")
    page.locator('#more-trash').click()
    page.wait_for_function("() => document.querySelectorAll('#trash-list .sms-row').length===17")
    trash = page.locator('#trash-list .sms-row').last
    trash.get_by_role('button',name='查看').click()
    page.get_by_text('模拟回收站正文',exact=False).wait_for()
    page.once('dialog',lambda dialog:dialog.dismiss())
    restore = trash.get_by_role('button',name='恢复')
    restore.click()
    expect(restore).to_be_enabled()
    assert not any(c['op']=='restore_sms' for c in fixture()['calls'])
    page.once('dialog',lambda dialog:dialog.accept())
    restore.click()
    page.wait_for_function("() => document.querySelector('#sms-management-state').textContent.includes('已恢复')")
    page.locator('#trashBack').click()
    assert page.locator('#trashCard').is_hidden() and page.locator('#messagesWorkspace').is_visible()
    row = page.locator('#messageList [data-message="00000000-0000-4000-8000-000000000040"]')
    verify_sms_comparison(page, width)
    page.once('dialog',lambda dialog:dialog.accept())
    page.locator('#delete-sms').click()
    page.wait_for_function("() => document.querySelector('#sms-management-state').textContent.includes('已移到')")
    assert row.count()==0
    assert sum(c['op']=='delete_sms' for c in fixture()['calls'])==1
    assert sum(c['op']=='restore_sms' for c in fixture()['calls'])==1
    page.locator('#sms-read-all').click()
    page.get_by_text('收件箱没有短信',exact=True).wait_for()
    page.locator('#trashButton').click()
    restore = page.locator('#trash-list .sms-row').first.get_by_role('button',name='恢复')
    restore.wait_for()
    fixture('sms-management',consoleData=dict(denyInbox=True))
    page.once('dialog',lambda dialog:dialog.accept())
    restore.click()
    page.wait_for_function("() => document.querySelector('#sms-management-state').textContent.includes('列表刷新未完成')")
    assert page.locator('#smsReviewChange').is_hidden()
    fixture('sms-management',consoleData=dict(denyInbox=False,loseSmsReceipt=True))
    before = sum(c['op']=='restore_sms' for c in fixture()['calls'])
    page.once('dialog',lambda dialog:dialog.accept())
    restore.click()
    page.locator('#smsReviewChange').wait_for()
    assert restore.is_disabled() and page.locator('#trashClear').is_disabled()
    page.locator('#smsReviewChange').click()
    page.wait_for_function("() => document.querySelector('#sms-management-state').textContent.includes('已核对，该短信在收件箱中')")
    assert sum(c['op']=='restore_sms' for c in fixture()['calls'])==before+1
    assert page.locator('#smsReviewChange').is_hidden() and restore.is_enabled()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.locator('#trashBack').click()
    fixture('ready',consoleData=dict(deleted=[],visibility='3',loseSmsReceipt=False))
    print('PASS single SMS restore with failed inbox refresh and explicit reconciliation without another write')

def verify_sms_review(page):
    baseline=len(fixture()['calls'])
    fixture('sms-review')
    oldDraft='  '+'字'*1364+' \n'

    def calls(op):
        return [c for c in fixture()['calls'][baseline:] if c['op']==op]

    def compose():
        page.locator('#quickSmsButton').click()
        page.locator('#smsRecipient').fill('5550100')

    def tools():
        page.evaluate("location.hash='tools'")
        page.locator('#page-tools.active').wait_for()

    def answer(accepted):
        page.evaluate("accepted => { window.confirm = () => accepted; }",accepted)

    page.goto(origin)
    page.wait_for_function("() => document.documentElement.dataset.session==='signed-in'")
    compose()
    page.locator('#smsBody').fill('字'*1366)
    assert page.locator('#smsCount').text_content()=='4098'
    assert page.locator('#prepareSmsReview').is_disabled() and page.locator('#sendSms').is_disabled()
    page.locator('#smsBody').fill(oldDraft)
    assert page.locator('#smsCount').text_content()=='4096'
    answer(False)
    page.locator('#sendSms').click()
    assert not calls('prepare_sms')
    page.locator('#prepareSmsReview').click()
    page.locator('#composeModal').get_by_text('确认提交一次',exact=True).wait_for()
    assert len(calls('prepare_sms'))==1 and not calls('submit_sms')
    assert page.locator('#smsBody').input_value()==oldDraft
    page.locator('#composeModal [aria-label="关闭"]').click()
    tools()
    page.locator('#pendingSmsReview').click()
    answer(True)
    page.locator('#sendSms').click()
    page.locator('#composeModal').wait_for(state='hidden')
    assert len(calls('submit_sms'))==1
    assert page.locator('#pendingOperationState').text_content()=='已提交'
    page.locator('#pendingOperationClear').click()
    page.locator('#pendingOperationCard').wait_for(state='hidden')

    page.evaluate("location.hash='overview'")
    page.locator('#page-overview.active').wait_for()
    compose()
    page.locator('#smsBody').fill(oldDraft)
    page.locator('#prepareSmsReview').click()
    page.locator('#composeModal').get_by_text('确认提交一次',exact=True).wait_for()
    page.reload()
    page.wait_for_function("() => document.documentElement.dataset.session==='signed-in'")
    tools()
    assert page.locator('#pendingSmsReview').is_hidden()
    assert len(calls('submit_sms'))==1
    page.locator('#pendingOperationQuery').click()
    page.wait_for_function("() => document.querySelector('#receiptResult').textContent.includes('已准备，等待提交')")
    answer(True)
    page.locator('#pendingOperationClear').click()
    page.locator('#pendingOperationCard').wait_for(state='hidden')

    page.evaluate("location.hash='overview'")
    page.locator('#page-overview.active').wait_for()
    compose()
    page.locator('#smsBody').fill(oldDraft)
    fixture('sms-review-lost')
    page.locator('#sendSms').click()
    page.get_by_text('短信回执不匹配，请查询原操作',exact=True).wait_for()
    assert page.locator('#sendSms').is_disabled()
    assert page.locator('#smsBody').input_value()==oldDraft
    assert len(calls('submit_sms'))==2
    page.locator('#composeModal [aria-label="关闭"]').click()
    tools()
    page.locator('#pendingOperationQuery').click()
    page.wait_for_function("() => document.querySelector('#pendingOperationState').textContent==='状态未知'")
    assert page.locator('#pendingOperationClear').is_disabled()
    assert len(calls('submit_sms'))==2
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('ready')
    print('PASS reviewed SMS, UTF-8 size and whitespace, no submission on reload, unknown-result protection')

def verify_comms_summary(page):
    def wait_unread(count):
        page.wait_for_function("n => Number(document.querySelector('[data-page=messages] .nav-count').textContent)===n",arg=count)

    fixture('comms-summary',consoleData=dict(head=40,visibility='70',summaryRead=[]))
    click(page,'refreshButton')
    wait_unread(1)
    page.locator('#moreMessages').click()
    page.wait_for_function("() => document.querySelectorAll('#messageList [data-message]').length===32")
    fixture('comms-summary',consoleData=dict(head=41))
    click(page,'refreshButton')
    wait_unread(2)
    assert page.locator('#messageList [data-message]').count()==33

    page.locator('[data-filter="unread"]').click()
    assert page.locator('#messageList [data-message]').count()==2
    assert page.locator('#messageList [data-message="38"]').count()==0
    fixture('comms-summary-denied')
    page.locator('#messageList [data-message="39"]').click()
    page.get_by_text('标记已读失败：设备拒绝此操作或当前模块不可用',exact=True).wait_for()
    wait_unread(2)
    page.locator('[data-message-back]').click()
    fixture('comms-summary')
    page.locator('#messageList [data-message="39"]').click()
    wait_unread(1)

    page.evaluate("location.hash='overview'")
    page.locator('#page-overview.active').wait_for()
    page.locator('[data-summary="otp"]').click()
    assert page.locator('#recentMessages [data-otp]').text_content()=='482610'
    # Copy once, then let an older clipboard request finish after changing page.
    page.evaluate("""() => Object.defineProperty(navigator,'clipboard',{configurable:true,value:{
        writeText:() => window.holdCopy ? new Promise(r => {window.finishCopy=r}) : Promise.resolve()
    }})""")
    notice=page.locator('#toastContainer').get_by_text('验证码已复制',exact=True)
    otp=page.locator('#recentMessages [data-otp]')
    otp.click()
    expect(notice).to_be_visible()
    page.evaluate('window.holdCopy=true')
    otp.click()
    page.wait_for_function("() => typeof window.finishCopy === 'function'")
    assert notice.count()==0
    page.locator('[data-summary="call"]').click()
    assert page.locator('#recentMessages [data-summary-call]').count()==3
    assert page.locator('#summaryLink').get_attribute('href')=='#phone'
    page.locator('#recentMessages [data-summary-call]').first.click()
    page.locator('#page-phone.active').wait_for()
    page.evaluate('window.finishCopy();delete navigator.clipboard;delete window.holdCopy;delete window.finishCopy')
    assert notice.count()==0
    page.locator('#callDetailOutput').get_by_text('0100000000',exact=False).wait_for()
    page.locator('#callDetailClose').click()
    page.evaluate("location.hash='messages'")
    page.locator('#page-messages.active').wait_for()
    page.locator('[data-filter="all"]').click()
    fixture('ready',consoleData=dict(head=40,visibility='71'))
    click(page,'refreshButton')
    wait_unread(0)
    page.wait_for_function("() => document.querySelector('#messageList [data-message]')?.dataset.message==='40'")
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    print('PASS unread flags, unknown state, acknowledged reads, new arrivals with older pages and overview summaries')

def verify_bulk_records(page):
    def status(kind, text):
        page.wait_for_function(
            "args => document.getElementById(args[0]+'RecordsState').textContent.includes(args[1])",
            arg=[kind,text],
        )

    page.evaluate('''() => {
        window.recordConfirm = {answer:true, messages:[], original:window.confirm};
        window.confirm = message => {
            window.recordConfirm.messages.push(message);
            return window.recordConfirm.answer;
        };
    }''')

    def confirm(button, accept=True):
        count=page.evaluate('window.recordConfirm.messages.length')
        page.evaluate('answer => { window.recordConfirm.answer=answer; }',accept)
        page.locator(button).click()
        page.wait_for_function('n => window.recordConfirm.messages.length===n',arg=count+1)

    fixture('records-unread',consoleData=dict(head=1,visibility='7',deleted=[],hiddenCalls=[]))
    page.locator('#refreshButton').evaluate('button => button.click()')
    page.wait_for_function("() => document.querySelectorAll('#messageList [data-message]').length===1")
    page.locator('[data-filter="unread"]').click()
    page.locator('#smsSelect').click()
    page.locator('#smsAllShown').click()
    assert page.locator('#messageList input:checked').count()==1
    page.locator('#sms-read-all').click()
    page.wait_for_function("() => document.querySelector('#sms-read-state').textContent.includes('已将 1 条')")
    assert page.locator('#messageList input:checked').count()==0
    assert page.locator('#smsAllShown').is_disabled() and page.locator('#smsBatch').is_disabled()
    page.locator('#smsSelect').click()
    page.locator('[data-filter="all"]').click()
    print('PASS an acknowledged read removes hidden batch selections in the unread filter')

    fixture('records',consoleData=dict(head=3,visibility='8',deleted=[],hiddenCalls=[]))
    # Switching the mock data source does not deliver an event. Read it explicitly
    # before filtering so the test does not race the 12-second background poll.
    page.locator('#refreshButton').evaluate('button => button.click()')
    page.wait_for_function("() => document.querySelectorAll('#messageList [data-message]').length===3")
    page.locator('[data-filter="otp"]').click()
    page.locator('#smsOtpList [data-otp]').wait_for()
    assert page.locator('#smsOtpList [data-otp]').all_text_contents()==['482610']
    assert page.locator('#otpClear').is_disabled(), 'legacy device has no whole-inbox OTP operation'
    selected=page.locator('#smsBatch')
    assert selected.is_visible() and selected.is_disabled() and selected.text_content()=='删除所选短信'
    assert page.locator('#smsClear').text_content()=='删除全部短信'
    page.locator('#smsSelect').click()
    assert selected.is_disabled()
    page.locator('#smsAllShown').click()
    confirm('#smsBatch',False)
    page.wait_for_function("() => !document.getElementById('smsBatch').disabled && !document.getElementById('smsRecordsState').textContent")
    assert not any(c['op']=='set_sms_deleted_batch' for c in fixture()['calls'])
    fixture('records-mismatch')
    confirm('#smsBatch')
    status('sms','操作结果待核对')
    assert page.locator('#smsBatch').is_disabled()
    fixture('records')
    page.locator('#smsReconcile').click()
    status('sms','已刷新设备记录')
    page.locator('#smsSelect').click()
    page.locator('#smsAllShown').click()
    assert page.locator('#messageList input:checked').count()==1
    confirm('#smsBatch')
    status('sms','已移到回收站 1')
    assert page.locator('#smsOtpList [data-otp]').count()==0
    assert page.locator('#smsBatch').is_disabled()
    assert not any(c['op']=='apply_sms_folder' for c in fixture()['calls'])
    page.locator('[data-filter="all"]').click()
    assert page.locator('#messageList [data-message]').count()==2
    page.locator('#trashButton').click()
    page.locator('#trashSelect').click()
    page.locator('#trashAllShown').click()
    confirm('#trashBatch')
    status('trash','已恢复 1')
    assert page.locator('#trash-list .sms-row').count()==0
    page.locator('#trashBack').click()
    confirm('#smsClear')
    status('sms','已移到回收站 3')
    page.locator('#trashButton').click()
    page.wait_for_function("() => document.querySelectorAll('#trash-list .sms-row').length===3")
    confirm('#trashClear')
    status('trash','已永久删除 3')
    assert page.locator('#trash-list .sms-row').count()==0
    assert sum(c['op']=='apply_sms_folder' for c in fixture()['calls'])==2

    page.evaluate("location.hash='phone'")
    page.wait_for_function("() => document.querySelector('.page.active').id==='page-phone'")
    first=page.locator('[data-call-detail="00000000-0000-4000-8000-000000000030"]')
    first.click()
    page.locator('#callDetailOutput').get_by_text('0100000000',exact=False).wait_for()
    page.locator('#callDetailClose').click()
    page.locator('#phoneRecordTools').evaluate('el => el.open=true')
    page.locator('#callSelect').click()
    assert page.locator('[data-call-select]').count()==2
    page.locator('[data-call-select]').first.check()
    confirm('#callBatch')
    status('call','已删除 1')
    page.evaluate('window.confirm=window.recordConfirm.original')
    verify_reauthenticate_call_clear(page)
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('ready',consoleData=dict(head=40,visibility='9',deleted=[],hiddenCalls=[]))
    page.evaluate('''() => {
        window.confirm=window.recordConfirm.original;
        delete window.recordConfirm;
    }''')
    print('PASS workspace record ranges, mismatch reconciliation and active call exclusion at 390px')

def verify_otp_inbox(page, width):
    fixture('records-otp',consoleData=dict(head=40,deleted=[],visibility='83'))
    page.evaluate("location.hash='messages'")
    page.locator('#page-messages.active').wait_for()
    click(page,'refreshButton')
    page.wait_for_function("()=>document.querySelectorAll('#smsOtpList [data-otp]').length===16")
    expect(page.locator('#sms-login')).to_have_count(0)
    # Compare layout boxes, excluding hover transforms and fractional CSS grid rounding.
    buttons = [page.locator('#'+button).evaluate('''el => ({
        x:el.offsetLeft, y:el.offsetTop, width:el.offsetWidth, height:el.offsetHeight
    })''') for button in ('smsSelect','smsBatch','smsClear','otpClear')]
    assert all(b['width'] and b['height'] for b in buttons), (width, buttons)
    assert buttons[0]['x']==buttons[2]['x'] and buttons[1]['x']==buttons[3]['x'], (width, buttons)
    assert buttons[0]['y']==buttons[1]['y'] and buttons[2]['y']==buttons[3]['y'], (width, buttons)
    assert buttons[2]['y']>buttons[0]['y']+buttons[0]['height'], (width, buttons)
    assert max(b['width'] for b in buttons)-min(b['width'] for b in buttons)<=1, (width, buttons)
    if width in (390,1440,3422):
        assert page.locator('#otpClear span').evaluate("""element => {
            const range = document.createRange();
            range.selectNodeContents(element);
            return new Set([...range.getClientRects()].filter(rect => rect.width > 0).map(rect => rect.top)).size === 1;
        }"""), width
    if width>1200:
        panels=page.locator('#messagesWorkspace > :is(.inbox-panel,.message-detail,.sms-otp-panel)').evaluate_all(
            'nodes=>nodes.map(node=>node.getBoundingClientRect().toJSON())')
        assert len(panels)==3,panels
        assert all(panels[i]['right']<=panels[i+1]['x'] for i in range(2)),(width,panels)
        if width>=2400:
            assert panels[-1]['right']>width-80,(width,panels)
    else:
        page.locator('[data-filter="otp"]').click()
    assert page.locator('#smsOtpList').is_visible()
    before=len(fixture()['calls'])
    fixture('records-otp-expired')
    click(page,'refreshButton')
    page.wait_for_function("""async before => (await (await fetch('/fixture')).json()).calls
        .slice(before).some(call => call.op==='sms_otp_recent')""",arg=before)
    assert page.locator('#smsOtpList [data-otp]').count()==16
    expect(page.locator('#otpClear')).to_be_enabled()
    declined=[]
    def decline(dialog):
        declined.append(dialog.message)
        dialog.dismiss()
    page.once('dialog',decline)
    page.locator('#otpClear').click()
    page.get_by_text('请验证所有者身份后再管理短信。',exact=True).wait_for()
    assert len(declined)==1 and '重新验证所有者身份' in declined[0]
    assert not any(call['op'] in ('authenticate','sms_otp_status','apply_sms_otp_folder')
                   for call in fixture()['calls'][before:])
    code=page.locator('#smsOtpList [data-otp]').first
    page.evaluate("() => Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text => {window.copiedOtp=text}}})")
    code.click()
    assert page.evaluate('window.copiedOtp')=='410036'
    code.click()
    notice=page.locator('#toastContainer').get_by_role('button',name='验证码已复制',exact=True)
    expect(notice).to_have_count(1)
    notice.press('Enter')
    assert notice.count()==0
    page.evaluate('delete navigator.clipboard; delete window.copiedOtp')
    page.locator('#moreOtpMessages').click()
    page.wait_for_function("()=>document.querySelectorAll('#smsOtpList [data-otp]').length===18")
    assert page.locator('#moreOtpMessages').is_hidden()
    last=page.locator('#smsOtpList [data-message]').last
    last.click()
    page.locator('#messageDetail .message-body').filter(has_text='验证码 410002').wait_for()
    if width<=760:
        page.locator('[data-message-back]').click()
        assert page.locator('#smsOtpList [data-message]').last.evaluate('e=>e===document.activeElement')
    if width==1440:
        # Another console moves a page-two OTP while its body is open here.
        # Leave this page alone until the normal background poll sees it.
        fixture('records-otp-expired',consoleData=dict(deleted=[2],visibility='84'))
        page.wait_for_function("""()=>!document.querySelector('#messageDetail .message-body') &&
            !document.querySelector('#smsOtpList [data-otp$="000002"]') &&
            document.querySelectorAll('#smsOtpList [data-otp]').length===16""",timeout=28000)
        assert page.locator('#smsSelectionActions').is_hidden()
        page.locator('#moreOtpMessages').click()
        page.wait_for_function("()=>document.querySelectorAll('#smsOtpList [data-otp]').length===17")
        assert '410002' not in page.locator('#smsOtpList').text_content()
        fixture('records-otp-expired',consoleData=dict(deleted=[],visibility='85'))
        click(page,'refreshButton')
        page.wait_for_function("()=>document.querySelectorAll('#smsOtpList [data-otp]').length===16")
        page.locator('#moreOtpMessages').click()
        page.wait_for_function("()=>document.querySelectorAll('#smsOtpList [data-otp]').length===18")
        assert '410002' in page.locator('#smsOtpList').text_content()
        print('PASS background deletion clears an open OTP, pagination and restore')
    before=len(fixture()['calls'])
    confirmation=[]
    def answer(dialog):
        confirmation.append(dialog.message)
        dialog.accept()
    page.on('dialog',answer)
    try:
        page.locator('#otpClear').click()
        page.get_by_text('已移到回收站 18 条记录。',exact=True).wait_for()
    finally:
        page.remove_listener('dialog',answer)
    assert len(confirmation)==2 and '重新验证所有者身份' in confirmation[0] and '18 条验证码短信' in confirmation[1]
    assert '历史 SIM 卡' in confirmation[1] and '筛选' in confirmation[1]
    assert page.locator('#smsOtpList [data-otp]').count()==0
    ops=[call['op'] for call in fixture()['calls'][before:]]
    assert ops.count('apply_sms_otp_folder')==1 and 'apply_sms_folder' not in ops and 'set_sms_deleted_batch' not in ops
    assert ops.index('authenticate') < ops.index('sms_otp_status') < ops.index('apply_sms_otp_folder')
    page.locator('[data-filter="all"]').click()
    assert page.locator('#messageList [data-message="00000000-0000-4000-8000-000000000039"]').count()==1
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),width
    fixture('ready',consoleData=dict(head=40,deleted=[],visibility='84'))
    click(page,'refreshButton')
    page.wait_for_function("()=>document.querySelector('#messageList [data-message]')?.dataset.message==='40'")
    print(f'PASS OTP column {width}px, full-scope pagination and atomic OTP-only deletion')


def verify_password_reconnect(page):
    old_pin='b'*64

    def stored_state(write=False):
        return page.evaluate("""async ({write,pin}) => {
          const db=await new Promise((resolve,reject)=>{
            const r=indexedDB.open('rustsimhub-client-v1',1);
            r.onsuccess=()=>resolve(r.result);r.onerror=()=>reject(r.error);
          });
          return new Promise((resolve,reject)=>{
            const tx=db.transaction('state',write?'readwrite':'readonly');
            const table=tx.objectStore('state');
            if(write){
              table.put(pin,'pin');
              table.put({id:'synthetic-op',type:'sms',state:'submitting',submit_started:true},'operation:current');
            }
            const p=table.get('pin'),operation=table.get('operation:current'),keys=table.getAllKeys();
            tx.oncomplete=()=>{
              db.close();
              resolve({pin:p.result,operation:operation.result,
                archived:keys.result.some(key=>String(key).startsWith('device-archive:'+pin+':'))});
            };
            tx.onabort=()=>reject(tx.error);
          });
        }""",dict(write=write,pin=old_pin))

    def sign_in():
        page.locator('#loginUsername').fill('fixture-owner')
        page.locator('#loginPassword').fill('fixture-password')
        page.locator('#passwordLogin').click()

    stored_state(True)
    page.reload()
    page.get_by_text('请使用用户名和密码重新登录。',exact=True).wait_for()
    assert page.locator('#passwordLogin').is_enabled()
    assert page.locator('#browserLogin').count()==0

    fixture('deny-login')
    sign_in()
    page.wait_for_function("() => !document.querySelector('#passwordLogin').disabled")
    assert page.locator('#loginPage').is_visible()
    assert stored_state()==dict(pin=old_pin,operation=dict(id='synthetic-op',type='sms',state='submitting',submit_started=True),archived=False)
    fixture('ready')
    sign_in()
    page.wait_for_function("() => document.documentElement.dataset.session==='signed-in'")
    page.wait_for_url('**/#account')
    assert stored_state()==dict(pin=bytes(fixture()['device']).hex(),operation=None,archived=True)
    assert page.locator('#pendingOperationCard').is_hidden()
    print('PASS password-only login after changed device key, failed login preserves identity and old receipt')

def verify_phone_layout(page, width):
    # Positions are read one by one, so the page must have finished sliding in.
    page.wait_for_function("()=>document.querySelector('#page-phone').getAnimations().every(a=>a.playState==='finished')")
    if width >= 960:
        dial = page.locator('.dialer-card').bounding_box()
        live = page.locator('.live-phone-card').bounding_box()
        history = page.locator('.phone-history-card').bounding_box()
        assert abs(dial['y']-live['y'])<=1 and live['x']>dial['x'] and history['y']>live['y'], (width,dial,live,history)
    assert page.locator('#recordingCard').get_attribute('open') is None
    keypad = page.locator('#c-ph-keys')
    keys = keypad.locator('.dialer-keys button')
    assert keys.count()==12
    sizes = keys.evaluate_all('keys => keys.map(k => [k.offsetWidth,k.offsetHeight])')
    assert all(w>=44 and h>=44 for w,h in sizes), (width,sizes)
    assert keypad.locator('.dialer-tones').is_hidden()
    assert page.locator('.phone-tone-options').is_hidden()
    assert page.locator('.phone-audio-actions').is_hidden()
    assert page.locator('#phoneReceipt').is_hidden()
    assert page.locator('#phone-hangup').is_hidden()
    plus = keypad.locator('[data-key="+"]').bounding_box()
    primary = keypad.locator('#phone-dial').bounding_box()
    assert abs(plus['y']-primary['y'])<=1 and plus['width']<primary['width'], (width,plus,primary)
    assert keypad.locator('#phone-dial').text_content().strip()=='拨号'

    manual = page.locator('.phone-manual > summary')
    manual.focus()
    page.keyboard.press('Enter')
    assert page.locator('#phone-manual-kind').is_visible()
    page.keyboard.press('Enter')
    assert page.locator('#phone-manual-kind').is_hidden()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), width
    out = Path('.local/workspace-console')
    out.mkdir(parents=True, exist_ok=True)
    manual.evaluate('element => element.blur()')
    page.mouse.move(1,1)
    chrome = page.locator('.topbar, .mobile-nav')
    hidden = chrome.evaluate_all('nodes => nodes.map(node => { const previous=node.hidden; node.hidden=true; return previous; })')
    try:
        page.evaluate("window.scrollTo({top:0,behavior:'instant'})")
        bounds = page.locator('.phone-layout').bounding_box()
        page.screenshot(path=str(out/f'phone-{width}.png'),animations='disabled',full_page=True,clip=bounds)
    finally:
        chrome.evaluate_all('(nodes, states) => nodes.forEach((node,index) => { node.hidden=states[index]; })',hidden)
    print(f'PASS phone layout {width}px: compact keypad, single action row, and keyboard disclosure')


def verify_manual_phone(page):
    before=len(fixture()['calls'])
    fixture('phone-review')
    page.locator('#phone-number').fill('5550100')
    page.locator('.phone-manual > summary').click()
    page.locator('#phone-manual-prepare').click()
    page.wait_for_function("() => !document.getElementById('phone-manual-submit').disabled")
    assert '5550100' in page.locator('#phone-manual-state').text_content()
    assert not any(c['op']=='submit_call' for c in fixture()['calls'][before:])
    page.locator('#phone-manual-cancel').click()
    page.wait_for_function("() => document.getElementById('phone-manual-cancel').hidden")
    page.locator('#phone-manual-prepare').click()
    page.wait_for_function("() => !document.getElementById('phone-manual-submit').disabled")
    page.reload()
    page.locator('#page-phone.active').wait_for()
    assert page.locator('.phone-manual').get_attribute('open') is None
    page.get_by_text('已恢复准备回执，可查询或取消。',exact=True).wait_for()
    assert page.locator('#phoneReceipt').is_visible()
    assert page.locator('#phone-manual-submit').is_disabled()
    page.locator('#phone-manual-cancel').click()
    page.wait_for_function("() => document.getElementById('phone-manual-cancel').hidden")
    mutations=[c['op'] for c in fixture()['calls'][before:] if c['op'] in ('prepare_call','submit_call','cancel_prepared_call')]
    assert mutations==['prepare_call','cancel_prepared_call','prepare_call','cancel_prepared_call']
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('ready')
    print('PASS workspace manual phone prepare, cancel and same-operation recovery')

def verify_phone(page):
    page.locator('#phone-number').fill('')
    page.locator('#c-ph-keys [data-key="+"]').click()
    page.locator('#c-ph-keys [data-key="8"]').click()
    assert page.locator('#phone-number').input_value()=='+8'
    page.locator('#c-ph-back').click()
    assert page.locator('#phone-number').input_value()=='+'
    page.locator('#dialClear').click()
    fixture('phone-incoming')
    page.locator('#phone-refresh').click()
    live=page.locator('#phone-live')
    expect(page.locator('#phoneMetaNumber')).to_have_text('0100000000')
    expect(page.locator('#page-overview .metric-card:nth-child(2) .metric-bottom strong')).to_have_text('有来电')
    expect(page.locator('#phoneActivity')).to_have_text('有来电 · 打开电话')
    assert page.locator('#c-ph-keys').get_attribute('data-mode')=='call'
    assert page.locator('#c-ph-keys .dialer-tones').is_visible()
    assert page.locator('#c-ph-keys [data-key="+"]').is_hidden()
    assert page.locator('.phone-tone-options').is_visible()
    assert page.locator('#phone-tone').is_hidden()
    assert page.locator('#phone-tone-send').is_disabled()
    assert page.locator('#phone-number').get_attribute('readonly') is not None
    assert live.get_by_role('button',name='接听',exact=True).is_visible()
    assert page.locator('#phone-dial').is_hidden()
    assert page.locator('#phoneCallMeta').is_visible()
    assert page.locator('#phoneMetaStage').text_content()=='有来电'
    assert page.locator('#phoneCallMeta').evaluate('node=>node.scrollWidth<=node.clientWidth+1')
    expect(page.locator('#phoneCallMeta')).to_have_attribute('data-incoming','true')
    assert live.locator('p').first.is_hidden()
    original=page.viewport_size
    page.set_viewport_size({'width':320,'height':355})
    page.evaluate("window.scrollTo({top:document.body.scrollHeight,behavior:'instant'})")
    page.locator('#phoneActivity').click()
    expect(live.get_by_role('button')).to_have_count(2)
    for button in live.get_by_role('button').all():
        assert button.evaluate('''el=>{
          const r=el.getBoundingClientRect();
          return r.height>=44 && r.top>=document.querySelector('.topbar').getBoundingClientRect().bottom &&
            r.bottom<=document.querySelector('.mobile-nav').getBoundingClientRect().top &&
            el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
        }''')
    assert not any(c['op']=='submit_call' for c in fixture()['calls'])
    page.set_viewport_size(original)
    live.get_by_role('button',name='拒接',exact=True).click()
    page.wait_for_function("() => document.querySelector('#phone-state').textContent.includes('来电已拒接')")
    assert sum(c['op']=='submit_call' for c in fixture()['calls'])==1
    page.reload()
    page.wait_for_url('**/#phone')
    page.locator('#phoneReceipt').get_by_text('操作回执',exact=True).wait_for()
    page.locator('#phone-query').click()
    page.wait_for_function("() => document.querySelector('#phone-state').textContent.includes('操作状态：已提交')")
    assert sum(c['op']=='submit_call' for c in fixture()['calls'])==1
    page.locator('#phone-close').click()
    page.wait_for_function("() => document.querySelector('#phone-state').textContent.includes('已保存回执')")
    assert page.locator('#phone-query').is_disabled()
    assert page.locator('#phoneReceipt').is_hidden()
    fixture('ready')

def verify_prepaid_settings(page, width):
    fixture('network-samples', consoleData=dict(prepaid={}))
    enabled = page.locator('#prepaidEnabled')
    save = page.locator('#prepaidSave')
    reset = page.locator('#prepaidSettingsReset')
    retry = page.locator('#prepaidRetry')
    status = page.locator('#prepaidSettingsStatus')
    start = len(fixture()['calls'])
    try:
        expect(save).to_be_enabled()
        expect(enabled).not_to_be_checked()
        expect(reset).to_be_disabled()
        enabled.check()
        page.locator('#prepaidLastDate').fill('2026-01-01')
        page.locator('#prepaidAlias').fill('Fixture SIM')
        days = page.locator('#prepaidDays')
        for invalid in ['', '0', '1.5', '3651']:
            days.fill(invalid)
            save.click()
            expect(status).to_contain_text('之间的整数')
            expect(days).to_be_focused()
            expect(reset).to_be_disabled()
        days.fill('180')
        save.click()
        expect(reset).to_be_enabled()
        expect(enabled).to_be_checked()
        expect(page.locator('#prepaidQuickReset')).to_be_enabled()
        fixture('prepaid-read-failed')
        page.evaluate("location.hash='overview'")
        page.locator('#page-overview.active').wait_for()
        card=page.locator('#prepaidCountdownCard')
        expect(page.locator('#prepaidOverviewRetry')).to_be_visible()
        expect(card).to_be_hidden()
        fixture('network-samples')
        page.locator('#prepaidOverviewRetry').click()
        strip=page.locator('#prepaidStrip')
        expect(strip).to_be_visible()
        expect(page.locator('#prepaidStripDays')).to_have_text('180 天')
        expect(page.locator('#prepaidStripDeadline')).to_have_text('2026-06-30')
        expect(page.locator('#prepaidStripReminder')).to_have_text('2026-06-15')
        expect(card).to_be_hidden()
        strip.click()
        expect(card).to_be_visible()
        expect(page.locator('#prepaidRemainingDays')).to_have_text('180 天')
        expect(page.locator('#prepaidOverviewRetry')).to_be_hidden()
        assert card.evaluate('e=>e.getBoundingClientRect().bottom<=document.querySelector(".hero-grid").getBoundingClientRect().top')
        assert card.evaluate("e=>e.scrollWidth<=e.clientWidth+1 && e.getBoundingClientRect().right<=innerWidth")
        card.screenshot(path=str(Path('.local/workspace-console') / f'countdown-{width}.png'), animations='disabled')
        fixture('prepaid-read-failed')
        page.evaluate("location.hash='settings'")
        expect(retry).to_be_visible()
        expect(retry).to_be_enabled()
        expect(save).to_be_disabled()
        expect(reset).to_be_disabled()
        expect(status).to_contain_text('失败')
        fixture('network-samples')
        retry.click()
        expect(reset).to_be_enabled()
        expect(enabled).to_be_checked()
        expect(page.locator('#prepaidAlias')).to_have_value('Fixture SIM')
        expect(status).not_to_contain_text('失败')
        page.locator('#prepaidAlias').fill('Fixture SIM 2')
        expect(save).to_be_enabled()
        with page.expect_response(lambda r: r.url == origin+'/api/v2' and
                                  r.request.post_data_json['command']['op'] == 'prepaid_configure') as saved:
            save.click()
        assert saved.value.json()['result']['alias'] == 'Fixture SIM 2'
        expect(reset).to_be_enabled()
        def receipt(state):
            fixture('network-samples', consoleData=dict(prepaid=dict(saved=dict(
                enabled=True, alias='Fixture SIM 2', status='warning', days=180, remaining_days=12,
                forwarding_enabled=True, targets=[dict(id='fixture1', kind='dingtalk')], target_id='fixture1',
                last_notice=dict(kind='prepaid_activation_reset', at=1781481600, state=state)))))
        receipt('queued')
        page.evaluate("location.hash='overview'")
        expect(page.locator('#prepaidStripDays')).to_have_text('12 天')
        strip.click()
        expect(page.locator('#prepaidOverviewResult')).to_have_text('等待投递')
        assert page.locator('#prepaidCountdownCard').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
        receipt('confirmed')
        page.locator('#prepaidOverviewCheck').click()
        expect(page.locator('#prepaidOverviewResult')).to_have_text('通道已确认接收')
        receipt('failed')
        page.evaluate("location.hash='settings'")
        expect(page.locator('#prepaidSettingsResult')).to_contain_text('投递失败')
        page.locator('#prepaidAlias').fill('Draft kept')
        receipt('unknown')
        page.locator('#prepaidSettingsCheck').click()
        expect(page.locator('#prepaidSettingsResult')).to_contain_text('结果未知')
        expect(page.locator('#prepaidAlias')).to_have_value('Draft kept')
        expect(reset).to_be_disabled()
        row = page.locator('#prepaidSettingsReceipt')
        assert row.evaluate("e=>e.scrollWidth<=e.clientWidth+1 && e.getBoundingClientRect().right<=innerWidth")
        row.screenshot(path=str(Path('.local/workspace-console') / f'prepaid-receipt-{width}.png'), animations='disabled')
        print(f'PASS prepaid receipt refresh, failure visibility and draft preservation at {width}px')
        ops = [c['op'] for c in fixture()['calls'][start:]]
        assert ops.count('prepaid_configure') == 2 and 'prepaid_reset' not in ops, ops
        print(f'PASS prepaid enable, failed read, retry and save at {width}px')
    finally:
        fixture('network-samples', consoleData=dict(prepaid=None))

def verify_network_policy(page):
    fixture('network-fallback')
    page.locator('#networkDetailsRefresh').click()
    page.locator('#networkLinks').get_by_text('192.168.1.9/24',exact=True).wait_for()
    page.locator('#scanWifi').click()
    page.wait_for_function("() => document.querySelector('.wifi-card .pill').textContent.includes('缓存')")
    assert page.locator('#wifiList .wifi-row').last.get_attribute('aria-disabled')=='true'
    for mode,label in [('wifi-catalogue-failed','读取失败'),('wifi-before-ap','热点前缓存 · 2 分钟前')]:
        fixture(mode)
        page.locator('#scanWifi').click()
        page.wait_for_function("label=>document.querySelector('.wifi-card .pill').textContent===label",arg=label)
        if mode=='wifi-catalogue-failed':
            assert page.locator('#wifiList [data-wifi]').count()==0
        else:
            assert page.locator('#wifiList [data-wifi]').count()==1
            assert 'Fixture-Before-AP' in page.locator('#wifiList').inner_text()
            assert page.locator('#wifiList .connected').count()==0
    fixture('network-fallback')
    print('PASS stale Wi-Fi candidates clear on failure and the hotspot snapshot retains its source and age')
    page.locator('#limitButton').click()
    assert page.locator('#policyAckRow').is_visible()
    page.locator('#policyEnabled').check()
    page.locator('#policyGb').fill('6.5')
    page.locator('#policyResetDay').fill('15')
    page.locator('#policyAckGap').check()
    fixture('network-policy-reauth')
    page.locator('#policySave').click()
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent.includes('设备未接收')")
    assert page.locator('#policySave').is_enabled()
    assert page.locator('#policyQuery').is_hidden()
    assert '验证所有者身份' in page.locator('#policyStatus').text_content()
    page.keyboard.press('Escape')
    auth_count = sum(c['op']=='authenticate' for c in fixture()['calls'])
    page.locator('#networkOwnerLogin').click()
    page.wait_for_function(
        "async count => (await (await fetch('/fixture')).json()).calls.filter(c=>c.op==='authenticate').length === count+1",
        arg=auth_count)
    page.locator('#limitButton').click()
    page.locator('#policyEnabled').check()
    page.locator('#policyGb').fill('6.5')
    page.locator('#policyResetDay').fill('15')
    page.locator('#policyAckGap').check()
    fixture('network-policy-denied')
    page.locator('#policySave').click()
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent.includes('正在核对')")
    page.reload()
    page.wait_for_url('**/#network')
    page.locator('#limitButton').click()
    assert page.locator('#policySave').is_disabled()
    # Generic denial retains the journal, unlike the explicit pre-submission rejection.
    page.evaluate("window.originalPolicyNow = Date.now; Date.now = () => originalPolicyNow() + 31000")
    page.locator('#policyQuery').click()
    page.wait_for_function("() => !document.getElementById('policyDismiss').hidden")
    page.once('dialog',lambda dialog:dialog.accept())
    page.locator('#policyDismiss').click()
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent.includes('已按设备现有状态关闭')")
    page.evaluate("Date.now = window.originalPolicyNow; delete window.originalPolicyNow")
    page.locator('#policyEnabled').check()
    page.locator('#policyGb').fill('6.5')
    page.locator('#policyResetDay').fill('15')
    page.locator('#policyAckGap').check()
    fixture('network-fallback')
    page.locator('#policySave').click()
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent.includes('正在核对')")
    page.reload()
    page.wait_for_url('**/#network')
    page.locator('#limitButton').click()
    assert page.locator('#policySave').is_disabled()
    fixture('network-applied')
    page.locator('#policyQuery').click()
    # The pending copy also contains 已应用. Wait for the final receipt and
    # the cleared journal before replacing the device sample or reloading.
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent === '设备已应用流量限额。' && document.querySelector('#policyQuery').hidden")
    assert sum(c['op']=='set_network_policy' for c in fixture()['calls'])==3
    page.keyboard.press('Escape')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('ready')

def audit_workspace_accessibility(page,width):
    axe_path=os.getenv('RSH_WORKSPACE_AXE')
    if not axe_path or width not in (390,1440):
        return
    page.emulate_media(reduced_motion='reduce')
    page.evaluate(Path(axe_path).read_text(encoding='utf8'))
    findings=[]
    for route in ('overview','messages','phone','network','hardware','sim','bluetooth',
                  'wifi-setup','gnss','forwarding','security','processes','events','tools','history','account','settings'):
        page.evaluate("p => {location.hash=p}",route)
        page.locator('#page-'+route+'.active').wait_for()
        results=page.evaluate('''async () => (await window.axe.run({
            runOnly:{type:'tag',values:['wcag2a','wcag2aa','wcag21a','wcag21aa']}
        })).violations.map(item=>[item.id,item.nodes.flatMap(node=>node.target)])''')
        if results:
            findings.append((route,results))
    assert not findings,(width,findings)
    print(f'PASS axe workspace {width}px, 17 routes',flush=True)
    page.emulate_media(reduced_motion='no-preference')
    page.evaluate("location.hash='overview'")
    page.locator('#page-overview.active').wait_for()

def verify_wifi_traffic(page, width):
    def refresh():
        page.locator('#refreshButton').evaluate('b=>b.click()')
        page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
    fixture('network-passive')
    for _ in range(3):
        refresh()
    page.wait_for_function("() => document.querySelector('#trafficReceive').textContent==='8.0 kbps'")
    assert page.locator('#trafficSend').text_content() == '200 bps'
    assert page.locator('#trafficSource').inner_text() == 'Wi-Fi'
    assert page.locator('#networkReceiveLabel').text_content() == 'Wi-Fi 接收'
    assert page.locator('#networkSendRate').text_content() == '200 bps'
    assert page.locator('#trafficSources').is_hidden()
    assert page.locator('#limitButton').is_disabled() and page.locator('#networkConnectivity').is_disabled()
    assert 'L' in page.locator('#lineCell').get_attribute('d')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('network-dual')
    refresh()
    page.locator('[data-traffic-source=cellular]').click()
    assert page.locator('#trafficReceive').text_content()=='10.00 Mbps'
    assert page.locator('#networkReceiveLabel').text_content()=='蜂窝下载'
    page.locator('[data-traffic-source=wifi]').click()
    assert page.locator('#trafficReceive').text_content()=='8.0 kbps'
    assert page.locator('#networkReceiveRate').text_content()=='8.0 kbps'
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    if width in (320,390,1440):
        out=Path('.local/workspace-console')
        out.mkdir(parents=True,exist_ok=True)
        page.locator('.traffic-card').screenshot(path=str(out/f'network-speed-{width}.png'),animations='disabled')
    fixture('ready')
    refresh()
    assert page.locator('#trafficReceive').text_content()=='—'
    assert page.locator('#networkSendRate').text_content()=='—'
    assert page.locator('#trafficSources').is_hidden() and page.locator('#trafficSource').is_hidden()
    assert page.locator('#trafficChart').is_hidden()
    print('PASS Wi-Fi counter fallback, separate live charts and passive controls',width)

def verify_gnss(page,width):
    def title(label):
        page.wait_for_function("v=>document.querySelector('#gnssTitle').textContent===v",arg=label)
        assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    title('支持定位，尚未开启')
    assert page.locator('#gnssRaw').text_content()=='未开启'
    assert page.locator('#gnssNmea').text_content()=='未开启'
    assert page.locator('#gnssInterval').text_content()=='30 秒'
    if width in (320,390,1440):
        out=Path('.local/workspace-console')
        out.mkdir(parents=True,exist_ok=True)
        page.locator('#gnssCard').screenshot(path=str(out/f'gnss-{width}.png'),animations='disabled')
    if width!=390:
        return
    fixture('gnss-enabled')
    click(page,'refreshButton')
    title('定位来源已开启')
    assert page.locator('#gnssRaw').text_content()=='已开启'
    assert page.locator('#gnssInterval').text_content()=='每次上报'
    assert '无法确认' in page.locator('#gnssDescription').text_content()
    fixture('gnss-cell')
    page.locator('#gnssRefresh').click()
    title('未报告卫星定位能力')
    assert page.locator('#gnssRaw').text_content()=='不支持'
    for mode,detail in [('gnss-missing','有效'),('gnss-invalid','有效'),('gnss-denied','所有者'),('gnss-unsupported','固件')]:
        fixture(mode)
        page.locator('#gnssRefresh').click()
        title('状态未确认')
        assert detail in page.locator('#gnssDescription').text_content()
        assert all(page.locator('#gnss'+name).text_content()=='—' for name in ('Interval','Raw','Nmea'))
    fixture('ready')
    page.locator('#gnssRefresh').click()
    title('支持定位，尚未开启')
    print('PASS GNSS disabled, enabled without fix claim, cell-only, invalid, denied, legacy and recovery')

def verify_phone_readonly(page):
    def sample(mode,expected):
        fixture(mode)
        click(page,'refreshButton')
        page.wait_for_function("label=>document.querySelector('#page-overview .metric-card:nth-child(2) .metric-bottom strong').textContent===label",arg=expected)
    for mode,label in [('calls-readonly','电话只读'),('calls-unavailable','状态未知')]:
        sample(mode,label)
        for button in ('#phone-dial','#phone-manual-prepare','[data-test=outgoing]','[data-test=incoming]'):
            assert page.locator(button).is_disabled(),button
        assert page.locator('#quickSmsButton').is_enabled()
    sample('ready','当前空闲')
    page.wait_for_function("()=>!document.querySelector('#phone-dial').disabled")
    print('PASS uninstalled and read-only call control, SMS separation and restoration')

def verify_sim_security(page):
    card=lambda **fields:fixture('sim-card',consoleData={'sim':dict(state='pin',protection=True,auto='off',retries=3,puk_retries=10,pin='1234',puk='12345678',**{}) | fields})
    state,feedback=page.locator('#sim-pin-state'),page.locator('#sim-pin-feedback')
    asked=[]
    def answer(dialog):
        asked.append(dialog.message)
        dialog.accept()
    page.on('dialog',answer)
    def submit(**codes):
        for name,value in codes.items():
            page.locator('#sim-pin-'+name).fill(value)
        page.locator('#sim-pin-submit').click()
    card()
    click(page,'sim-pin-refresh')
    expect(state).to_have_text('需要 PIN')
    submit(input='0000')
    expect(feedback).to_have_text('SIM 卡拒绝了输入的密码，本次未生效。剩余 2 次。')
    assert page.locator('#sim-pin-input').input_value()==''
    submit(input='0000')
    expect(feedback).to_contain_text('剩余 1 次')
    # The last attempt is announced before it is spent.
    submit(input='0000')
    expect(state).to_have_text('需要 PUK')
    assert '最后 1 次机会' in asked[-1] and 'PUK' in asked[-1],asked
    expect(feedback).to_have_text('SIM 卡拒绝了输入的密码，本次未生效。PIN 次数已用完，需要 PUK，剩余 10 次。')
    submit(input='12345678',new='4321',repeat='4321')
    expect(state).to_have_text('已解锁')
    page.locator('#sim-pin-change').click()
    before=len(asked)
    submit(input='4321',new='5678',repeat='8765')
    expect(feedback).to_have_text('两次 PIN 输入不一致')
    assert len(asked)==before
    submit(repeat='5678')
    expect(feedback).to_have_text('已完成 · 修改 PIN')
    page.locator('#sim-pin-auto-toggle').click()
    submit(input='5678',repeat='5678')
    expect(page.locator('#sim-pin-auto')).to_contain_text('已开启')
    page.locator('#sim-pin-protect').click()
    submit(input='5678')
    expect(page.locator('#sim-pin-lock')).to_have_text('已关闭')
    # A lost reply is not reported as a wrong code and is not repeated.
    card(state='unlocked',unknown=True,auto='damaged')
    click(page,'sim-pin-refresh')
    expect(page.locator('#sim-pin-auto')).to_have_text('保存的记录已损坏，请清除')
    page.locator('#sim-pin-change').click()
    before=len(fixture()['calls'])
    submit(input='1234',new='5678',repeat='5678')
    expect(feedback).to_contain_text('不会自动重试')
    assert sum(c['op']=='change_sim_pin' for c in fixture()['calls'][before:])==1
    page.locator('#sim-pin-forget').click()
    submit()
    expect(page.locator('#sim-pin-auto')).to_contain_text('已关闭')
    # The card was changed after the form was opened: nothing is sent to it.
    page.locator('#sim-pin-change').click()
    fixture('sim-card',consoleData={'simView':90})
    submit(input='1234',new='5678',repeat='5678')
    expect(feedback).to_contain_text('本次没有提交')
    page.remove_listener('dialog',answer)
    fixture('ready')
    click(page,'sim-pin-refresh')
    expect(state).to_have_text('已解锁')

def verify_read_sync(page):
    # Reads made in another browser reach every page already loaded here.
    fixture('sync-read',consoleData={'summaryRead':[]})
    click(page,'refreshButton')
    old=page.locator('#messageList [data-message="10"]')
    recent=page.locator('#messageList [data-message="39"]')
    expect(old.locator('.unread-dot')).to_have_count(1)
    fixture('sync-read',consoleData={'summaryRead':[10,39]})
    click(page,'refreshButton')
    expect(recent.locator('.unread-dot')).to_have_count(0)
    expect(old.locator('.unread-dot')).to_have_count(0)
    expect(page.locator('#messageList [data-message="11"] .unread-dot')).to_have_count(1)
    assert page.locator('#messageList [data-message]').count()==32
    fixture('ready',consoleData={'summaryRead':[]})
    click(page,'refreshButton')

def verify_device_badge(page, width):
    fixture('ready')
    page.evaluate("location.hash='settings'")
    page.locator('#page-settings.active').wait_for()
    card = page.locator('#badgeCard')
    name = card.locator('#badgeName')
    save = card.locator('#badgeSave')
    writes = lambda: sum(c['op']=='set_device_badge' for c in fixture()['calls'])
    page.wait_for_function("() => !document.querySelector('#badgeName').disabled")
    baseline = writes()
    name.fill('<script>')
    assert save.is_disabled()
    name.fill('客厅一号')
    card.get_by_role('button',name='海蓝').click()
    assert not page.locator('#heroBadge').text_content()
    assert card.evaluate("el=>el.scrollWidth<=el.clientWidth+1")
    undersize = card.evaluate("""el=>[...el.querySelectorAll('button:not([hidden])')].filter(b=>{
      const r=b.getBoundingClientRect();return r.height<44 || r.width<44
    }).map(b=>b.id||b.title)""")
    assert not undersize, (width,undersize)
    out=Path('.local/workspace-console')
    out.mkdir(parents=True,exist_ok=True)
    card.evaluate("e=>e.scrollIntoView({block:'center',behavior:'instant'})")
    card.screenshot(path=str(out/f'device-badge-{width}.png'))
    fixture('badge-lost')
    save.click()
    page.wait_for_function("() => document.querySelector('#workspaceModel').textContent==='客厅一号'")
    assert writes()==baseline+1
    assert all(page.locator('#'+ident).text_content()=='客厅一号' for ident in ['smsBadge','phoneBadge','heroBadge'])
    assert '客厅一号' not in page.title() and '客厅一号' not in page.url
    assert not page.evaluate("() => JSON.stringify([sessionStorage,localStorage]).includes('客厅一号')")
    if os.getenv('RSH_BADGE_ONLY') == '1':
        fixture('ready')
        page.evaluate("location.hash='overview'")
        page.locator('#page-overview.active').wait_for()
        assert page.locator('#heroBadge').is_visible()
        page.screenshot(path=str(out/f'badge-overview-{width}.png'),animations='disabled')
        page.evaluate("location.hash='settings'")
        page.wait_for_function("() => document.querySelector('#page-settings.active') && !document.querySelector('#badgeName').disabled")
    fixture('badge-conflict')
    name.fill('实验号')
    save.click()
    card.locator('#badgeUndo').get_by_text('采用设备值').wait_for()
    assert save.is_disabled() and name.input_value()=='实验号'
    assert page.locator('#workspaceModel').text_content()=='书房二号'
    assert writes()==baseline+2
    card.locator('#badgeUndo').click()
    assert name.input_value()=='书房二号'
    fixture('badge-denied')
    card.locator('#badgeRead').click()
    page.wait_for_function("() => !document.querySelector('#smsBadge').textContent")
    assert not name.input_value() and name.is_disabled()
    fixture('ready')
    card.locator('#badgeRead').click()
    page.wait_for_function("() => !document.querySelector('#badgeName').disabled")
    card.locator('#badgeClear').click()
    save.click()
    page.wait_for_function("() => !document.querySelector('#phoneBadge').textContent")
    assert writes()==baseline+3
    print('PASS device badge, real read-back after lost write, stale draft, owner loss and reset',width)


def verify_finder(page, width):
    def keyboard(opened):
        if width <= 760:
            # A mobile viewport may stay occluded until *after* hashchange
            # and focus. Exercise the real resize handler in both states.
            assert page.evaluate("""opened => {
                const v = window.visualViewport;
                if (opened) Object.defineProperty(v, 'height', {
                    configurable:true, value:innerHeight - 340
                });
                else delete v.height;
                v.dispatchEvent(new Event('resize'));
                return document.documentElement.classList.contains('keyboard-open') === opened;
            }""", opened)

    def visible_target(target):
        target.wait_for()
        keyboard(False)
        assert target.evaluate("""e => {
            const r = e.getBoundingClientRect();
            return e === document.activeElement && r.top < innerHeight - 48 &&
              r.top >= document.querySelector('header.topbar').getBoundingClientRect().bottom;
        }"""), (width, target.bounding_box())

    before = len(fixture()['calls'])
    trigger = page.locator('#findFeature')
    dialog = page.locator('#finderModal')
    query = page.locator('#finderQuery')
    choices = dialog.get_by_role('option')
    if width <= 760:
        page.locator('#menuButton').click()
    trigger.click()
    query.wait_for()
    assert query.evaluate("e=>document.activeElement===e")
    assert choices.count() >= 30
    assert dialog.evaluate("e=>e.scrollWidth<=e.clientWidth && e.querySelector('.modal').scrollHeight<=e.querySelector('.modal').clientHeight+1")
    out = Path('.local/workspace-console')
    out.mkdir(parents=True,exist_ok=True)
    dialog.locator('.modal').screenshot(path=str(out/f'finder-{width}.png'))
    query.fill('固件')
    query.evaluate("e=>e.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,isComposing:true}))")
    assert query.is_visible()
    query.fill('本地未匹配123')
    assert page.locator('#finderEmpty').is_visible() and not choices.count()
    query.press('Enter')
    assert query.is_visible() and not query.get_attribute('aria-activedescendant')
    query.fill('网络')
    assert choices.count() > 1
    query.press('ArrowUp')
    assert choices.last.get_attribute('aria-selected') == 'true'
    query.press('ArrowDown')
    assert query.get_attribute('aria-activedescendant') == choices.first.get_attribute('id')
    query.press('Escape')
    assert trigger.evaluate("e=>document.activeElement===e") and query.input_value() == ''
    trigger.click()
    query.fill('分机')
    keyboard(True)
    query.press('Enter')
    sip = page.locator('#page-settings.active .sip-card.finder-highlight')
    visible_target(sip)
    assert not dialog.is_visible() and not page.locator('#sidebar.open').count()
    nav=page.locator('#settingsShortcuts')
    expect(nav.locator('button')).to_have_count(6)
    page.evaluate("window.scrollTo({top:0,behavior:'instant'})")
    assert nav.evaluate("el=>el.scrollWidth<=el.clientWidth+1 && [...el.children].every(b=>b.scrollWidth<=b.clientWidth+1 && b.getBoundingClientRect().height>=44)")
    page.screenshot(path=str(out/f'settings-{width}.png'), animations='disabled')
    for label,selector in [('设备标识','#badgeCard'),('到期提醒','#prepaidSettingsCard'),('固件更新','.update-card'),
                           ('家庭座机','.sip-card'),('USB 供网','.usb-share-card'),('维护诊断','#diagnosticsButton')]:
        nav.get_by_role('button',name=label,exact=True).click()
        target=page.locator('#page-settings.active '+selector)
        assert target.evaluate("""e=>{
            const card=e.closest('.card'), r=card.getBoundingClientRect();
            return document.activeElement===card && card.classList.contains('finder-highlight') &&
              r.top>=document.querySelector('header.topbar').getBoundingClientRect().bottom &&
              r.top<innerHeight-70;
        }"""), label
        assert not page.locator('#firmwareModal').is_visible()
    page.keyboard.press('Control+k')
    query.fill('USB 供网')
    keyboard(True)
    choices.first.click()
    visible_target(page.locator('#page-settings.active .usb-share-card.finder-highlight'))
    page.keyboard.press('Control+k')
    query.fill('拨号')
    query.press('Enter')
    page.locator('#page-phone.active').wait_for()
    number = page.locator('#phone-number')
    number.fill('123')
    assert number.evaluate("e=>e.dispatchEvent(new KeyboardEvent('keydown',{key:'k',ctrlKey:true,bubbles:true,cancelable:true}))")
    assert not dialog.is_visible()
    number.evaluate("e=>e.blur()")
    page.keyboard.press('Control+k')
    query.fill('主题')
    query.press('Enter')
    page.locator('#themeModal.open').wait_for()
    assert not dialog.is_visible()
    page.keyboard.press('Escape')
    assert number.input_value() == '123'
    number.fill('')
    number.evaluate("e=>e.blur()")
    page.keyboard.press('Control+k')
    query.fill('回滚')
    query.press('Enter')
    page.locator('#page-settings.active .finder-highlight #checkUpdate').wait_for()
    assert not page.locator('#firmwareModal').is_visible()
    assert '本地未匹配' not in page.url
    assert not any(c['op'] in ['sip_configure','sip_set_lines','sip_edit_accounts','call_dial','call_dtmf','usb_share_set','update_install']
                   for c in fixture()['calls'][before:])
    print('PASS finder routes, focus, theme, keyboard, no action or query replay', width)


def verify_usb_dns(page,width):
    card=page.locator('.usb-share-card')
    dns=page.locator('#usb-share-dns')
    save=page.locator('#usb-dns-save')
    primary=page.locator('#usb-dns-primary')
    secondary=page.locator('#usb-dns-secondary')
    refresh=page.locator('#usb-share-read')
    status=page.locator('#usb-share-state')
    def writes():
        return sum(c['op']=='usb_share_set' for c in fixture()['calls'])
    fixture('usb-legacy')
    refresh.click()
    expect(dns).to_be_enabled()
    expect(page.locator('#usb-dns-custom')).to_be_disabled()
    fixture('usb-unplugged')
    refresh.click()
    expect(page.locator('#usb-link-text')).to_have_text('未连接')
    fixture('usb-dual')
    refresh.click()
    expect(page.locator('#usb-share-ipv6')).to_have_text('可自动获取地址和路由')
    expect(page.locator('#usb-wifi-text')).to_have_text('已就绪')
    expect(page.locator('.topbar-insights')).to_have_count(1)
    if width<=1720:
        expect(page.locator('.topbar + .topbar-insights')).to_have_count(1)
        card.evaluate("el => el.scrollIntoView({block:'start',behavior:'instant'})")
        bounds=page.locator('.topbar').bounding_box()
        assert bounds['height']<=94 and abs(bounds['y'])<1, bounds
        assert page.locator('#deviceTopbar').bounding_box()['y']<0
        if width<=760:
            expect(page.locator('#menuButton')).to_be_visible()
        page.screenshot(path=str(Path('.local/workspace-console')/f'usb-settings-{width}.png'),animations='disabled')
    start=writes()
    dns.select_option('custom')
    primary.fill('10.55.0.2')
    expect(save).to_be_disabled()
    primary.fill('192.168.50.1')
    secondary.fill('192.168.50.1')
    expect(save).to_be_disabled()
    secondary.fill('10.0.0.10')
    page.locator('#usb-dns-primary6').fill('2606:4700:4700::1111')
    page.locator('#usb-dns-secondary6').fill('2606:4700:4700::1001')
    expect(save).to_be_enabled()
    expect(refresh).to_be_disabled()
    expect(page.locator('#usb-share-toggle')).to_be_disabled()
    if width==390:
        # Crossing the compact breakpoint must move the same live controls
        # without creating duplicates, resetting the form or submitting it.
        original=page.viewport_size
        panel=page.locator('#deviceTopbar').element_handle()
        try:
            page.set_viewport_size({**original,'width':1920})
            expect(page.locator('.topbar .topbar-insights #deviceTopbar')).to_have_count(1)
            assert panel.evaluate("el=>el===document.querySelector('#deviceTopbar')")
        finally:
            page.set_viewport_size(original)
            panel.dispose()
        expect(page.locator('.topbar + .topbar-insights #deviceTopbar')).to_have_count(1)
        expect(page.locator('#deviceTopbar')).to_have_count(1)
        expect(primary).to_have_value('192.168.50.1')
        expect(save).to_be_enabled()
    assert writes()==start
    assert card.evaluate('el=>el.scrollWidth<=el.clientWidth+1')
    out=Path('.local/workspace-console')
    out.mkdir(parents=True,exist_ok=True)
    old=page.viewport_size
    try:
        page.set_viewport_size(dict(width=width,height=int(card.bounding_box()['height'])+520))
        card.evaluate("e=>window.scrollBy({top:e.getBoundingClientRect().top-document.querySelector('.topbar').getBoundingClientRect().bottom-10,behavior:'instant'})")
        card.screenshot(path=str(out/f'usb-dns-{width}.png'),animations='disabled')
    finally:
        page.set_viewport_size(old)
    save.click()
    expect(status).to_contain_text('DNS 已保存')
    assert writes()==start+1
    expect(primary).to_have_value('192.168.50.1')
    expect(refresh).to_be_enabled()
    expect(page.locator('#usb-share-toggle')).to_be_enabled()
    primary.fill('192.168.3.1')
    page.locator('#usb-dns-cancel').click()
    expect(primary).to_have_value('192.168.50.1')
    assert writes()==start+1
    fixture('usb-conflict')
    dns.select_option('quad9')
    save.click()
    expect(status).to_contain_text('其他页面')
    expect(page.locator('#usb-share-toggle')).to_be_disabled()
    fixture('ready')
    refresh.click()
    expect(dns).to_have_value('cloudflare')
    print('PASS USB DNS drafts, unsupported helper, cable state, stale edit, single save',width)


def verify_sip_phones(page,width):
    fixture('ready')
    card=page.locator('.sip-card')
    state=page.locator('#sip-state')
    lines=card.locator('.sip-line')
    row=lambda n: card.locator(f'[data-ext="{n}"]')
    switch=lambda n,p: row(n).locator(f'[data-use="{p}"]')
    operations=lambda action:sum(c['op']==action for c in fixture()['calls'])
    baseline=operations('sip_configure')
    page.locator('#sip-create').click()
    expect(page.locator('#sip-secrets')).to_contain_text('203  '+'3'*24)
    expect(page.locator('#sip-server')).to_have_text('192.168.1.49:5060')
    expect(page.locator('#sip-phones')).to_have_text('2 / 3 已注册')
    expect(lines).to_have_count(3)
    expect(lines.locator('.sip-line-id span')).to_have_text(['已注册','离线','已注册'])
    assert card.evaluate('el=>el.scrollWidth<=el.clientWidth+1')
    page.locator('#sip-hide').click()
    assert page.locator('#sip-secrets').text_content()==''
    page.locator('#sip-read').click()
    expect(page.locator('#sip-off')).to_be_enabled()
    assert page.locator('#sip-secrets').text_content()==''
    row(201).locator('input.sip-room').fill('<img>')
    expect(page.locator('#sip-save')).to_be_disabled()
    row(201).locator('input.sip-room').fill('客厅')
    switch(203,'ring').uncheck()
    expect(page.locator('#sip-read')).to_be_disabled()
    expect(page.locator('#sip-create')).to_be_disabled()
    page.locator('#sip-cancel').click()
    expect(switch(203,'ring')).to_be_checked()
    expect(row(201).locator('input.sip-room')).to_have_value('')
    start=operations('sip_set_lines')
    for n,room in enumerate(['客厅','书房','卧室'],201):
        row(n).locator('input.sip-room').fill(room)
    switch(203,'ring').uncheck()
    switch(201,'outbound').uncheck()
    expect(page.locator('#sip-summary')).to_have_text('2 台响铃 · 2 台可外拨')
    fixture('sip-busy')
    page.locator('#sip-save').click()
    expect(state).to_contain_text('设备正忙')
    expect(page.locator('#sip-save')).to_be_enabled()
    expect(switch(203,'ring')).not_to_be_checked()
    fixture('sip-lost')
    page.locator('#sip-save').click()
    expect(state).to_contain_text('已核对')
    assert operations('sip_set_lines')==start+2
    expect(switch(201,'outbound')).not_to_be_checked()
    expect(row(203).locator('input.sip-room')).to_have_value('卧室')
    assert card.evaluate('e=>e.scrollWidth<=e.clientWidth+1 && Array.from(e.querySelectorAll(".sip-line")).every(row=>row.scrollWidth<=row.clientWidth+1)')
    assert not page.locator('#sip-secrets').text_content()
    out=Path('.local/workspace-console')
    out.mkdir(parents=True,exist_ok=True)
    old=page.viewport_size
    try:
        page.set_viewport_size(dict(width=width,height=int(card.bounding_box()['height'])+520))
        card.evaluate("e=>window.scrollBy({top:e.getBoundingClientRect().top-document.querySelector('.topbar').getBoundingClientRect().bottom-10,behavior:'instant'})")
        card.screenshot(path=str(out/f'sip-lines-{width}.png'),animations='disabled')
    finally:
        page.set_viewport_size(old)
    switch(201,'outbound').check()
    page.once('dialog',lambda d:d.dismiss())
    page.locator('#sip-save').click()
    assert operations('sip_set_lines')==start+2
    page.locator('#sip-cancel').click()
    fixture('sip-stale')
    switch(202,'ring').uncheck()
    page.locator('#sip-save').click()
    expect(state).to_contain_text('已在别处修改')
    expect(switch(202,'ring')).to_be_checked()
    fixture('ready')
    switch(202,'outbound').uncheck()
    page.locator('#sip-save').click()
    expect(state).to_contain_text('已保存分机设置')
    assert operations('sip_configure')==baseline+1
    fixture('sip-legacy')
    page.locator('#sip-read').click()
    expect(page.locator('#sip-phones')).to_have_text('201 已注册 · 202 离线 · 203 已注册')
    expect(page.locator('#sip-routing')).to_be_hidden()
    fixture('sip-denied')
    page.locator('#sip-read').click()
    expect(page.locator('#sip-create')).to_be_disabled()
    expect(page.locator('#sip-phones')).to_have_text('—')
    expect(lines).to_have_count(0)
    fixture('ready')
    page.locator('#sip-read').click()
    expect(page.locator('#sip-off')).to_be_enabled()
    expect(switch(202,'outbound')).not_to_be_checked()
    page.locator('#sip-maintenance summary').click()
    page.once('dialog',lambda d:d.accept())
    page.locator('#sip-off').click()
    expect(page.locator('#sip-phones')).to_have_text('未开启')
    assert operations('sip_configure')==baseline+2
    print('PASS SIP registration, secret removal, permissions, stale edit, lost ACK, busy, legacy and disable',width)
    fixture('sip-edit')
    page.locator('#sip-read').click()
    expect(page.locator('#sip-read')).to_be_enabled()
    base=operations('sip_edit_accounts')
    create,reset,choose,number,secret,drawer=[page.locator('#sip-'+x) for x in ('create','reset','target','count','secrets','maintenance')]
    def open_drawer():
        if not drawer.evaluate('e=>e.open'):
            drawer.locator('summary').click()
    def agree(button):
        page.once('dialog',lambda d:d.accept())
        button.click()
        expect(page.locator('#sip-read')).to_be_enabled()
    number.select_option('1')
    agree(create)
    expect(secret).to_have_text('201  '+'1'*24)
    expect(lines).to_have_count(1)
    page.locator('#sip-hide').click()
    open_drawer()
    expect(create).to_be_disabled()
    number.select_option('3')
    expect(page.locator('#sip-count-note')).to_contain_text('202、203')
    agree(create)
    expect(lines).to_have_count(3)
    expect(secret).to_contain_text('202  '+'2'*24)
    assert '201' not in secret.text_content()
    page.locator('#sip-hide').click()
    open_drawer()
    expect(reset).to_be_disabled()
    choose.select_option('202')
    assert drawer.evaluate('el=>el.scrollWidth<=el.clientWidth+1')
    drawer.screenshot(path=str(Path('.local/workspace-console')/f'sip-accounts-{width}.png'),animations='disabled')
    page.once('dialog',lambda d:d.dismiss())
    reset.click()
    assert operations('sip_edit_accounts')==base+2
    agree(reset)
    expect(secret).to_have_text('202  '+'2'*24)
    page.locator('#sip-hide').click()
    for mode,part in [('sip-edit-stale','其他页面'),('sip-edit-busy','设备正忙'),('sip-edit-lost','不会重复提交')]:
        fixture(mode)
        open_drawer()
        choose.select_option('203')
        agree(reset)
        expect(state).to_contain_text(part)
        assert not secret.text_content()
    assert operations('sip_edit_accounts')==base+6
    fixture('sip-edit')
    open_drawer()
    number.select_option('2')
    agree(create)
    expect(lines).to_have_count(2)
    assert not secret.text_content()
    open_drawer()
    choose.select_option('all')
    agree(reset)
    expect(secret).to_contain_text('201  '+'1'*24)
    assert '203' not in secret.text_content()
    open_drawer()
    agree(page.locator('#sip-off'))
    expect(page.locator('#sip-phones')).to_have_text('未开启')
    assert not secret.text_content()
    assert operations('sip_edit_accounts')==base+9 and operations('sip_configure')==baseline+2
    fixture('ready')
    print('PASS SIP add/remove, single reset, selective secrets, cancellation and no retransmit',width)


def verify_device_health(page):
    fixture('ready')
    page.evaluate("location.hash='hardware'")
    page.locator('#page-hardware.active').wait_for()
    click(page,'refreshButton')
    expect(page.locator('#deviceHealthState')).to_have_text('2 项需处理')
    expect(page.locator('#healthSignals [data-signal=storage] small')).to_contain_text('387 MiB')
    expect(page.locator('#healthSignals [data-signal=last_shutdown] small')).to_contain_text('13 秒')
    expect(page.locator('#radioEvidence strong')).to_have_text(['本次启动','上次启动'])
    expect(page.locator('#radioEvidence')).to_contain_text('9 秒后')
    expect(page.locator('#deviceHealthScore')).to_be_visible()
    page.locator('#deviceHealthScore summary').click()
    expect(page.locator('#healthRatingRows')).to_contain_text('调制解调器复位')
    expect(page.locator('#healthRatingRows strong').last).to_have_text('−15')
    page.locator('#deviceHealthScore summary').click()
    page.locator('#healthStorageBox summary').click()
    expect(page.locator('#healthStorageData dd')).to_have_text(['10–20%','未知','正常','142 MiB','0 次','4 秒前'])
    assert 'synthetic private marker' not in page.locator('.device-health-card').inner_text()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    width=page.viewport_size['width']
    out=Path('.local/workspace-console')
    out.mkdir(parents=True,exist_ok=True)
    def capture_card(selector, name):
        # Give tall cards room between the two sticky bars without changing
        # any CSS or obscuring the actual page under test.
        old=page.viewport_size
        card=page.locator(selector)
        try:
            page.set_viewport_size(dict(width=width,height=max(old['height'],int(card.bounding_box()['height'])+480)))
            card.evaluate("e=>window.scrollBy({top:e.getBoundingClientRect().top-document.querySelector('.topbar').getBoundingClientRect().bottom-12,behavior:'instant'})")
            card.screenshot(path=str(out/f'{name}-{width}.png'),animations='disabled')
        finally:
            page.set_viewport_size(old)
    capture_card('.device-health-card','health')
    page.locator('#healthStorageBox summary').click()
    charts=page.locator('#healthCharts .health-chart')
    expect(charts).to_have_count(6)
    expect(page.locator('#healthGaps')).to_contain_text('缺测 2 段')
    assert page.locator('#healthCharts .health-gap').count()==12
    page.locator('[data-health-window="1440"]').click()
    expect(page.locator('[data-health-window="1440"]')).to_have_attribute('aria-pressed','true')
    page.wait_for_function("()=>+document.querySelector('#healthCursor').max>200")
    with page.expect_download() as downloaded:
        page.locator('#healthExport').click()
    assert downloaded.value.suggested_filename=='rustsimhub-trend-1440min.csv'
    csv_text=Path(downloaded.value.path()).read_text(encoding='utf-8')
    assert csv_text.startswith('kind,utc,age_seconds,end_age_seconds,point_seconds,cpu_percent,')
    assert csv_text.count('gap,')==2 and csv_text.count('sample,')>200 and 'private' not in csv_text
    assert all(len(row.split(','))==14 for row in csv_text.splitlines())
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    capture_card('.health-trend-card','trends')
    latest=page.locator('#healthTrendState').text_content()
    page.locator('#healthCursor').press('Home')
    assert page.locator('#healthTrendState').text_content()!=latest
    page.locator('#healthTableBox summary').click()
    # The toggle event arrives after the click returns.
    page.wait_for_function("()=>document.querySelectorAll('#healthTable tr').length>200")
    page.locator('#healthTableBox summary').click()
    fixture('health-stale')
    click(page,'healthRefresh')
    expect(page.locator('#healthSignals')).to_be_hidden()
    expect(page.locator('#healthStorageData dd')).to_have_count(0)
    expect(page.locator('#radioEvidence')).to_be_hidden()
    expect(page.locator('#radioEvidence strong')).to_have_count(0)
    expect(page.locator('#healthRatingRows')).not_to_contain_text('调制解调器复位')
    expect(page.locator('#deviceHealthOk')).to_contain_text('已过期')
    fixture('health-mismatch')
    click(page,'healthRefresh')
    expect(page.locator('#healthExport')).to_be_disabled()
    expect(charts).to_have_count(0)
    fixture('ready')
    page.locator('[data-health-window="60"]').click()
    expect(page.locator('#healthExport')).to_be_enabled()
    # The bell groups by line. Reading it here changes nothing on the device.
    expect(page.locator('#notificationCount')).to_have_text('6')
    click(page,'notificationButton')
    expect(page.locator('#deviceNotices h3')).to_have_text(['设备','线路 7 · 当前 SIM','线路 4 · 以前的 SIM'])
    click(page,'markRead')
    expect(page.locator('#notificationCount')).to_be_hidden()
    page.locator('#deviceNotices a[href="#forwarding"]').first.click()
    page.locator('#page-forwarding.active').wait_for()
    expect(page.locator('#notificationDrawer')).not_to_have_class('drawer-backdrop open')
    page.evaluate("location.hash='tools'")
    page.locator('#page-tools.active').wait_for()
    before=len(fixture()['calls'])
    click(page,'diagnoseRun')
    expect(page.locator('#diagnoseResult .diagnose-area')).to_have_count(3)
    changed=[c['op'] for c in fixture()['calls'][before:] if c['op'].startswith(('set_','submit_','prepare_','delete_'))]
    assert changed==[],changed
    with page.expect_download() as download:
        click(page,'diagnoseDownload')
    report=json.loads(Path(download.value.path()).read_text())
    assert report['format']=='rustsimhub-diagnosis' and len(report['areas'])==3
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    # A refused read clears old results instead of presenting them as current.
    fixture('health-denied')
    click(page,'diagnoseRun')
    expect(page.locator('#diagnoseState')).to_have_text('需要所有者账户才能查看')
    expect(page.locator('#diagnoseActions')).to_be_hidden()
    expect(page.locator('#deviceHealthScore')).to_be_hidden()
    expect(page.locator('#healthRatingRows li')).to_have_count(0)
    expect(page.locator('#radioEvidence strong')).to_have_count(0)
    expect(page.locator('#healthExport')).to_be_disabled()
    expect(page.locator('#healthSignals')).to_be_hidden()
    expect(page.locator('#notificationCount')).to_be_hidden()
    fixture('ready')
    page.evaluate("location.hash='hardware'")
    page.locator('#page-hardware.active').wait_for()
    print('PASS device health, unmeasured intervals, notices by line, redacted diagnosis and refused reads')

def verify_forward_access(page):
    def enter(mode):
        page.evaluate("location.hash='hardware'")
        page.locator('#page-hardware.active').wait_for()
        fixture(mode)
        page.evaluate("location.hash='forwarding'")
        page.locator('#page-forwarding.active').wait_for()
    enter('forward-combined')
    scope=page.locator('#fw-scope')
    expect(scope).to_have_text('规则范围 · 短信全文、未接来电、已接来电、主动拒接、主动呼叫')
    assert scope.evaluate('e=>e.getBoundingClientRect().right<=innerWidth && e.scrollWidth<=e.clientWidth+1')
    assert page.locator('#fw-last-failure').text_content()=='无'
    enter('forward-config')
    page.wait_for_function("()=>document.querySelector('#fw-record-hint').textContent.includes('设备未提供投递服务')")
    assert page.locator('#fw-next').is_hidden() and page.locator('#forwarding-toggle').is_disabled()
    assert page.locator('#forwarding-add-rule').is_enabled()
    enter('forward-denied')
    page.wait_for_function("()=>document.querySelector('#forwarding-state').textContent.includes('所有者')")
    assert page.locator('#forwarding-target-empty').is_hidden() and page.locator('#forwarding-rule-empty').is_hidden()
    assert scope.is_hidden() and scope.text_content()==''
    assert page.locator('#fw-log-kind').is_disabled() and page.locator('#forwarding-add-rule').is_disabled()
    assert page.locator('#fw-next').is_hidden()
    fixture('ready')
    page.locator('#forwarding-receipts-refresh').click()
    page.wait_for_function("()=>!document.querySelector('#forwarding-add-rule').disabled")
    print('PASS forwarding configuration without delivery and permission loss with recovery')

def download_diagnostics(page,button):
    with page.expect_download() as downloaded:
        page.locator('#'+button).click()
    artifact=downloaded.value
    assert artifact.suggested_filename=='rustsimhub-diagnostics.json'
    body=artifact.path().read_text(encoding='utf-8')
    data=json.loads(body)
    assert data['format']==1 and data['address']=={'valid':True,'scheme':'http','host':'redacted'}
    assert data['device_pin_present'] is True and data['session']=='authenticated'
    assert set(data)=={'format','address','device_pin_present','certificate','session','remote_path','business','operation','safety'}
    assert origin not in body and ('127.0.0.1' not in body) and 'fixture-admin' not in body
    return data


def verify_mobile_sidebar(page):
    viewport = page.viewport_size
    menu = page.locator('#menuButton')
    sidebar = page.locator('#sidebar')
    close = page.locator('#sidebarClose')
    theme = page.locator('#themeButton')
    initial_theme = page.locator('html').get_attribute('data-theme')
    page.locator('.mobile-nav [data-page="phone"]').click()
    page.locator('#page-phone.active').wait_for()
    number = page.locator('#phone-number')
    number.fill('0123')
    menu.click()

    page.keyboard.press('5')
    assert number.input_value() == '0123'
    page.keyboard.press('Backspace')
    assert number.input_value() == '0123'
    assert menu.get_attribute('aria-expanded') == 'true'
    assert page.locator('.main').evaluate('el => el.inert')
    assert page.locator('.mobile-nav').evaluate('el => el.inert')
    assert page.locator('#sidebar [aria-current="page"]').evaluate('el => el === document.activeElement')
    links = sidebar.locator('a[href]:visible, button:enabled:visible')
    links.last.focus()
    page.keyboard.press('Tab')
    assert links.first.evaluate('el => el === document.activeElement')
    page.keyboard.press('Shift+Tab')
    assert links.last.evaluate('el => el === document.activeElement')

    page.keyboard.press('Escape')
    assert menu.get_attribute('aria-expanded') == 'false'
    assert menu.evaluate('el => el === document.activeElement')
    assert not page.locator('.main').evaluate('el => el.inert')
    assert sidebar.evaluate('el => el.inert')
    number.fill('')

    menu.click()
    close.click()
    assert menu.get_attribute('aria-expanded') == 'false'
    assert menu.evaluate('el => el === document.activeElement')
    menu.click()
    sidebar.locator('[data-page="gnss"]').click()
    heading = page.locator('#page-gnss.active h1')
    heading.wait_for()
    assert heading.evaluate('el => el === document.activeElement')
    assert menu.get_attribute('aria-expanded') == 'false'

    theme.click()
    page.locator('[data-theme-choice="arctic"]').click()
    page.keyboard.press('Escape')
    assert theme.evaluate('el => el === document.activeElement')
    menu.click()
    page.set_viewport_size(dict(width=960, height=viewport['height']))
    page.wait_for_function("() => document.querySelector('#menuButton').getAttribute('aria-expanded') === 'false'")
    assert close.is_hidden() and menu.is_hidden()
    assert not sidebar.evaluate('el => el.inert')
    assert not page.locator('.main').evaluate('el => el.inert')
    assert page.locator('html').get_attribute('data-theme') == 'arctic'
    sidebar.locator('[data-page="overview"]').click()
    page.locator('#page-overview.active').wait_for()

    page.set_viewport_size(viewport)
    page.wait_for_function("() => document.querySelector('#sidebar').inert")
    theme.click()
    page.locator(f'[data-theme-choice="{initial_theme}"]').click()
    page.keyboard.press('Escape')
    assert theme.evaluate('el => el === document.activeElement')
    assert page.locator('html').get_attribute('data-theme') == initial_theme
    print('PASS mobile sidebar focus, phone-key isolation, desktop resize and theme')


def verify_topbar_counts(page, width):
    assert page.locator('.heading-dot').count() == 0
    status = page.locator('#nknTopbarCounts [data-status]')
    expect(status).to_be_visible()
    assert status.evaluate("""el => {
        const previous = el.textContent;
        try {
            el.textContent = '官方主网兜底 · 19:38:58';
            const range = document.createRange();
            range.selectNodeContents(el);
            const card = el.closest('#nknTopbarCounts').getBoundingClientRect();
            const r = range.getBoundingClientRect();
            return el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1 &&
                r.right <= card.right && r.bottom <= card.bottom + 1;
        } finally {
            el.textContent = previous;
        }
    }"""), width


def verify_topbar_device(page, width):
    verify_topbar_counts(page, width)
    address = page.locator('#topbarAddress')
    number = page.locator('#topbarLineNumber')
    operator = page.locator('#topbarOperator')
    technology = page.locator('#page-overview .signal-meta > div:first-child strong')
    rates = page.locator('#topbarDataRates')
    switch = page.locator('#topbarDataSwitch')
    modal = page.locator('#mobileDataModal')
    confirm = page.locator('#mobileDataConfirm')
    expect(address).to_have_text('127.0.0.1')
    assert address.evaluate("""element => {
        const range = document.createRange();
        range.selectNodeContents(element);
        return range.getClientRects().length === 1;
    }"""), width
    expect(page.locator('#topbarSignal')).to_have_count(0)

    def refresh(mode, expected):
        fixture(mode)
        # A line reply may momentarily reuse the preceding sample. A missing
        # diagnostics response also clears the bar before the basic reply.
        # Observe *this* refresh from synchronous start through both reads.
        assert page.locator('#refreshButton').evaluate("""button => {
            button.click();
            return document.querySelector('#syncTime').textContent === '更新中…';
        }""")
        page.wait_for_function("""() => {
            const sync = document.querySelector('#syncTime').textContent;
            return sync.startsWith('刚刚') || sync.endsWith('更新失败');
        }""")
        assert page.locator('#deviceTopbar').get_attribute('data-data-state') == expected, mode

    refresh('topbar-active','on')
    expect(number).to_have_text('+12025550123')
    expect(operator).to_have_text('中国联通')
    expect(page.locator('#overviewCellDetail')).to_contain_text('中国联通')
    expect(technology).to_have_text('4G LTE')
    expect(page.locator('#topbarDataRx')).to_have_text('10.00 Mbps')
    expect(page.locator('#topbarDataTx')).to_have_text('5.00 Mbps')
    expect(rates).to_be_visible()
    for mode, label in (
        ('topbar-local', '4G FDD-LTE'),
        ('topbar-cn-prefix', '4G TD-LTE'),
        ('topbar-cn-plus', '4G LTE'),
    ):
        refresh(mode,'on')
        expect(number).to_have_text('+86 131 0000 1234')
        expect(technology).to_have_text(label)
        assert number.evaluate('el => el.scrollWidth <= el.clientWidth'), width
    for mode, expected in [('topbar-hk','+852 5000 1234'), ('topbar-pt','+351 910 000 123')]:
        refresh(mode,'on')
        expect(number).to_have_text(expected)
        expect(page.locator('#topbarOperatorLabel')).to_have_text('漫游网络')
        signal = page.locator('#page-overview .signal-card')
        expect(signal).to_be_visible()
        expect(signal.locator('.signal-meta > div:nth-child(2) span')).to_have_text('漫游网络')
        expect(signal.locator('.gauge-number strong')).to_have_text('81')
        expect(page.locator('#overviewRegistration')).to_have_text('漫游')
        button=page.locator('#overviewForwardCheck')
        before=len(fixture()['calls'])
        button.click()
        expect(page.locator('#overviewForwardState')).to_have_text('运行中' if mode=='topbar-hk' else '待核对')
        expect(page.locator('#overviewForwardDetail')).to_contain_text('队列为空' if mode=='topbar-hk' else '失败 2')
        assert page.locator('#overviewForward a').get_attribute('href')=='#forwarding'
        assert page.locator('#overviewForward').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
        ops=[c['op'] for c in fixture()['calls'][before:] if c['op'].startswith('forwarding_')]
        assert ops==['forwarding_status'],ops
        if os.getenv('RSH_TOPBAR_SCREENSHOTS'):
            destination=Path(os.environ['RSH_TOPBAR_SCREENSHOTS'])
            destination.mkdir(parents=True, exist_ok=True)
            page.locator('.overview-links').evaluate("e=>e.scrollIntoView({block:'center',behavior:'instant'})")
            page.locator('.overview-links').screenshot(path=str(destination/f'links-{mode}-{width}.png'),animations='disabled')
            signal.screenshot(path=str(destination/f'radio-{width}.png'),animations='disabled')
        assert signal.evaluate('e=>e.scrollWidth<=e.clientWidth+1'), width
        for field in (operator, rates):
            assert field.evaluate('el => el.scrollWidth <= el.clientWidth'), width
        expect(operator).to_have_text('中国联通')
        assert number.evaluate('el => el.scrollWidth <= el.clientWidth'), width
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), width
    out = Path(os.getenv('RSH_TOPBAR_SCREENSHOTS', '.local/workspace-console'))
    out.mkdir(parents=True, exist_ok=True)

    fixture('forward-denied')
    page.locator('#overviewForwardCheck').click()
    expect(page.locator('#overviewForwardState')).to_have_text('读取失败')
    assert page.locator('#overviewForward').get_attribute('data-state')!='online'
    print('PASS separate roaming registration and manual forwarding health, failed jobs and denied reads',width)
    refresh('topbar-ims','off')
    assert page.locator('#topbarDataState').text_content()=='数据关闭'
    expect(rates).to_be_hidden()
    refresh('topbar-basic-ambiguous','unknown')
    assert page.locator('#topbarDataState').text_content()=='状态未知'
    refresh('topbar-basic-down','off')
    assert page.locator('#topbarDataState').text_content()=='数据关闭'
    expect(operator).to_have_text('中国联通')
    refresh('topbar-denied','unknown')
    expect(number).to_have_text('号码未提供')
    expect(operator).to_have_text('未知')
    expect(rates).to_be_hidden()
    expect(switch).to_be_disabled()

    start_roaming=len(fixture()['calls'])
    for mode in ('topbar-roam-off','topbar-roam-profile'):
        refresh(mode,'off')
        why=page.locator('#dataUnavailable')
        expect(why).to_have_text('漫游受限')
        expect(switch).to_be_disabled()
        missing_profile='设备也没有可用的普通蜂窝数据配置。' if mode=='topbar-roam-off' else ''
        expect(why).to_have_attribute('title',
            '当前 SIM 卡正在漫游。此版本仅支持在归属网络开启普通蜂窝数据。' +
            missing_profile + '接收短信不需要打开流量，转发可使用 Wi-Fi。')
        why.click()
        expect(modal).to_be_visible()
        expect(confirm).to_be_hidden()
        expect(page.locator('#mobileDataNote')).to_contain_text('归属网络')
        page.locator('#mobileDataCancel').click()
        expect(modal).to_be_hidden()
    assert not any(c['op'] in ('set_mobile_data','prepare_mobile_data') for c in fixture()['calls'][start_roaming:])
    start_no_profile=len(fixture()['calls'])
    refresh('topbar-home-no-profile','off')
    expect(page.locator('#dataUnavailable')).to_have_text('上网配置不可用')
    expect(switch).to_be_disabled()
    page.locator('#dataUnavailable').click()
    expect(modal).to_be_visible()
    expect(confirm).to_be_hidden()
    expect(page.locator('#mobileDataNote')).to_contain_text('通话和短信使用独立的服务')
    page.locator('#mobileDataCancel').click()
    expect(modal).to_be_hidden()
    assert not any(c['op'] in ('set_mobile_data','prepare_mobile_data') for c in fixture()['calls'][start_no_profile:])
    refresh('topbar-control','off')
    expect(page.locator('#dataUnavailable')).to_be_hidden()
    expect(switch).to_have_attribute('role','switch')
    expect(switch).to_have_attribute('aria-checked','false')
    expect(switch).to_be_enabled()
    start = len(fixture()['calls'])
    def control_ops():
        return [call['op'] for call in fixture()['calls'][start:]
                if call['op'] in ('prepare_mobile_data','set_mobile_data')]

    switch.click()
    expect(modal).to_be_visible()
    page.locator('#mobileDataCancel').click()
    expect(modal).to_be_hidden()
    expect(switch).to_have_attribute('aria-checked','false')
    assert 'set_mobile_data' not in control_ops()

    switch.click()
    expect(modal).to_be_visible()
    confirm.click()
    armed_at = time.monotonic()
    expect(confirm).to_be_disabled()
    assert 'set_mobile_data' not in control_ops()
    expect(confirm).to_be_enabled()
    assert time.monotonic() - armed_at >= 2.8
    expect(confirm).to_have_text('确认开启')
    modal.screenshot(path=str(out/f'mobile-data-confirm-{width}.png'),animations='disabled')
    confirm.click()
    expect(modal).to_be_hidden()
    expect(switch).to_have_attribute('aria-checked','true')
    expect(rates).to_be_visible()
    notices = page.locator('#toastContainer')
    expect(notices.get_by_text('蜂窝数据已开启', exact=True)).to_be_visible()
    assert control_ops().count('set_mobile_data') == 1
    assert 'prepare_mobile_data' in control_ops()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), width
    page.locator('.topbar').screenshot(path=str(out/f'device-topbar-{width}.png'),animations='disabled')

    switch.click()
    expect(modal).to_be_hidden()
    expect(switch).to_have_attribute('aria-checked','false')
    expect(rates).to_be_hidden()
    expect(notices.get_by_text('蜂窝数据已关闭', exact=True)).to_be_visible()
    # Inspect immediately. Waiting for auto-dismiss would mask the regression.
    assert not notices.get_by_text('蜂窝数据已开启', exact=True).count()
    assert control_ops()[-2:] == ['set_mobile_data','set_mobile_data']
    fixture('ready')
    click(page,'refreshButton')
    page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
    print(f'PASS device topbar {width}px: single-line IP, numbers, operator, LTE bands, data switch and failed-read clearing')


def verify_data_roaming(page, width):
    toggle = page.locator('#data-roaming-toggle')
    page.wait_for_function("() => !document.querySelector('#data-roaming-toggle').disabled")
    dialog = page.locator('#data-roaming-dialog')
    confirm = page.locator('#data-roaming-submit')
    before = len(fixture()['calls'])
    toggle.click()
    assert dialog.is_visible()
    assert confirm.inner_text() == '继续'
    if width == 390:
        confirm.click()
        page.wait_for_function("() => document.querySelector('#data-roaming-step').textContent.endsWith('2 / 2')")
        assert confirm.is_disabled()
        assert toggle.get_attribute('aria-checked') == 'false'
        assert not any(c['op']=='set_data_roaming' for c in fixture()['calls'][before:])
        confirm.click(timeout=12000)
        page.wait_for_function("() => document.querySelector('#data-roaming-toggle').getAttribute('aria-checked') === 'true'")
        toggle.click()
        page.wait_for_function("() => !document.querySelector('#data-roaming-toggle').disabled && document.querySelector('#data-roaming-label').textContent === '关闭'")
    else:
        dialog.get_by_role('button', name='取消', exact=True).click()
        assert not dialog.is_visible()
        assert toggle.get_attribute('aria-checked') == 'false'
    operations = [c['op'] for c in fixture()['calls'][before:] if c['op'] in ('prepare_data_roaming','set_data_roaming')]
    assert operations == (['prepare_data_roaming','set_data_roaming','set_data_roaming'] if width==390 else [])
    print(f'PASS roaming switch at {width}px with explicit delayed confirmation')


def verify_reauthenticate_call_clear(page):
    fixture('records',consoleData=dict(callOwnerExpired=True))
    before = len(fixture()['calls'])
    confirmation = []

    def accept(dialog):
        confirmation.append(dialog.message)
        dialog.accept()

    page.once('dialog', accept)
    page.locator('#phoneRecordTools').evaluate('el => el.open=true')
    page.locator('#callClear').click()
    expect(page.locator('#callRecordsState')).to_contain_text('已删除 1')
    assert confirmation == ['删除全部 1 条已结束的通话记录？']
    relevant = {'call_history_status','challenge','authenticate','clear_call_history'}
    operations = [c['op'] for c in fixture()['calls'][before:] if c['op'] in relevant]
    assert operations == ['call_history_status','challenge','authenticate','call_history_status','clear_call_history'], operations
    remaining = page.locator('[data-call-detail]')
    expect(remaining).to_have_count(1)
    assert remaining.get_attribute('data-call-detail').endswith('032')
    print('PASS stale owner automatically verified before confirmed call-history cleanup')


def verify_daily_console(page,ctx,width):
    out = Path('.local/workspace-console')
    out.mkdir(parents=True,exist_ok=True)
    assert page.locator('#browserLogin,#browserPairDetails,#pairBrowserKey').count()==0
    page.wait_for_function("() => !document.querySelector('#passwordLogin').disabled")
    page.evaluate("document.documentElement.dataset.theme='violet'")
    page.locator('#loginPage').screenshot(path=str(out/f'login-{width}.png'),animations='disabled')
    page.locator('#loginUsername').fill('fixture-owner')
    page.locator('#loginPassword').fill('fixture-password')
    page.locator('#passwordLogin').click()
    page.wait_for_function("() => document.documentElement.dataset.session==='signed-in'")
    page.evaluate("location.hash='phone'")
    page.locator('#page-phone.active').wait_for()
    page.wait_for_function("() => !document.querySelector('#phone-refresh').disabled")
    page.evaluate("document.documentElement.dataset.theme='violet'")
    chrome = page.locator('.topbar, .mobile-nav')
    previous = chrome.evaluate_all('els=>els.map(el=>{ const h=el.hidden; el.hidden=true; return h; })')
    page.locator('#page-phone').screenshot(path=str(out/f'dial-{width}.png'),animations='disabled')
    chrome.evaluate_all('(els,prev)=>els.forEach((el,k)=>el.hidden=prev[k])',previous)
    verify_phone_layout(page,width)
    page.wait_for_function("() => document.getElementById('simCapacityBar').value === 46")
    assert page.locator('#simCapacity').get_attribute('data-level')=='warning'
    for kind,button in [('phone','openSimContacts'),('messages','openSimSms')]:
        page.evaluate("kind=>location.hash=kind",kind)
        page.locator('#'+button).click()
        dialog=page.locator('#simRecords')
        dialog.locator('article').wait_for()
        assert dialog.locator('img').count()==0
        assert dialog.evaluate("d=>d.scrollWidth<=d.clientWidth+1")
        dialog.locator('article button').first.click()
        dialog.locator('#simRecordList label').last.locator('input,textarea').fill('合成修改')
        dialog.locator('#simRecordNav button').last.click()
        page.wait_for_function("() => document.querySelector('#simRecordNote').textContent.includes('已保存')")
        dialog.locator('article .sim-remove').click()
        dialog.get_by_text('确认删除',exact=True).click()
        page.wait_for_function("() => document.querySelector('#simRecordNote').textContent.includes('已删除')")
        dialog.locator('#closeSimRecords').click()
    page.evaluate("location.hash='account'")
    page.locator('#accountLogout').wait_for()
    def revisit(days):
        tab=ctx.new_page()
        tab.set_default_timeout(8000)
        tab.add_init_script(f"const realNow=Date.now;Date.now=()=>realNow()+{days}*86400000")
        tab.goto(origin+'/#account')
        return tab
    day29 = revisit(29)
    day29.locator('#accountLogout').wait_for()
    day29.close()
    day30 = revisit(30)
    day30.wait_for_function("() => !document.querySelector('#passwordLogin').disabled")
    assert day30.locator('#loginPage').is_visible()
    day30.close()
    page.reload()
    page.wait_for_function("() => !document.querySelector('#passwordLogin').disabled")
    assert page.locator('#loginPage').is_visible()
    print(f'PASS {width}px login and phone, automatic proof on day 29, fixed expiration on day 30')


def verify_wifi_profiles(page,width):
    out = Path('.local/workspace-console')
    out.mkdir(parents=True, exist_ok=True)
    fixture('profiles-ready',consoleData={'book':None})
    page.locator('#networkDetailsRefresh').click()
    book = page.locator('#wifiBook')
    rows = book.locator('li')
    rows.nth(2).wait_for()
    assert rows.count()==3 and rows.last.locator('select').count()==0
    assert rows.first.get_attribute('data-active')=='true'
    assert '持续重试' in rows.first.inner_text()
    assert '隐藏网络' in rows.nth(1).inner_text()
    assert book.evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    state = page.locator('#wifiBookState')
    first = rows.first.locator('select')
    first.select_option('preferred')
    rows.first.get_by_text('取消',exact=True).click()
    assert first.input_value()==''
    writes=lambda: sum(c['op']=='set_wifi_preference' for c in fixture()['calls'])
    initial=writes()
    first.select_option('preferred')
    assert book.evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    card=page.locator('.wifi-card')
    card.evaluate('''e => window.scrollBy({top: e.getBoundingClientRect().top -
        Math.max(0,document.querySelector('.topbar').getBoundingClientRect().bottom)-8,behavior:'instant'})''')
    card.screenshot(path=str(out/f'wifi-order-{width}.png'),animations='disabled')
    fixture('profiles-stale')
    rows.first.get_by_text('保存',exact=True).click()
    state.get_by_text('设置已在别处更改',exact=False).wait_for()
    assert first.input_value()==''
    fixture('profiles-lost' if width<768 else 'profiles-ready')
    first.select_option('preferred')
    rows.first.get_by_text('保存',exact=True).click()
    state.get_by_text('已核对' if width<768 else '已保存',exact=False).wait_for()
    assert first.input_value()=='preferred' and writes()==initial+2
    assert not any(c['op']=='wifi_begin' for c in fixture()['calls'])
    assert page.locator('#wifiBookList li').first.get_attribute('data-active')=='true'
    for mode, message in [('profiles-unsafe','<img src=x>'), ('profiles-denied','无权'), ('profiles-invalid','暂时读不到')]:
        fixture(mode)
        page.locator('#wifiBookRefresh').click()
        if mode=='profiles-unsafe':
            book.locator('bdi').get_by_text(message,exact=False).wait_for()
            assert book.locator('img').count()==0
        else:
            state.get_by_text(message,exact=False).wait_for()
            assert rows.count()==0
    fixture('ready')
    page.locator('#networkDetailsRefresh').click()
    book.wait_for(state='hidden')
    assert rows.count()==0 and writes()==initial+2
    print(f'PASS saved Wi-Fi ordering, conflict, lost reply, read-only and text-only SSID at {width}')


def verify_firmware_panel(page, width):
    fixture('update-low-space')
    page.locator('#checkUpdate').click()
    page.wait_for_function("() => document.querySelector('#update-package-current').textContent === '当前固件 1.143'")
    assert page.locator('#firmwareModal').is_visible()
    assert page.locator('#firmwareModal').evaluate("""panel => {
        const ids=[...panel.querySelectorAll('[id]')].map(el => el.id);
        return new Set(ids).size === ids.length;
    }""")
    assert page.url == origin + '/#settings'
    page.locator('#update-package').set_input_files(dict(name='fixture.rshapp', mimeType='application/octet-stream', buffer=b'test application'))
    page.locator('#update-package-state').get_by_text('上传暂存空间还差',exact=False).wait_for()
    assert '可用' in page.locator('#update-package-space').inner_text()
    assert page.locator('#update-package-submit').is_disabled()
    fixture('ready')
    page.locator('#update-package-query').click()
    page.wait_for_function("() => !document.querySelector('#update-package-submit').disabled")
    print('PASS signed update preview reports spool space and unlocks only after it is available')
    assert page.locator('#update-package-epoch').inner_text() == '固件 1.144'
    assert page.locator('#update-package-submit').inner_text() == '安装固件 1.144'
    assert page.locator('#update-package-fallback').inner_text() == '固件 1.143、1.142'
    assert page.locator('#update-package-cleanup').inner_text() == '固件 1.141，约 9.00 MiB'
    assert '49.00 MiB' in page.locator('#update-package-free').inner_text()
    assert '固件 1.138' in page.locator('#update-package-unlisted').inner_text()
    assert page.locator('#firmwareModal').evaluate('(e) => e.scrollWidth <= e.clientWidth')
    out=Path('.local/web5-console');out.mkdir(parents=True,exist_ok=True)
    page.locator('#firmwareModal').screenshot(path=str(out/f'update-plan-{width}.png'))
    activity = page.locator('#firmwareActivity')
    assert activity.is_visible() and activity.get_attribute('data-phase')=='verified'
    assert activity.locator('li[data-status=done]').count()==1
    assert activity.locator('[aria-current]').count()==0
    panel = page.locator('.firmware-panel')
    assert panel.evaluate('(e) => e.scrollWidth <= e.clientWidth + 1'), width
    assert page.locator('#auto-update-options').is_visible()
    page.locator('#auto-update-options summary').click()
    assert page.locator('#auto-update-once').is_visible()
    assert panel.evaluate('(e) => e.scrollWidth <= e.clientWidth + 1'), width
    page.locator('#auto-update-options summary').click()
    asked=[]
    page.once('dialog', lambda dialog: (asked.append(dialog.message), dialog.dismiss()))
    page.locator('#update-package-submit').click()
    assert '清理固件 1.141' in asked[0], asked
    assert page.locator('#update-package-submit').is_enabled()
    print('PASS upgrade confirmation names the rollback versions, cleanup and expected space')
    if width==390:
        fixture('update-receipt-gap')
    page.once('dialog', lambda dialog: dialog.accept())
    page.locator('#update-package-submit').click()
    if width==390:
        page.get_by_text('尚未收到本次更新的匹配回执',exact=False).wait_for()
        page.reload()
        page.locator('#page-settings.active').wait_for()
        page.locator('#checkUpdate').click()
        page.get_by_text('尚未收到本次更新的匹配回执',exact=False).wait_for()
        assert page.locator('#update-package-submit').is_disabled()
        assert page.locator('#update-package').is_disabled()
        assert activity.get_attribute('data-phase')=='pending'
        assert activity.locator('li[data-status=done]').count()==1
        assert activity.locator('[aria-current=step]').inner_text()=='设备受理'
        fixture('ready')
        page.locator('#update-package-query').click()
        print('PASS missing update receipt after page reload still blocks another installation')
    page.wait_for_function("() => document.querySelector('#update-package-receipt').textContent.includes('通过健康检查')")
    assert page.locator('#update-package-submit').is_disabled()
    assert page.locator('#update-package-current').inner_text() == '当前固件 1.144'
    assert activity.get_attribute('data-phase')=='confirmed'
    assert activity.locator('li[data-status=done]').count()==4
    fixture('no-update-provider')
    page.locator('#update-package-query').click()
    page.wait_for_function("() => document.querySelector('#update-package-state').textContent.includes('未启用网页安装服务')")
    assert page.locator('#update-package-submit').is_disabled()
    fixture('ready')
    assert page.evaluate('document.documentElement.scrollWidth <= innerWidth')
    page.keyboard.press('Escape')


def verify_login_recovery(browser):
    fixture('ready', reset=True, consoleData=dict(head=40, deleted=[], visibility='0', realm='fixture', line=7))
    ctx = browser.new_context(viewport=dict(width=320, height=568))
    page = ctx.new_page()
    page.set_default_timeout(6500)
    calls, faults = [], []
    def intercept(route):
        request = route.request
        if not request.url.startswith(origin + '/'):
            return route.abort()
        if request.url != origin + '/api/v2':
            return route.continue_()
        body = request.post_data_json
        calls.append(body)
        if body['command'] != {'op':'identity'}:
            return route.abort()
        fault = faults.pop(0) if faults else None
        if fault == 'offline':
            return route.abort('failed')
        if fault == 'mismatch':
            return route.fulfill(json=dict(protocol=2, id='wrong', result={}))
        if fault:
            return route.fulfill(status=fault, body='{}')
        return route.continue_()
    page.route('**/*', intercept)
    login = page.locator('#passwordLogin')
    retry = page.locator('#retryLoginConnection')
    try:
        faults.extend(['offline', 503])
        page.goto(origin)
        expect(retry).to_be_visible()
        expect(login).to_be_disabled()
        assert len(calls) == 2
        assert page.evaluate('document.documentElement.scrollWidth <= innerWidth')
        page.locator('#loginUsername').fill('fixture-owner')
        retry.click()
        expect(login).to_be_enabled()
        expect(retry).to_be_hidden()
        assert page.locator('#loginUsername').input_value() == 'fixture-owner'
        assert len(calls) == 3
        faults.append('offline')
        page.reload()
        expect(login).to_be_enabled()
        assert len(calls) == 5
        for fault in (403, 'mismatch'):
            faults.append(fault)
            n = len(calls)
            page.reload()
            expect(page.locator('#loginStatus')).not_to_have_text('正在连接设备…')
            expect(login).to_be_disabled()
            expect(retry).to_be_hidden()
            assert len(calls) == n + 1
        assert len({x['id'] for x in calls}) == len(calls)
        assert all(x['command'] == {'op':'identity'} for x in calls)
        print('PASS login bootstrap: bounded recovery, manual retry, no replay on refusal or mismatch')
    finally:
        ctx.close()


def verify_workspace(browser, desk_only=False):
    widths=tuple(map(int,os.getenv("RSH_WORKSPACE_WIDTHS","320,390,960,1440,1536,2400").split(",")))
    topbar_only = os.getenv('RSH_TOPBAR_ONLY') == '1'
    for width in widths:
        fixture('ready', reset=True, consoleData=dict(head=40, deleted=[], visibility='0', realm='fixture', line=7))
        ctx = browser.new_context(viewport=dict(width=width, height=1000), timezone_id='Asia/Shanghai')
        page = ctx.new_page()
        page.set_default_timeout(9000)
        errors = []
        page.on('pageerror', lambda error: errors.append(str(error)))
        page.add_init_script("window.cspErrors=[];addEventListener('securitypolicyviolation',e=>cspErrors.push(e.effectiveDirective))")
        page.route('**/*', lambda route: route.continue_() if route.request.url.startswith(origin+'/') else route.abort())
        page.goto(origin)
        page.wait_for_url('**/#login')
        assert page.locator('#loginPage').is_visible()
        assert not page.locator('.app-shell').is_visible() and not page.locator('.mobile-nav').is_visible()
        if os.getenv('RSH_BADGE_ONLY') == '1':
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.evaluate("theme => document.documentElement.dataset.theme=theme",
                          'violet' if width in [390,1440] else 'porcelain')
            verify_device_badge(page,width)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            ctx.close()
            continue
        if desk_only or os.getenv('RSH_DESK_ONLY') == '1':
            from communications_browser import verify_communications
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            verify_communications(page, width)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            print('communications',width,'ok',flush=True)
            ctx.close()
            continue
        if os.getenv('RSH_FIND_ONLY') == '1':
            assert not page.locator('#findFeature').is_visible()
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.evaluate("theme => document.documentElement.dataset.theme=theme",
                          'violet' if width in [390,1440] else 'porcelain')
            verify_finder(page,width)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            ctx.close()
            continue
        if os.getenv('RSH_SIP_ONLY') == '1' or os.getenv('RSH_USB_DNS_ONLY') == '1':
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.evaluate("theme => document.documentElement.dataset.theme=theme",
                          'violet' if width in [390,1440] else 'porcelain')
            page.evaluate("location.hash='settings'")
            page.locator('#page-settings.active').wait_for()
            if os.getenv('RSH_USB_DNS_ONLY') == '1':
                verify_usb_dns(page,width)
            else:
                verify_sip_phones(page,width)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            ctx.close()
            continue
        if os.getenv('RSH_HEALTH_ONLY') == '1':
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.evaluate("theme => document.documentElement.dataset.theme=theme",
                          'violet' if width in [390,1440] else 'porcelain')
            verify_device_health(page)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            ctx.close()
            continue
        if os.getenv('RSH_WIFI_PROFILES_ONLY') == '1':
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.evaluate("theme => document.documentElement.dataset.theme=theme",
                          'violet' if width >= 768 else 'porcelain')
            page.evaluate("location.hash='network'")
            page.locator('#page-network.active').wait_for()
            verify_wifi_profiles(page,width)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            ctx.close()
            continue
        if os.getenv('RSH_FIRMWARE_ONLY') == '1':
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.evaluate("theme => document.documentElement.dataset.theme=theme",
                          'violet' if width >= 768 else 'porcelain')
            page.evaluate("location.hash='settings'")
            page.locator('#page-settings.active').wait_for()
            verify_firmware_panel(page,width)
            assert not errors and not page.evaluate('window.cspErrors'), (width,errors)
            ctx.close()
            continue
        if os.getenv('RSH_DAILY_CONSOLE_ONLY') == '1':
            verify_daily_console(page,ctx,width)
            assert not errors, (width,errors)
            ctx.close()
            continue
        if topbar_only:
            page.locator('#loginUsername').fill('fixture-owner')
            page.locator('#loginPassword').fill('fixture-password')
            page.locator('#passwordLogin').click()
            page.locator('#page-overview.active .device-hero').wait_for()
            page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
            verify_topbar_device(page,width)
            assert not errors, (width, errors)
            assert page.evaluate('window.cspErrors') == [], width
            ctx.close()
            continue
        assert page.locator('#browserPairDetails,#browserLogin,#browserPairForm,#pairBrowserKey').count()==0
        assert not any(c['op']=='pair_challenge' for c in fixture()['calls'])
        page.goto(origin + '/#settings')
        page.wait_for_url('**/#login?next=settings')
        page.reload()
        page.keyboard.press('Escape')
        assert page.get_by_role('heading', name='登录设备').is_visible()
        assert not page.locator('#page-settings').is_visible()
        if width == 390:
            fixture('count-retry')
        page.locator('#loginUsername').fill('fixture-owner')
        page.locator('#loginPassword').fill('fixture-password')
        page.locator('#passwordLogin').click()
        page.wait_for_url('**/#settings')
        if width == 390:
            page.wait_for_function("() => document.querySelector('#nknTopbarCounts [data-status]').textContent.includes('5 秒')")
            assert page.locator('#nknTopbarCounts [data-count]').all_text_contents()==['—','—','—']
            fixture('ready')
            page.wait_for_function("() => document.querySelector('#nknTopbarCounts [data-count]').textContent==='1'")
            print('PASS first NKN request unavailable, automatic recovery without another login')
        page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
        assert page.locator('#loginPage').is_hidden()
        assert page.locator('#page-settings .usb-share-card').is_visible()
        assert page.locator('.workspace-card').get_attribute('href') == '#settings'
        tiles = page.locator('.settings-resources .performance-tile')
        assert tiles.count() == 4
        assert tiles.locator('.performance-track').evaluate_all(
            "els => els.every(e => getComputedStyle(e, '::before').width === '0px')")
        card = page.locator('.usb-share-card').bounding_box()
        title = page.locator('#usb-share-heading').bounding_box()
        assert title['x'] >= card['x'] + 14 and title['y'] >= card['y'] + 14
        page.evaluate("location.hash = 'overview'")
        page.wait_for_function("() => document.querySelectorAll('#recentMessages [data-message]').length === 4")
        if width == 390:
            fixture('refresh-busy')
            page.locator('#refreshButton').click()
            page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
            # Status paints before the independently staggered history retries.
            # Require a busy response followed by a successful read for each op.
            pending={'system_status','line_status','call_status','network_diagnostics','inbox_recent','calls_recent'}
            deadline=time.monotonic()+5
            while pending:
                busy=set()
                for call in fixture()['calls']:
                    op=call['op']
                    if call.get('busy'):
                        busy.add(op)
                    elif op in busy:
                        pending.discard(op)
                if not pending:
                    break
                if time.monotonic() >= deadline:
                    raise AssertionError(sorted(pending))
                # Pump Playwright's synchronous route handlers during polling.
                page.wait_for_timeout(50)
            fixture('ready')
            print('PASS busy status and history reads recover during refresh')
            fixture('sim-absent')
            page.locator('#refreshButton').click()
            page.wait_for_function("() => document.querySelector('#simLineState').textContent==='未检测到 SIM'")
            page.locator('#quickSmsButton').click()
            page.locator('#smsRecipient').fill('12345')
            page.locator('#smsBody').fill('模拟草稿')
            assert page.locator('#sendSms').is_disabled() and page.locator('#prepareSmsReview').is_disabled()
            assert '未检测到 SIM' in page.locator('#composeModeNote').text_content()
            page.keyboard.press('Escape')
            assert page.locator('#phone-dial').is_disabled()
            assert page.locator('#phone-manual-prepare').is_disabled()
            fixture('sms-readonly')
            start=len(fixture()['calls'])
            page.locator('#refreshButton').click()
            page.wait_for_function("() => document.querySelector('#simLineState').textContent==='SIM 就绪'")
            page.locator('#quickSmsButton').click()
            page.wait_for_function("() => document.querySelector('#composeModeNote').textContent.includes('设备未启用短信发送')")
            assert page.locator('#smsBody').input_value()=='模拟草稿'
            assert page.locator('#sendSms').is_disabled() and page.locator('#prepareSmsReview').is_disabled()
            page.keyboard.press('Escape')
            page.evaluate("location.hash='tools'")
            page.locator('#page-tools.active').wait_for()
            page.wait_for_function("() => document.querySelector('[data-test=sms] small').textContent==='设备未启用短信发送'")
            assert page.locator('[data-test=sms]').is_disabled()
            assert not any(c['op'] in ('prepare_sms','submit_sms') for c in fixture()['calls'][start:])
            fixture('ready')
            page.evaluate("location.hash='overview'")
            page.locator('#page-overview.active').wait_for()
            page.locator('#quickSmsButton').click()
            page.wait_for_function("() => !document.querySelector('#sendSms').disabled")
            assert page.locator('#smsBody').input_value()=='模拟草稿'
            page.locator('#smsRecipient').fill('')
            page.locator('#smsBody').fill('')
            page.keyboard.press('Escape')
            print('PASS absent SIM, read-only SMS, test center, draft preservation and recovery')
        assert page.locator('#page-overview .device-hero').is_visible()
        page.locator('#heroModel').get_by_text('UFI003 4G Modem Stick',exact=True).wait_for()
        assert page.locator('#heroTransport').inner_text()=='HTTP 会话'
        assert page.locator('#flowProtocol').text_content()=='HTTP'
        assert page.locator('#networkAccessMode').text_content()=='HTTP 会话'
        assert page.locator('#heroWifi').inner_text()=='已连接'
        assert page.locator('#overviewWifiDetail').inner_text()=='wlan0 · 192.168.1.9'
        assert page.locator('#overviewCellState').inner_text()=='状态未确认'
        assert page.locator('#overviewWifi').get_attribute('href')=='#network'
        assert page.locator('#overviewCell').get_attribute('href')=='#sim'
        assert page.locator('#page-overview .hero-footer a').get_attribute('href')=='#hardware'
        if width==390:
            for mode,label,number in [('network-zero-signal','较弱','0'),('network-bad-signal','未知','—')]:
                fixture(mode)
                click(page,'refreshButton')
                page.wait_for_function("label=>document.querySelector('#overviewQuality').textContent===label",arg=label)
                assert page.locator('.gauge-number strong').inner_text()==number
                assert page.locator('.signal-bars i.on').count()==0
                assert page.locator('#heroWifi').inner_text()=='未连接'
            fixture('sim-absent')
            click(page,'refreshButton')
            page.locator('#overviewCellState').get_by_text('未检测到 SIM',exact=True).wait_for()
            assert page.locator('#overviewCellDetail').text_content()=='查看 SIM 与调制解调器'
            assert page.locator('#page-overview .metric-card:nth-child(2) .metric-bottom strong').text_content()=='未检测到 SIM'
            fixture('ready')
            click(page,'refreshButton')
            page.locator('#overviewCellState').get_by_text('状态未确认',exact=True).wait_for()
            print('PASS overview uses observed model, access protocol, Wi-Fi and SIM; invalid and zero signal differ')
        assert page.locator('#page-overview .metric-card').count() == 4
        page.locator('#organizeHome').click()
        report = page.locator('#homeChoices label').filter(has_text='今日通信与趋势')
        report.locator('input').uncheck()
        assert page.locator('#homePulse').is_hidden()
        page.get_by_role('button', name='上移今日通信与趋势', exact=True).click()
        page.locator('#homeDefault').click()
        assert page.locator('#homePulse').is_visible()
        page.locator('#organizeHome').click()
        page.locator('#themeButton').click()
        page.locator('[data-theme-choice=porcelain]').click()
        page.keyboard.press('Escape')
        assert page.locator('#overviewTemperature strong').text_content()=='39'
        assert page.locator('#overviewTemperature .pill.success').text_content()=='已采样'
        assert page.locator('#overviewTemperature .metric-bottom > span').is_visible()
        page.wait_for_function("() => document.querySelector('.chart-total strong').textContent === '设备暂未提供网络监测'")
        page.wait_for_function("() => [...document.querySelectorAll('#nknTopbarCounts [data-count]')].map(e=>e.textContent).join() === '1,2,3'")
        assert '国内节点' in page.locator('#nknTopbarCounts [data-status]').text_content()
        assert page.locator('#nknToolsCounts [data-count]').all_text_contents()==['1','2','3']
        assert page.locator('#performancePanel').is_visible()
        assert page.locator('#perfData strong').text_content()=='—'
        assert page.locator('#perfData').get_attribute('data-reading')=='missing'
        assert page.locator('#perfData .performance-usage').is_hidden()
        assert page.locator('#perfData .performance-track').evaluate("e=>getComputedStyle(e).borderTopStyle")=='dashed'
        assert page.locator('.performance-tile').evaluate_all("tiles=>tiles.every(e=>e.scrollWidth<=e.clientWidth+1)")
        page.locator('[data-monitor=trafficPanel]').click()
        assert page.locator('#trafficPanel').is_visible() and page.locator('#performancePanel').is_hidden()
        assert page.locator('[data-monitor=trafficPanel]').get_attribute('aria-pressed')=='true'
        assert page.locator('[data-monitor=performancePanel]').get_attribute('aria-pressed')=='false'
        verify_wifi_traffic(page, width)
        page.locator('[data-monitor=performancePanel]').click()
        page.evaluate("window.scrollTo({top:0,behavior:'instant'})")
        stats=page.locator('#nknTopbarCounts').bounding_box()
        bar=page.locator('.topbar').bounding_box()
        device=page.locator('#deviceTopbar').bounding_box()
        if width>=2250:
            assert abs((stats['x']+stats['width']/2)-(bar['x']+bar['width']/2))<3,(width,stats,bar)
        right=page.locator('.topbar-right').bounding_box()
        if width<=1720:
            assert stats['y']>right['y']+right['height']-1
        else:
            left=page.locator('.breadcrumb').bounding_box()
            assert left['x']+left['width']<stats['x'] and device['x']+device['width']<=right['x'],(width,left,stats,device,right)
        if width<=1199:
            assert stats['y']+stats['height']<=device['y'],(width,stats,device)
        else:
            assert stats['x']+stats['width']<=device['x'],(width,stats,device)
        if width in (320,390,1440,2400,3422):
            verify_topbar_device(page,width)
        assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), (width,page.locator('.app-shell *').evaluate_all(
            "els=>els.filter(e=>e.getBoundingClientRect().right>innerWidth+.5).slice(0,16).map(e=>[e.tagName,e.id,e.className,e.getBoundingClientRect().right])"))
        audit_workspace_accessibility(page,width)
        if width == 390:
            verify_mobile_sidebar(page)
        if width in (320,390,960,1440,2400):
            fixture('network-samples')
            for count in range(2):
                page.locator('#refreshButton').evaluate('b=>b.click()')
                page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
            page.wait_for_function("() => document.querySelector('#perfCpu strong').textContent==='25%'")
            assert page.locator('#perfStorage strong').text_content()=='63%'
            assert page.locator('#perfData strong').text_content()=='25%'
            assert page.locator('#perfData .performance-usage').text_content().replace('\u00a0',' ')=='1.00 GB / 4.00 GB'
            assert '3.00 GB' in page.locator('#perfData small').text_content().replace('\u00a0',' ')
            assert page.locator('#perfCpu .performance-usage').is_hidden()
            assert page.locator('#perfCpu .performance-track').evaluate('e=>Math.abs(parseFloat(getComputedStyle(e,"::before").width)/e.clientWidth-.25)<.02')
            assert page.locator('#perfAppFree').text_content()=='49.0 MiB'
            assert page.locator('#perfAppBudget').text_content().endswith('17.0 MiB')
            assert page.locator('#perfApp').evaluate('e=>e.scrollWidth<=e.clientWidth+1 && e.getBoundingClientRect().right<=innerWidth')
            actual = page.locator('#performancePanel .performance-grid').evaluate('e=>getComputedStyle(e).gridTemplateColumns.split(" ").length')
            content_width = page.locator('.traffic-card').evaluate('e=>parseFloat(getComputedStyle(e).width)-parseFloat(getComputedStyle(e).paddingInlineStart)-parseFloat(getComputedStyle(e).paddingInlineEnd)')
            assert actual == (4 if content_width >= 820 else 2), (width, actual, content_width)
            assert page.locator('.performance-tile').evaluate_all("tiles=>tiles.every(e=>e.scrollWidth<=e.clientWidth+1)")
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
            out = Path('.local/workspace-console')
            out.mkdir(parents=True, exist_ok=True)
            page.locator('.traffic-card').evaluate("el=>el.scrollIntoView({block:'center',behavior:'instant'})")
            page.mouse.move(1,1)
            page.locator('.traffic-card').screenshot(path=str(out/f'performance-{width}.png'), animations='disabled')
            page.locator('#overviewTemperature').click()
            graph=page.locator('#trendGraph')
            graph.wait_for()
            thermal=page.locator('[data-trend-metric="temp"]')
            expect(thermal).to_have_attribute('aria-pressed','true')
            assert '°C' in graph.get_attribute('aria-label')
            assert 'L' in page.locator('#hwTempTrendPath').get_attribute('d')
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
            page.locator('.resource-chart').locator('..').screenshot(path=str(out/f'temperature-{width}.png'), animations='disabled')
            thermal.press('Enter')
            expect(thermal).to_have_attribute('aria-pressed','false')
            assert 'CPU' in graph.get_attribute('aria-label')
            page.evaluate("location.hash='settings'")
            settings = page.locator('.settings-resources')
            settings.wait_for()
            for name in ('Cpu','Memory','Storage','Data'):
                assert page.locator(f'#settings{name} strong').text_content()==page.locator(f'#perf{name} strong').text_content()
            assert page.locator('#settingsData .performance-usage').text_content().replace('\u00a0',' ')=='1.00 GB / 4.00 GB'
            assert page.locator('#settingsTemperature').text_content()=='39 °C'
            assert page.locator('#settingsRelease').text_content()=='固件 1.176'
            assert page.locator('#settingsVersion').text_content()=='固件 1.176'
            assert page.locator('#hwVersion').text_content()=='固件 1.176'
            assert page.locator('#appSpaceFree').text_content()=='49.0 MiB'
            assert '系统预留 52.0 MiB' in page.locator('#appSpaceTotal').text_content()
            assert page.locator('#appSpaceReserved').evaluate('e=>Math.abs(e.getBoundingClientRect().width/e.parentElement.clientWidth-.065)<.01')
            app_card = page.locator('.update-card')
            assert app_card.evaluate("e=>e.scrollWidth<=e.clientWidth+1 && e.getBoundingClientRect().right<=innerWidth")
            app_card.screenshot(path=str(out/f'app-space-{width}.png'), animations='disabled')
            assert settings.locator('.performance-tile').evaluate_all("tiles=>tiles.every(e=>e.scrollWidth<=e.clientWidth+1)")
            assert settings.evaluate("e=>e.getBoundingClientRect().right<=innerWidth")
            settings.screenshot(path=str(out/f'settings-resources-{width}.png'), animations='disabled')
            page.evaluate("window.scrollTo({top:0,behavior:'instant'})")
            page.screenshot(path=str(out/f'settings-ready-{width}.png'), animations='disabled')
            if width in (390, 1440):
                verify_prepaid_settings(page, width)
            if width == 390:
                fixture('ready')
                page.locator('#refreshButton').evaluate('b=>b.click()')
                page.wait_for_function("() => document.getElementById('settingsRelease').textContent==='固件版本未报告'")
                assert page.locator('#settingsVersion').text_content()=='固件版本未报告'
                assert page.locator('#hwVersion').text_content()=='未报告'
            page.evaluate("location.hash='overview'")
            fixture('ready')
        if width >= 1440:
            # Sample both cards in the same frame during the overview entrance animation.
            device, signal = page.locator('#page-overview .hero-grid > .card').evaluate_all(
                "els => els.map(el => el.getBoundingClientRect().toJSON())")
            assert device['right'] < signal['x'] and abs(device['y'] - signal['y']) < 2, (width, device, signal)
            out = Path('.local/workspace-console')
            out.mkdir(parents=True, exist_ok=True)
            page.evaluate("window.scrollTo({top:0,behavior:'instant'})")
            page.mouse.move(1,1)
            page.screenshot(path=str(out/f'overview-{width}.png'), full_page=True, animations='disabled')
        if width==390:
            fixture('hold-message')
            before=sum(c['op']=='notification_read' for c in fixture()['calls'])
            page.locator('#recentMessages [data-message]').first.click()
            page.wait_for_function("async ()=>Boolean((await (await fetch('/fixture')).json()).held)")
            page.locator('[data-message-back]').click()
            assert page.locator('#messageList [data-message]').first.evaluate('e=>e===document.activeElement')
            with page.expect_response(lambda res: res.url.endswith('/api/v2') and res.request.post_data_json['command']['op']=='sms_detail') as detail:
                fixture('ready')
            assert detail.value.json()['result']['summary']['id']=='40'
            page.evaluate("()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve())))")
            assert page.locator('#smsSelectionActions').is_hidden()
            assert not page.locator('#messageDetail .message-body').count()
            assert sum(c['op']=='notification_read' for c in fixture()['calls'])==before
            # The selected SMS can disappear during a background inbox refresh.
            fixture('ready',consoleData=dict(head=1,visibility='1'))
            click(page,'refreshButton')
            page.wait_for_function("()=>document.querySelectorAll('#messageList [data-message]').length===1")
            page.locator('#messageList [data-message]').first.click()
            page.locator('#messageDetail .message-body').wait_for()
            fixture('ready',consoleData=dict(head=0,visibility='2'))
            click(page,'refreshButton')
            page.locator('#messageList .empty-state').wait_for()
            assert not page.locator('#messagesWorkspace.show-detail').count()
            assert page.locator('#smsSelectionActions').is_hidden()
            fixture('ready',consoleData=dict(head=40,visibility='0'))
            click(page,'refreshButton')
            page.wait_for_function("()=>document.querySelectorAll('#messageList [data-message]').length===16")
            print('PASS mobile inbox returns to list when its last open message disappears')
            for mode,notice,keep in [('fail-lists','上次读取',True),('deny-lists','无权读取',False)]:
                fixture(mode)
                click(page,'refreshButton')
                for panel in ('#messageList','#callHistory'):
                    page.wait_for_function("([panel,notice])=>document.querySelector(panel+' .list-notice')?.textContent.includes(notice)",arg=[panel,notice])
                assert bool(page.locator('#messageList [data-message]').count())==keep
                assert bool(page.locator('#callHistory [data-call-detail]').count())==keep
                assert page.locator('#smsClear').is_disabled() and page.locator('#callClear').is_disabled()
            assert page.locator('#moreMessages').is_hidden()
            assert not page.locator('#recentMessages [data-message]').count()
            fixture('ready')
            click(page,'refreshButton')
            page.wait_for_function("()=>document.querySelectorAll('#messageList [data-message]').length===16 && !document.querySelector('.list-notice')")
            page.evaluate("location.hash='overview'")
            page.locator('#page-overview.active').wait_for()
            print('PASS unread on early back, stale and denied lists, recovery',flush=True)
            fixture('wrong-message')
            before=sum(c['op']=='notification_read' for c in fixture()['calls'])
            page.locator('#recentMessages [data-message]').first.click()
            page.get_by_text('短信详情与所选记录不匹配，请刷新收件箱',exact=True).wait_for()
            assert not page.locator('#messageDetail .message-body').count()
            assert sum(c['op']=='notification_read' for c in fixture()['calls'])==before
            fixture('ready')
            page.evaluate("location.hash='overview'")
            page.locator('#page-overview.active').wait_for()
        page.locator('#recentMessages [data-message]').first.click()
        page.wait_for_function("() => document.querySelector('#messageDetail .message-body')?.textContent.startsWith('通知40')")
        if width <= 760:
            page.locator('[data-message-back]').click()
        page.locator('#moreMessages').click()
        page.wait_for_function("() => document.querySelectorAll('#messageList [data-message]').length === 32")
        if width in (390,1440):
            verify_read_sync(page)
        if width == 390:
            verify_sms_management(page, width)
            verify_comms_summary(page)
            verify_bulk_records(page)
            verify_otp_inbox(page,width)
        elif width == 1440:
            fixture('sms-management')
            click(page,'refreshButton')
            verify_sms_comparison(page, width)
            fixture('ready')
            click(page,'refreshButton')
            page.locator('#messageList [data-message="40"]').wait_for()
            verify_otp_inbox(page,width)
        elif width>=2400:
            verify_otp_inbox(page,width)
        for name in ('phone','network','hardware','sim','bluetooth','gnss','forwarding','security','processes','events','tools','settings'):
            page.evaluate('(name) => { location.hash = name; }', name)
            page.wait_for_function("name => document.querySelector('.page.active').id === 'page-' + name", arg=name)
            if name == 'sim':
                metrics = page.locator('#page-sim .radio-metrics')
                expect(metrics).to_be_visible()
                if width <= 420:
                    assert metrics.evaluate('e=>e.clientWidth >= innerWidth - 90'), width
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), (width,name,page.locator('.page.active *').evaluate_all("els=>els.filter(e=>e.getBoundingClientRect().right>innerWidth+1).slice(0,18).map(e=>[e.tagName,e.id,e.className,e.getBoundingClientRect().right])"))
            if name == 'gnss':
                verify_gnss(page,width)
            if name == 'phone' and width in (320,390,960,1440,2400):
                verify_phone_layout(page,width)
            if name == 'phone' and width == 390:
                verify_phone_readonly(page)
                verify_call_paging(page)
                verify_phone(page)
                verify_manual_phone(page)
            if name == 'hardware' and width == 390:
                verify_device_health(page)
            if name == 'sim' and width in (390,1440):
                verify_sim_security(page)
            if name == 'sim':
                verify_data_roaming(page,width)
            if name == 'events':
                page.wait_for_function("() => document.querySelector('#eventSyncState').textContent.includes('已读到当前末尾')")
                assert page.locator('#smsDeviceEvents li').count()==3
                assert '收到短信' in page.locator('#smsDeviceEvents li').last.inner_text()
                assert '发现通话' in page.locator('#callsDeviceEvents li').inner_text()
                assert '2 条线路事件' in page.locator('#eventSyncState').inner_text()
                page.locator('#deviceEventFilter').fill('线路变化不存在')
                assert page.locator('#smsDeviceEventsEmpty').inner_text()=='已读取的事件中无匹配'
                page.locator('#deviceEventFilter').fill('#2')
                assert page.locator('#smsDeviceEvents li').count()==1
                assert 'SIM 线路变更' in page.locator('#smsDeviceEvents li').inner_text()
                page.locator('#deviceEventFilter').fill('')
                page.locator('#eventsRefresh').click()
                page.wait_for_function("() => document.querySelector('#eventSyncState').textContent.includes('0 条短信事件')")
                page.locator('#eventsRestart').click()
                page.wait_for_function("() => document.querySelector('#eventSyncState').textContent.includes('1 条短信事件')")
                assert page.locator('#smsDeviceEvents li').count()==3
                if width==390:
                    fixture('events-denied')
                    page.locator('#eventsRestart').click()
                    page.locator('#eventSyncState').get_by_text('短信与线路事件读取失败',exact=False).wait_for()
                    assert '发现通话' in page.locator('#callsDeviceEvents li').inner_text()
                    assert page.locator('#smsDeviceEvents').is_hidden()
                    fixture('ready')
                    click(page,'refreshButton')
                    page.locator('#eventSyncState').get_by_text('已读到当前末尾',exact=False).wait_for()
                    assert page.locator('#smsDeviceEvents li').count()==3
                    assert page.locator('#callsDeviceEvents li').count()==1
                    print('PASS device event streams remain independent, search existing rows and recover from denied reads')
            if name == 'bluetooth':
                if width == 390:
                    fixture('bluetooth-unconfigured')
                    page.locator('#bt-mode-read').click()
                    page.get_by_text('当前使用 AirSIM 手机蓝牙。NasSimHub 需要先配置 N1 配对。').wait_for()
                    assert page.locator('#bt-mode-nassimhub').is_disabled()
                    fixture('ready')
                    page.locator('#bt-mode-read').click()
                    page.wait_for_function("() => document.querySelector('#bt-nas-state').textContent === '使用中'")
                    page.locator('#bt-nas-binding-read').click()
                    page.get_by_text('尚未绑定。',exact=True).wait_for()
                    page.locator('#bt-nas-binding-code').click()
                    page.get_by_text('一次性配对码 000042。请在目标 NAS 输入，不要转发。',exact=True).wait_for()
                    assert page.locator('#bt-nas-binding-code').is_disabled()
                    page.locator('#bt-mode-airsim').click()
                    page.once('dialog',lambda dialog:dialog.accept())
                    page.locator('#bt-mode-apply').click()
                    page.wait_for_function("() => document.querySelector('#bt-airsim-state').textContent === '使用中'")
                    assert sum(c['op']=='bluetooth_mode_set' for c in fixture()['calls'])==1
                    assert '000042' not in page.locator('#bt-nas-binding-status').inner_text()

                page.locator('#apWifiOpen').click()
                page.wait_for_url('**/#wifi-setup')
                page.locator('#ap-wifi-begin').click()
                page.wait_for_function("() => document.querySelector('#ap-wifi-state').textContent.includes('尚未提交')")
                if width==390:
                    # A phone on the hotspot: one confirmed rescan, pick a name, wrong password, reason.
                    page.once('dialog',lambda dialog:dialog.accept())
                    page.locator('#ap-wifi-rescan').click()
                    page.wait_for_function("() => document.querySelector('#ap-wifi-scan-note').textContent.includes('扫描完成')")
                    assert page.locator('#ap-wifi-networks option').all_inner_texts()==['手动输入名称','Fixture-LAN（信号 71%）']
                    assert sum(c['op']=='setup_ap_scan_begin' for c in fixture()['calls'])==1
                    page.locator('#ap-wifi-networks').select_option('Fixture-LAN')
                    assert page.locator('#ap-wifi-ssid').input_value()=='Fixture-LAN'
                    page.locator('#ap-wifi-passphrase').fill('wrong-password')
                    page.locator('#ap-wifi-begin').click()
                    page.wait_for_function("() => document.querySelector('#ap-wifi-state').textContent.includes('密码很可能不对')")
                    assert page.locator('#ap-wifi-confirm').is_hidden()
                    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
                    if os.getenv('RSH_AP_SHOT'): page.screenshot(path=os.environ['RSH_AP_SHOT'],full_page=True)
                page.locator('#ap-wifi-ssid').fill('Fixture-LAN')
                page.locator('#ap-wifi-passphrase').fill('synthetic-password')
                page.locator('#ap-wifi-show').check()
                assert page.locator('#ap-wifi-passphrase').get_attribute('type')=='text'
                page.locator('#ap-wifi-begin').click()
                page.wait_for_function("() => !document.querySelector('#ap-wifi-confirm').hidden")
                if width==390:
                    page.locator('#ap-wifi-discard').click()
                    page.wait_for_function("() => document.querySelector('#ap-wifi-state').textContent.includes('已放弃试连')")
                    assert page.locator('#ap-wifi-passphrase').input_value()==''
                    assert page.locator('#ap-wifi-confirm').is_hidden()
                    assert sum(c['op']=='setup_ap_wifi_cancel' for c in fixture()['calls'])==1
                    assert not any(c['op'] in ('setup_ap_cancel','setup_ap_wifi_confirm') for c in fixture()['calls'])
                    page.locator('#ap-wifi-ssid').fill('Fixture-LAN')
                    page.locator('#ap-wifi-passphrase').fill('synthetic-password')
                    page.locator('#ap-wifi-begin').click()
                    page.locator('#ap-wifi-confirm').wait_for()
                page.locator('#page-wifi-setup a[href="#bluetooth"]').click()
                page.locator('#page-bluetooth.active').wait_for()
                assert page.locator('#ap-wifi-passphrase').input_value()==''
                page.goto(origin+'/#ap-wifi-panel')
                page.wait_for_url('**/#wifi-setup')
                assert page.locator('#ap-wifi-passphrase').input_value()==''
                page.wait_for_function("() => !document.querySelector('#ap-wifi-reenter').hidden")
                page.locator('#ap-wifi-ssid').fill('Fixture-LAN')
                page.locator('#ap-wifi-passphrase').fill('synthetic-password')
                page.locator('#ap-wifi-confirm').click()
                page.locator('#ap-wifi-finish').click()
                page.wait_for_function("() => document.querySelector('#ap-wifi-state').textContent.includes('回执已保存')")
                assert page.locator('#ap-wifi-passphrase').input_value()==''
                assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
            if name == 'network':
                assert '192.168.1.9' in page.locator('.network-primary p').text_content()
                if width in (390,1440):
                    verify_wifi_profiles(page,width)
                if width==390:
                    page.locator('#savedWifiTest summary').click()
                    check = page.locator('#savedWifiStart')
                    page.once('dialog',lambda dialog:dialog.dismiss())
                    check.click()
                    assert not any(c['op']=='wifi_trial' for c in fixture()['calls'])
                    fixture('wifi-unknown')
                    page.once('dialog',lambda dialog:dialog.accept())
                    check.click()
                    page.locator('#savedWifiAcknowledge').wait_for()
                    assert check.is_disabled()
                    page.reload()
                    page.locator('#savedWifiAcknowledge').click()
                    assert sum(c['op']=='wifi_trial' for c in fixture()['calls'])==1
                    fixture('ready')
                    page.once('dialog',lambda dialog:dialog.accept())
                    check.click()
                    page.wait_for_function("() => document.querySelector('#savedWifiState').textContent.includes('已恢复原连接')")
                    assert sum(c['op']=='wifi_trial' for c in fixture()['calls'])==2
                    print('PASS saved Wi-Fi trial confirmation, ambiguity after reload and rollback receipt')
                    fixture('wifi-readonly')
                    page.locator('#networkDetailsRefresh').click()
                    page.locator('#wifiCapability').get_by_text('未启用 Wi-Fi 试连',exact=False).wait_for()
                    page.locator('#scanWifi').click()
                    page.locator('#wifiList').get_by_text('Fixture-LAN',exact=True).wait_for()
                    page.locator('#manualWifi').click()
                    assert page.locator('#wifiBegin').is_disabled()
                    assert page.locator('#wifiPassphrase').is_disabled()
                    assert '未启用 Wi-Fi 试连' in page.locator('#wifiTrialState').inner_text()
                    assert not page.evaluate("sessionStorage.getItem('rsh-station-wifi')")
                    page.keyboard.press('Escape')
                    fixture('ready')
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => !document.querySelector('#wifiBegin').disabled")
                    print('PASS disabled provisioning permits scans but no new Wi-Fi trial')
                page.locator('#scanWifi').click()
                page.wait_for_function("() => document.querySelector('#wifiList').textContent.includes('Fixture-LAN')")
                page.locator('#manualWifi').click()
                page.locator('#wifiSsid').fill('Fixture-LAN')
                page.locator('#wifiPassphrase').fill('fixture-wifi')
                page.locator('#wifiBegin').click()
                page.wait_for_function("() => !document.querySelector('#wifiConfirm').hidden")
                page.reload()
                page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
                page.locator('#manualWifi').click()
                assert page.locator('#wifiBegin').is_disabled()
                page.locator('#wifiTrialQuery').click()
                page.locator('#wifiCancelTrial').click()
                page.wait_for_function("() => !sessionStorage.getItem('rsh-station-wifi')")
                page.keyboard.press('Escape')
                if width == 390:
                    verify_network_policy(page)
                    page.locator('#networkDetailsRefresh').click()
                    page.locator('#networkLinks').get_by_text('当前显示基础网络状态。详细计量与流量限额暂不可用。',exact=True).wait_for()
                    page.locator('#networkLinks').get_by_text('192.168.1.9',exact=True).wait_for()
                    assert page.locator('#limitButton').is_disabled()
                    assert page.locator('#networkConnectivity').is_disabled()
                    fixture('network-test-links')
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => !document.querySelector('#networkConnectivity').disabled")
                    selector = page.locator('#networkTestInterface')
                    assert selector.locator('option').evaluate_all("options => options.map(o => o.value)") == ['wlan0','wwan2']
                    selector.select_option('wwan2')
                    assert page.locator('#networkConnectivity').is_disabled()
                    page.locator('#networkTestCellular').check()
                    pending = []
                    page.route('**/api/network/v1/test', lambda route: pending.append(route))
                    page.locator('#networkConnectivity').click()
                    page.wait_for_function("() => document.querySelector('#networkTestState').textContent === '测试中'")
                    assert page.locator('#networkDownload').is_disabled()
                    assert selector.is_disabled()
                    page.locator('#networkDownload').evaluate("(button) => button.click()")
                    assert len(pending)==1
                    payload = pending[0].request.post_data_json
                    assert payload['interface']=='wwan2' and payload['profile']=='connectivity' and payload['allow_cellular'] is True
                    pending[0].fulfill(json={'ok':False,'reason':'模拟接口断开'})
                    page.wait_for_function("() => document.querySelector('#networkTestResult').textContent.includes('模拟接口断开')")
                    assert not page.locator('#networkTestCellular').is_checked()
                    assert page.locator('#networkConnectivity').is_disabled()
                    assert len(pending)==1
                    page.unroute('**/api/network/v1/test')
                    print('PASS selected network link, one-shot cellular consent and no duplicate test')
                    fixture('network-samples')
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => document.querySelector('#networkReceiveRate').textContent==='10.00 Mbps'")
                    assert '信号 81%' in page.locator('#overviewCellDetail').text_content()
                    assert page.locator('#networkSendRate').text_content()=='5.00 Mbps'
                    bars=page.locator('#networkReceiveBars i')
                    assert bars.last.evaluate("(bar)=>bar.style.getPropertyValue('--sample-height')")=='100%'
                    assert '700 B' in page.locator('#policySummary').inner_text()
                    assert '300 B' in page.locator('#policySummary').inner_text()
                    assert 'UTC+8' in page.locator('#policySummary').inner_text()
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => document.querySelector('#lineCell').getAttribute('d')?.includes('L')")
                    page.evaluate("location.hash='sim'")
                    page.locator('#page-sim.active').wait_for()
                    assert page.locator('#simDownlink').text_content()=='1850.0 MHz（按信道计算）'
                    assert page.locator('#simUplink').text_content()=='1755.0 MHz（按信道计算）'
                    assert page.locator('#simBandwidth').text_content()=='10.0 MHz'
                    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
                    page.evaluate("location.hash='hardware'")
                    page.locator('#page-hardware.active').wait_for()
                    page.locator('[data-refresh-page="hardware"]').click()
                    page.wait_for_function("() => document.querySelector('#hwTrendPath').getAttribute('d')?.includes('L')")
                    assert page.locator('#hwCpu').text_content()=='25%'
                    assert page.locator('#hwMemory').text_content()=='25%'
                    assert page.locator('#hwStorage').text_content()=='63%'
                    assert page.locator('#hwData').text_content()=='25%'
                    assert '3.00 GB' in page.locator('#perfData small').text_content().replace('\u00a0',' ')
                    assert page.locator('#perfCpu strong').text_content()=='25%'
                    assert '117.0' in page.locator('#hwMemoryTrendPath').get_attribute('d')
                    for prefix in ('perf','settings'):
                        for metric in ('Cpu','Memory','Storage','Data'):
                            path=page.locator(f'#{prefix}{metric}MiniLine').get_attribute('d')
                            assert 'L' in path and 'NaN' not in path, (prefix, metric, path)
                    for size in (12, 30, 60):
                        button=page.locator(f'[data-trend-window="{size}"]')
                        button.click()
                        expect(button).to_have_attribute('aria-pressed','true')
                        expect(page.locator('[data-trend-window][aria-pressed="true"]')).to_have_count(1)
                        expect(page.locator('#trendMemoryPeak')).to_have_text('25%')
                    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
                    cursor=page.locator('#trendCursor')
                    cursor.press('ArrowLeft')
                    assert page.locator('#trendLive').is_visible()
                    assert page.locator('#trendMemory').text_content()=='25%'
                    previous=page.locator('#trendTime').text_content()
                    assert previous.startswith('历史')
                    page.locator('[data-refresh-page="hardware"]').click()
                    page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
                    assert page.locator('#trendTime').text_content()==previous
                    page.locator('#trendLive').click()
                    assert page.locator('#trendCpu').text_content()=='25%'
                    assert page.locator('#trendTemp').text_content()=='39 °C'
                    assert page.locator('#trendTime').text_content().startswith('最新')
                    assert '内存 25%' in cursor.get_attribute('aria-valuetext')
                    chart=page.locator('#page-hardware .resource-chart').locator('..')
                    page.locator('#toastContainer').get_by_text('设备已应用流量限额。',exact=True).wait_for(state='hidden')
                    cursor.blur()
                    chart.evaluate("el=>el.scrollIntoView({block:'center',behavior:'instant'})")
                    chart.screenshot(path=f'.local/workspace-console/hardware-chart-{width}.png',animations='disabled')
                    cursor.click(position=dict(x=3,y=30))
                    assert page.locator('#trendTime').text_content().startswith('历史')
                    assert int(cursor.input_value())==0
                    page.locator('#trendLive').click()
                    assert page.locator('#trendTime').text_content().startswith('最新')
                    print('PASS hardware chart sample selection, live follow, pointer and keyboard operation')
                    fixture('hardware-failed')
                    page.locator('[data-refresh-page="hardware"]').click()
                    page.wait_for_function("() => document.querySelector('#hwTempState').textContent.startsWith('更新失败')")
                    assert '历史 39 °C' in page.locator('#hwTempState').text_content()
                    assert page.locator('#hwTempLine').get_attribute('d')
                    for element in ('#hwCpu','#hwStorage','#hwData','#hwTemp','#perfMemory strong'):
                        assert page.locator(element).text_content()=='—'
                    assert page.locator('#hwStorageBar').evaluate('el=>el.style.width')=='0%'
                    assert page.locator('#settingsDeviceReading').text_content()=='读数不可用'
                    assert page.locator('#settingsData').get_attribute('data-reading')=='missing'
                    assert page.locator('#settingsData strong').text_content()=='—'
                    assert page.locator('#settingsData .performance-usage').text_content()==''
                    assert page.locator('#settingsTemperature').text_content()=='—'
                    assert page.locator('#overviewTemperature .pill.neutral').text_content()=='更新失败'
                    assert page.locator('#overviewTemperature .metric-bottom > span').get_attribute('hidden') is not None
                    assert page.locator('#overviewTempLine').get_attribute('d')==''
                    fixture('hardware-network-wait')
                    page.locator('[data-refresh-page="hardware"]').click()
                    page.wait_for_function("async () => Boolean((await (await fetch('/fixture')).json()).held)")
                    assert page.locator('#settingsTemperature').text_content()=='39 °C'
                    assert page.locator('#overviewTemperature .pill.success').text_content()=='已采样'
                    assert page.locator('#overviewTemperature .metric-bottom > span').get_attribute('hidden') is None
                    assert page.locator('#syncTime').text_content()=='更新中…'
                    fixture('ready')
                    page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
                    print('PASS hardware readings recover while network diagnostics are still waiting')
                    fixture('network-disconnected')
                    page.evaluate("location.hash='network'")
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => document.querySelector('.network-primary .pill').textContent==='未连接'")
                    assert '192.168' not in page.locator('.network-primary p').text_content()
                    assert '500.00 MB' in page.locator('#page-overview .metric-card:nth-child(3)').text_content()
                    fixture('network-sample-gap')
                    page.evaluate("location.hash='network'")
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => document.querySelector('#networkReceiveRate').textContent==='—'")
                    assert page.locator('#networkSendRate').text_content()=='—'
                    assert bars.last.evaluate("(bar)=>bar.style.getPropertyValue('--sample-height')")=='0%'
                    fixture('ready')
                    print('PASS workspace radio frequencies, receive/transmit samples, quota counters and no-signal projection')
            if name == 'forwarding':
                if width == 390:
                    verify_forward_access(page)
                page.wait_for_function("() => !document.querySelector('#forwarding-add-target').disabled")
                page.locator('#fw-nav-channels').click()
                page.locator('#forwarding-targets button').filter(has_text='编辑').click()
                assert page.locator('#fw-dialog').is_visible()
                page.locator('#fw-dialog-cancel').click()
                page.locator('#fw-nav-rules').click()
                assert 'Fixture' in page.locator('#forwarding-rules').inner_text()
                page.locator('#forwarding-rules button').filter(has_text='编辑').click()
                page.locator('#fw-dialog-cancel').click()
                def open_history():
                    page.locator('#fw-nav-settings').click()
                    page.locator('#forwarding-history-panel > summary').click()
                    page.locator('#forwarding-history-refresh').click()
                open_history()
                page.locator('#forwarding-history-prepare').click()
                page.wait_for_function("() => !document.querySelector('#forwarding-history-cancel').disabled")
                page.reload()
                page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
                open_history()
                page.wait_for_function("() => !document.querySelector('#forwarding-history-cancel').disabled")
                assert page.locator('#forwarding-history-commit').is_disabled()
                page.once('dialog', lambda dialog: dialog.accept())
                page.locator('#forwarding-history-cancel').click()
                page.wait_for_function("() => document.querySelector('#forwarding-history-state').textContent.includes('取消')")
                assert page.url == origin+'/#forwarding'
            if name == 'security':
                page.wait_for_function("() => document.querySelector('#clientCount').textContent === '1'")
                assert 'status.read' in page.locator('#clients-pending').inner_text()
                page.once('dialog', lambda dialog: dialog.accept())
                page.locator('#clients-pending button').click()
                page.wait_for_function("() => document.querySelector('#clientCount').textContent === '2'")
                new_client=page.locator('#clients-list .row').filter(has_text='02'*32)
                page.once('dialog', lambda dialog: dialog.accept())
                new_client.get_by_role('button', name='撤销').click()
                page.wait_for_function("() => document.querySelector('#clientCount').textContent === '1'")
                assert '01'*32 in page.locator('#clients-list').inner_text()
                assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
                if width==390:
                    fixture('clients-denied')
                    page.locator('#clients-refresh').click()
                    page.locator('#clientsReauth').wait_for()
                    assert page.locator('#clientCount').text_content()=='—'
                    assert not page.locator('#clients-list .row').count()
                    fixture('ready')
                    page.locator('#clientsReauth').click()
                    page.wait_for_function("() => document.querySelector('#clientCount').textContent==='1'")
                    assert page.locator('#clientsReauth').is_hidden()
                page.locator('#nas-refresh').click()
                page.wait_for_function("() => !document.querySelector('#nas-bind').disabled")
                page.once('dialog', lambda dialog: dialog.accept())
                page.locator('#nas-bind').click()
                page.wait_for_function("() => document.querySelector('#nas-state').textContent.includes('已保存')")
                page.locator('#nas-bridge-panel details').last.locator('summary').click()
                page.locator('#nas-export').click()
                page.wait_for_function("() => !document.querySelector('#nas-download').hidden")
                page.once('dialog', lambda dialog: dialog.accept())
                page.locator('#nas-revoke').click()
                page.wait_for_function("() => document.querySelector('#nas-state').textContent.includes('已撤销')")
                page.locator('#openNknControls').click()
                page.wait_for_function("() => document.activeElement.id==='nknControls'")
                assert page.url == origin+'/#tools'
                page.evaluate("location.hash='security'")
                page.locator('#airsimPair').click()
                page.wait_for_function("() => document.querySelector('#airsimPairingMeta').textContent.includes('8765')")
                assert '剩余' in page.locator('#airsimPairingMeta').text_content()
                if width == 390:
                    assert page.locator('#airsimPair').is_disabled()
                    fixture('ready', airsimData={'window_seconds':None,'pairings':[
                        {'id':'1'*24,'device_hint':'a1b2','last_peer':'192.0.2.73','last_seen_ms':1765440000000}
                    ]})
                    airsim_pair = page.locator('.airsim-row').filter(has_text='a1b2')
                    airsim_pair.wait_for()
                    assert '192.0.2.73' in airsim_pair.inner_text()
                    assert page.locator('#airsimPairingTicket').is_hidden()

                    fixture('airsim-offline')
                    page.locator('#airsimRead').click()
                    page.wait_for_function("() => document.querySelector('#airsimState').textContent === '等待刷新'")
                    assert airsim_pair.is_visible()
                    assert airsim_pair.get_by_role('button',name='解除配对').is_disabled()
                    assert '上次的配对记录' in page.locator('#airsimFeedback').text_content()
                    assert page.locator('#airsimPair').is_disabled()

                    fixture('airsim-denied')
                    page.locator('#airsimRead').click()
                    page.wait_for_function("() => document.querySelector('#airsimState').textContent === '状态待确认'")
                    assert airsim_pair.count()==0 and not page.locator('#airsimPairs').text_content()
                    assert page.locator('#airsimPairingTicket').is_hidden()
                    assert '操作未获授权' in page.locator('#airsimFeedback').text_content()
                    assert page.locator('#airsimPair').is_hidden()

                    fixture('ready')
                    page.locator('#airsimRead').click()
                    page.once('dialog',lambda dialog:dialog.accept())
                    airsim_pair.get_by_role('button',name='解除配对').click()
                    airsim_pair.wait_for(state='detached')
                    assert sum(c['op']=='airsim_revoke' for c in fixture()['calls']) == 1
                    page.locator('#airsimPair').click()
                    page.locator('#airsimClosePairing').click()
                    page.locator('#airsimPairingTicket').wait_for(state='hidden')
                    assert sum(c['op']=='airsim_close_pairing' for c in fixture()['calls']) == 1
                    print('PASS workspace AirSIM clock skew, stale reads, revoked access, and single revoke/close')
            if name == 'processes':
                page.wait_for_function("() => !document.querySelector('#processRefresh').disabled")
                assert page.locator('#processRows tr').count() == 2, (page.locator('#processState').text_content(), fixture()['calls'][-12:], fixture()['failures'], errors)
                assert page.locator('#processRows tr').first.locator('td').first.text_content()=='171'
                assert '采样于' in page.locator('#processState').text_content()
                with page.expect_response(lambda res: res.url.endswith('/api/v2') and res.request.post_data_json['command']['op']=='process_list'):
                    page.locator('#refreshButton').evaluate('b=>b.click()')
                page.wait_for_function("() => !document.querySelector('#processRefresh').disabled")
                page.locator('#processSort').select_option('pid')
                assert page.locator('#processRows tr').first.locator('td').first.text_content()=='170'
                page.locator('#processFilter').fill('https')
                assert page.locator('#processRows tr').count()==1
                assert 'rustsimhub-edge' in page.locator('#processRows').inner_text()
                assert 'HTTPS' in page.locator('#processRows').inner_text()
                page.locator('#processFilter').fill('worker')
                page.locator('#processHideSleeping').check()
                assert page.locator('#processRows tr').count()==0
                assert '已隐藏 1 个休眠进程' in page.locator('#processState').text_content()
                page.locator('#processFilter').fill('')
                assert page.locator('#processRows tr').count() == 1
            if name == 'tools':
                if width==390:
                    page.locator('#diagnosticsReport summary').click()
                    preview=page.locator('#diagnosticsPreview')
                    expect(preview).to_be_visible()
                    # The native details toggle event runs after the panel becomes visible.
                    page.wait_for_function("() => document.querySelector('#diagnosticsPreview').textContent.trim().startsWith('{')")
                    report=json.loads(preview.text_content())
                    assert download_diagnostics(page,'diagnosticsDownload')==report
                    page.evaluate('''() => Object.defineProperty(navigator,'clipboard',{configurable:true,value:{
                        async writeText(text) {
                            if (window.diagnosticClipboardDenied) throw new DOMException('Denied','NotAllowedError');
                            window.copiedDiagnostic = text;
                        }
                    }})''')
                    page.locator('#diagnosticsCopy').click()
                    page.locator('#toastContainer').get_by_text('脱敏诊断已复制').wait_for()
                    assert json.loads(page.evaluate('window.copiedDiagnostic'))==report
                    page.evaluate('window.diagnosticClipboardDenied = true')
                    page.locator('#diagnosticsCopy').click()
                    page.locator('#toastContainer').get_by_text('复制失败，请手动选择文本').wait_for()
                    assert not page.locator('#toastContainer').get_by_text('脱敏诊断已复制').count()
                    assert preview.is_visible() and json.loads(preview.text_content())==report
                    page.evaluate('delete navigator.clipboard; delete window.diagnosticClipboardDenied; delete window.copiedDiagnostic')
                    page.locator('#diagnosticsReport summary').click()
                    print('PASS diagnostic preview, clipboard copy and redacted JSON download')
                fixture('configuration-evidence')
                page.locator('#workspaceConfiguration button').click()
                page.wait_for_function("() => document.querySelector('#workspaceConfiguration').textContent.includes('服务关闭已核对')")
                fixture('ready')
                verify_archive(page,width)
                report = page.locator('#testReport')
                page.locator('[data-test=check]').click()
                page.wait_for_function("() => document.querySelector('#testReport').textContent.includes('设备健康检查通过')")
                assert page.locator('[data-test=outgoing]').is_disabled()
                if width == 390:
                    before = len(fixture()['calls'])
                    capability = '**/api/media/capabilities'
                    page.route(capability,lambda route:route.fulfill(json={'protocol':1,'enabled':True}))
                    page.evaluate("location.hash='events'")
                    page.locator('#page-events.active').wait_for()
                    page.evaluate("location.hash='tools'")
                    page.wait_for_function("() => !document.querySelector('[data-test=incoming]').disabled")
                    page.evaluate("() => { navigator.mediaDevices.getUserMedia = () => new Promise(() => {}); }")
                    page.once('dialog',lambda dialog:dialog.accept())
                    page.locator('[data-test=outgoing]').click()
                    page.wait_for_function("() => document.querySelector('#testReport').textContent.includes('允许麦克风')")
                    page.locator('#testStop').click()
                    page.wait_for_function("() => document.querySelector('#testStop').disabled")
                    page.evaluate("() => { navigator.mediaDevices.getUserMedia = async () => { throw Error('模拟麦克风拒绝'); }; }")
                    page.once('dialog',lambda dialog:dialog.accept())
                    page.locator('[data-test=incoming]').click()
                    page.wait_for_function("() => document.querySelector('#testReport').textContent.includes('模拟麦克风拒绝')")
                    assert not any(c['op'] in ('prepare_call','submit_call') for c in fixture()['calls'][before:])
                    page.unroute(capability)

                page.locator('#smsBody').evaluate("(el) => el.value='保留模拟草稿'")
                page.once('dialog',lambda dialog:dialog.dismiss())
                page.locator('[data-test=sms]').click()
                assert not any(c['op']=='prepare_sms' for c in fixture()['calls'])
                page.once('dialog',lambda dialog:dialog.accept())
                page.locator('[data-test=sms]').click()
                page.wait_for_function("() => document.querySelector('#testReport').textContent.includes('测试短信已提交一次')")
                assert page.locator('#smsBody').input_value()=='保留模拟草稿'
                page.locator('#pendingOperationQuery').click()
                page.wait_for_function("() => document.querySelector('#receiptResult').textContent.includes('设备已接受提交')")
                assert sum(c['op']=='submit_sms' for c in fixture()['calls'])==1
                page.once('dialog',lambda dialog:dialog.accept())
                page.locator('[data-test=forwarding]').click()
                page.wait_for_function("() => document.querySelector('#testReport').textContent.includes('尚未支持')")
                assert page.url.endswith('#tools')
                assert not any(c['op']=='forwarding_quick_test' for c in fixture()['calls'])
                fixture('quick-test')
                page.once('dialog',lambda dialog:dialog.accept())
                page.locator('[data-test=forwarding]').click()
                page.wait_for_function("() => document.querySelector('#testReport').textContent.includes('Bark 已确认')")
                assert sum(c['op']=='forwarding_quick_test' for c in fixture()['calls'])==1
                fixture('ready')


                if width == 390:
                    calls_before = len(fixture()['calls'])
                    page.locator('#receiptId').fill('malformed')
                    page.locator('#receiptQuery').click()
                    assert page.locator('#receiptResult').text_content() == '请填写有效的原操作 ID。'
                    assert not any(c['op'] in ('sms_operation','call_operation') for c in fixture()['calls'][calls_before:])
                    original_id = '12345678-1234-1234-1234-1234567890ab'
                    wrong_id = '12345678-1234-1234-1234-1234567890ac'
                    pending = []
                    def intercept_receipt(route):
                        body = route.request.post_data_json
                        if body['command']['op'] == 'call_operation':
                            pending.append(route)
                        else:
                            route.fallback()
                    page.route('**/api/v2',intercept_receipt)
                    page.locator('#receiptType').select_option('call_operation')
                    page.locator('#receiptId').fill(original_id.upper())
                    page.locator('#receiptQuery').click()
                    page.wait_for_function("() => document.querySelector('#receiptQuery').disabled")
                    assert len(pending)==1
                    request = pending[0].request.post_data_json
                    assert request['command']['operation_id']==original_id
                    pending[0].fulfill(json={'protocol':2,'id':request['id'],'result':{
                        'operation':{'id':wrong_id,'state':'submitted','line':7,'call_id':None}
                    }})
                    page.wait_for_function("() => document.querySelector('#receiptResult').textContent.includes('回执未确认')")
                    assert wrong_id not in page.locator('#receiptResult').text_content()
                    page.locator('#receiptQuery').click()
                    page.wait_for_function("() => document.querySelector('#receiptQuery').disabled")
                    assert len(pending)==2
                    request=pending[1].request.post_data_json
                    pending[1].fulfill(json={'protocol':2,'id':request['id'],'result':{
                        'operation':{'id':original_id,'state':'submitted','line':7,'call_id':None,'private_note':'仅供模拟设备'}
                    }})
                    page.wait_for_function("() => document.querySelector('#receiptResult').textContent.includes('设备已接受提交')")
                    assert '仅供模拟设备' not in page.locator('#receiptResult').text_content()
                    page.unroute('**/api/v2',intercept_receipt)
                    print('PASS manual receipt rejects invalid and mismatched IDs and renders a checked result')
                nkn=page.locator('#nknControls')
                for mode,label in [('nkn-admin-off','固件未启用'),('nkn-admin-legacy','固件未启用'),('nkn-admin-denied','重新验证所有者')]:
                    fixture(mode)
                    nkn.get_by_role('button',name='只读核对引擎状态').click()
                    nkn.get_by_text(label,exact=False).wait_for()
                    assert nkn.get_by_role('button',name='请求运行引擎').is_disabled()
                fixture('ready')
                nkn.get_by_role('button',name='只读核对引擎状态').click()
                nkn.get_by_text('已只读核对',exact=False).wait_for()
                # The read renders its status before the action releases the busy guard.
                expect(nkn.get_by_role('button',name='请求运行引擎')).to_be_enabled(timeout=4000)
                expect(nkn.get_by_role('button',name='请求开启远程功能')).to_be_disabled()
                print('PASS NKN provider unavailable, legacy fallback, owner denial and read recovery')
                stats = page.locator('#nknToolsCounts')
                stats.get_by_role('button',name='查询公开统计').click()
                page.wait_for_function("() => document.querySelector('#nknToolsCounts [data-status]').textContent.startsWith('国内节点')")
                assert stats.locator('[data-count]').all_text_contents() == ['1','2','3']
        page.wait_for_function("() => document.querySelector('#usb-share-toggle').getAttribute('aria-checked') === 'true'")
        verify_sip_phones(page,width)
        if width in [320,390,1440]:
            verify_usb_dns(page,width)
        if width in [390,1440]:
            verify_finder(page,width)
            verify_device_badge(page,width)
        if width==390:
            download_diagnostics(page,'diagnosticsButton')
            assert page.locator('#page-settings').is_visible()
            print('PASS settings downloads the diagnostic report directly')
            fixture('usb-change-mismatch')
            page.locator('#usb-share-toggle').click()
            page.locator('#usb-share-state').get_by_text('设置结果尚未确认',exact=False).wait_for()
            assert page.locator('#usb-share-toggle').get_attribute('aria-checked') is None
            assert page.locator('#usb-share-toggle').is_disabled()
            fixture('usb-status-failed')
            click(page,'refreshButton')
            page.locator('#usb-share-state').get_by_text('所有者',exact=False).wait_for()
            assert '尚未确认' in page.locator('#usb-share-state').inner_text()
            fixture('usb-change-mismatch')
            click(page,'refreshButton')
            page.locator('#usb-share-state').get_by_text('当前设置与上次请求一致',exact=False).wait_for()
            assert page.locator('#usb-share-toggle').get_attribute('aria-checked')=='false'
            fixture('ready')
            click(page,'refreshButton')
            page.wait_for_function("() => document.querySelector('#usb-share-toggle').getAttribute('aria-checked') === 'true'")
            print('PASS USB share mismatched write, denied read, confirmed recovery and top bar refresh')

            fixture('usb-guarded')
            writes_before=sum(c['op']=='usb_share_set' for c in fixture()['calls'])
            page.locator('#usb-share-read').click()
            page.wait_for_function("() => document.querySelector('#usb-share-toggle').textContent==='重新开启 USB 供网'")
            assert page.locator('#usb-share-toggle').get_attribute('aria-checked') is None
            assert page.locator('#usb-share-dns').is_disabled()
            assert '尚未确认已保存' in page.locator('#usb-share-state').inner_text()
            assert page.locator('#usb-share-stop').is_visible()
            assert sum(c['op']=='usb_share_set' for c in fixture()['calls'])==writes_before
            page.locator('#usb-share-toggle').click()
            page.wait_for_function("() => document.querySelector('#usb-share-toggle').getAttribute('aria-checked') === 'true'")
            assert sum(c['op']=='usb_share_set' for c in fixture()['calls'])==writes_before+1
            assert page.locator('#usb-share-dns').is_enabled()
            fixture('ready')
            print('PASS USB incomplete rollback requires an explicit reapply before reporting active')
        page.locator('#usb-share-toggle').click()
        page.wait_for_function("() => document.querySelector('#usb-share-toggle').getAttribute('aria-checked') === 'false'")
        verify_firmware_panel(page,width)
        page.locator('#page-settings .workspace-maintenance a').click()
        page.wait_for_url('**/#account')
        assert page.locator('#accountOrigin').inner_text()==origin
        assert page.locator('#accountDeviceKey').inner_text()==bytes(fixture()['device']).hex()
        assert len(page.locator('#accountBrowserKey').inner_text())==64
        assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
        if width==390:
            page.locator('#accountReauth').click()
            page.wait_for_function("() => document.querySelector('#accountSession').textContent.includes('重新验证')")
            page.locator('#configurationStart').click()
            page.wait_for_function("() => document.querySelector('#accountIndicator').textContent.includes('已开启')")
            page.locator('#configurationStop').click()
            page.wait_for_function("() => document.querySelector('#accountIndicator').textContent.includes('已结束')")
            verify_sms_review(page)
        page.goto(origin)
        page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
        assert page.locator('html').get_attribute('data-theme') == 'porcelain'
        assert page.evaluate('window.cspErrors') == [], width
        page.evaluate("location.hash = 'account'")
        if width == 390:
            # A new tab with empty sessionStorage needs a fresh owner proof.
            other = ctx.new_page()
            other.goto(origin+'/#account')
            other.wait_for_function("() => document.documentElement.dataset.session==='signed-in'")
            other.close()
        page.locator('#accountLogout').click()
        page.wait_for_url('**/#login?next=account')
        page.reload()
        assert page.locator('#loginPage').is_visible() and not page.locator('.app-shell').is_visible()
        assert page.locator('#topbarLineNumber').text_content()=='号码未提供'
        assert page.locator('#topbarAddress').text_content()=='—'
        assert page.locator('#topbarDataRates').is_hidden()
        if width==390:
            verify_password_reconnect(page)
            # A fresh tab exactly at the 30-day boundary must not sign in.
            expired = ctx.new_page()
            expired.add_init_script("const clock=Date.now;Date.now=()=>clock()+30*86400000")
            expired.goto(origin)
            expired.wait_for_function("() => !document.querySelector('#passwordLogin').disabled")
            assert expired.locator('#loginPage').is_visible()
            expired.close()
            print('PASS trusted browser, explicit sign-out, and fixed 30-day expiration')
        assert not errors, (width, errors)
        ctx.close()
        print(f'PASS workspace layout, signed session, lists, tools and legacy access {width}px')


def verify_mobile(browser):
    found=web_mobile_audit.audit(browser,origin,fixture,expect)
    assert not found,'\n'.join(f'{line}  <- {len(where)}: {where[0]}' for line,where in sorted(found.items()))
    print('PASS mobile pages across six themes: width, touch size, text entry and contrast',flush=True)


with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=os.getenv('WEB3_WEB_CHROMIUM'),headless=True,args=['--no-sandbox','--disable-dev-shm-usage'])
    try:
        if os.getenv('RSH_MOBILE_ONLY')!='1':
            verify_login_recovery(browser)
            if os.getenv('RSH_LOGIN_RECOVERY_ONLY') == '1':
                sys.exit(0)
            verify_workspace(browser)
            if all(os.getenv(key) != '1' for key in ('RSH_DESK_ONLY','RSH_WORKSPACE_ONLY','RSH_TOPBAR_ONLY')):
                verify_workspace(browser, desk_only=True)
        if os.getenv('RSH_WORKSPACE_ONLY')!='1' and os.getenv('RSH_TOPBAR_ONLY')!='1':
            verify_mobile(browser)
        for width in ([] if os.getenv("RSH_WORKSPACE_ONLY") == "1" or '1' in (os.getenv('RSH_TOPBAR_ONLY'),os.getenv('RSH_MOBILE_ONLY')) else [320,390,960,1440]):
            fixture('ready',reset=True,consoleData=dict(head=40,deleted=[],visibility='0',realm='fixture',line=7))
            context=browser.new_context(viewport=dict(width=width,height=900),timezone_id='Asia/Shanghai')
            page=context.new_page();page.set_default_timeout(8000);errors=[];page.on('pageerror',lambda e:errors.append(str(e)))
            page.add_init_script("window.cspErrors=[];addEventListener('securitypolicyviolation',e=>cspErrors.push(e.effectiveDirective))")
            page.route('**/*',lambda r:r.continue_() if r.request.url.startswith(origin+'/') else r.abort())
            page.goto(origin+'/classic');page.wait_for_function("()=>document.documentElement.dataset.page==='login'")
            assert page.locator('#password-login').is_visible()
            assert page.locator('#first-setup').is_hidden()
            assert page.locator('#login-usage-slot #side-usage').is_visible()
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),f'login overflow {width}'
            page.locator('#show-owner-password').click()
            assert page.locator('#owner-password').get_attribute('type')=='text'
            page.locator('#show-owner-password').click()
            if os.getenv('RSH_LOGIN_ONLY')=='1':
                out=Path('.local/web5-console');out.mkdir(parents=True,exist_ok=True)
                page.screenshot(path=str(out/f'login-{width}.png'),full_page=True)
                assert not errors,errors
                assert page.evaluate('cspErrors')==[]
                print(f'PASS pre-login layout {width}px')
                context.close()
                continue
            login(page,bytes(fixture()['device']).hex());wait_rows(page,16)
            check_appearance(page,width)
            # A paired phone arrives outside this signed browser fixture.
            fixture('ready',airsimData=dict(enabled=True,pcm_rate=8000,pairings=[],window_seconds=None))
            page.locator('[data-go=security]').first.evaluate('(e)=>e.click()')
            page.wait_for_function("()=>document.querySelector('#c-as-msg').textContent.includes('0 条 iPhone 配对记录')")
            page.locator('#c-as-rate').select_option('16000')
            fixture('ready',airsimData=dict(pairings=[dict(id='0123456789abcdef01234567',device_hint='TEST',last_peer='192.168.1.20',last_seen_ms=1793600000000)]))
            page.wait_for_function("()=>document.querySelectorAll('#c-as-list>div').length===1")
            assert 'TEST' in page.locator('#c-as-list').text_content()
            assert page.locator('#c-as-rate').input_value()=='16000','poll erased unsaved quality'
            fixture('airsim-denied')
            page.wait_for_function("()=>document.querySelector('#c-as-msg').textContent.includes('配对列表暂未更新')")
            assert page.locator('#c-as-list>div').count()==1,'failed read erased saved phone'
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),f'AirSIM overflow {width}'
            assert all(c['op']=='airsim_status' for c in fixture()['calls'] if c['op'].startswith('airsim_'))
            fixture('ready')
            console_nav(page,width,'inbox');wait_rows(page,40)
            assert '收到顺序' in page.locator('.console-order-note').first.text_content();assert page.locator('.console-order-note').evaluate_all('(rows)=>rows.some(e=>e.getBoundingClientRect().height>0)')
            assert '通知40' in page.locator('#c-mail-list button').first.text_content(),'old SMS timestamp must not move newest receipt'
            assert page.locator('#c-mh-q-sms').text_content()=='40'
            assert '已结束' in page.locator('#c-call-list').text_content()
            assert '方向未知' in page.locator('#c-call-list').text_content()
            page.locator('#c-mc-sms button' if width<768 else '#c-mail-list button').first.click()
            page.wait_for_function("()=>document.querySelector('#c-mail-body').textContent.includes('这是很长')")
            assert '2001-01-01 09:02:03' in page.locator('#c-mail-time').text_content()
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'),f'overflow {width}'
            # Reopen the same inbox using the visible navigation at either width.
            console_nav(page,width,'inbox')
            page.locator('#c-mc-sms button' if width<768 else '#c-mail-list button').nth(1).click()
            page.wait_for_function("()=>document.querySelector('#c-mail-time').textContent.includes('时间无效')")
            console_nav(page,width,'inbox')
            fixture('ready',consoleData=dict(deleted=[40],visibility='1'))
            click(page,'c-mail-refresh');wait_rows(page,39)
            assert '通知39' in page.locator('#c-mail-list button').first.text_content()
            assert page.locator('#c-mh-q-sms').text_content()=='39'
            fixture('ready',consoleData=dict(head=65,deleted=[],visibility='2'))
            click(page,'c-mail-refresh');wait_rows(page,65)
            assert page.locator('#c-mail-more').count()==0
            assert len(set(page.locator('#c-mail-list button .p').all_text_contents()))==65
            # A visibility change between pages must not publish a mixed snapshot.
            fixture('changed-visibility',consoleData=dict(visibility='4'))
            click(page,'c-mail-refresh');wait_rows(page,0)
            assert '未全部读取' in page.locator('#c-mail-empty').text_content()
            fixture('ready');click(page,'c-mail-refresh');wait_rows(page,65)
            fixture('held');click(page,'c-mail-refresh')
            page.wait_for_function("async ()=>Boolean((await (await fetch('/fixture')).json()).held)")
            fixture('ready',consoleData=dict(line=8,realm='new',head=9))
            click(page,'c-mail-refresh');wait_rows(page,9)
            assert page.locator('#c-mail-list button').count()==9
            fixture('ready',consoleData=dict(head=0));click(page,'c-mail-refresh');wait_rows(page,0)
            assert page.locator('#c-mail-empty').text_content()=='没有短信'
            fixture('ready',consoleData=dict(head=9));click(page,'c-mail-refresh');wait_rows(page,9)
            fixture('denied');click(page,'c-mail-refresh');wait_rows(page,0)
            assert '暂不可用' in page.locator('#c-mail-empty').text_content()
            fixture('ready');click(page,'daily-logout');wait_rows(page,0)
            old_key=page.locator('#client-key').text_content()
            fixture('deny-login')
            page.evaluate("document.getElementById('c-legacy').hidden=false;document.getElementById('c-legacy').classList.add('debug');for(const n of document.getElementById('c-legacy').children)n.classList.remove('page-off')")
            page.locator('#account-panel').evaluate('e=>e.open=true');page.locator('#owner-username').fill('fixture-admin');page.locator('#owner-password').fill('fixture-wrong-password')
            click(page,'password-login')
            page.wait_for_function("()=>document.querySelector('#notice').textContent.includes('登录未通过')")
            assert page.locator('#client-key').text_content()==old_key,'failed password replaced paired key'
            assert page.locator('#owner-password').input_value()==''
            fixture('ready');login(page,bytes(fixture()['device']).hex());wait_rows(page,9)
            assert not errors,errors
            assert page.evaluate('cspErrors')==[]
            assert not fixture()['failures'],fixture()['failures']
            writes=[c for c in fixture()['calls'] if c['op'].startswith(('delete_','submit_','prepare_','set_'))]
            assert writes==[],writes
            out=Path('.local/web5-console');out.mkdir(parents=True,exist_ok=True)
            page.locator('[data-go=comms]').first.evaluate('(e)=>e.click()')
            page.screenshot(path=str(out/f'console-{width}.png'),full_page=True)
            print(f'PASS actual HTML/ESM {width}px: signed session, navigation and themes, 65 paged messages, timestamps, terminal/unknown calls, visibility and late refresh fences, logout, CSP and no writes')
            context.close()
        fixture('setup-required',reset=True,consoleData=dict(head=9,deleted=[],visibility='0',realm='setup',line=7))
        context=browser.new_context(viewport=dict(width=390,height=900))
        page=context.new_page()
        page.goto(origin+'/classic')
        page.locator('#first-setup').wait_for(state='visible')
        assert page.locator('#owner-login-alt').is_hidden()
        assert page.locator('#owner-login-form').is_hidden()
        assert page.locator('#setup-code').count() == 0
        assert page.locator('#first-setup a').get_attribute('href') == 'http://10.55.0.2/'
        assert not any(c['op'] in ('setup_challenge', 'setup_finish') for c in fixture()['calls'])
        assert not fixture()['failures'],fixture()['failures']
        context.close()
        context=browser.new_context(viewport=dict(width=390,height=900))
        page=context.new_page()
        page.goto(origin+'/#account')
        page.wait_for_url('**/#login?next=account')
        page.locator('#firstOwnerUsb').wait_for()
        assert page.locator('#deviceLoginForm').is_hidden() and page.locator('#browserPairDetails').count()==0
        assert page.locator('#firstOwnerUsb a').get_attribute('href')=='http://10.55.0.2/'
        context.close()
        print('PASS uninitialized HTTPS login directs users to USB setup')
    finally:browser.close()
