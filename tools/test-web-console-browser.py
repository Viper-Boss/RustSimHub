# SPDX-License-Identifier: AGPL-3.0-only
"""Fresh ephemeral Chromium profiles, loopback synthetic API, actual HTML and ESM."""
import json, os, sys, urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright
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
    fixture('archive-slow')
    def detail(request):
        return request.url==origin+'/api/v2' and request.post_data_json['command']['op']=='history_detail'
    with page.expect_request(detail):
        rows.last.click()
    with page.expect_response(lambda res:detail(res.request) and res.request.post_data_json['command']['entity']=='sms'):
        page.locator('#historySource').select_option('b'*64)
    status('1 条')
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

def verify_sms_management(page):
    fixture('sms-management',consoleData=dict(deleted=list(range(1,18)),visibility='2'))
    page.locator('#trashButton').click()
    page.wait_for_function("() => document.querySelectorAll('#trash-list .sms-row').length===16")
    page.locator('#more-trash').click()
    page.wait_for_function("() => document.querySelectorAll('#trash-list .sms-row').length===17")
    trash = page.locator('#trash-list .sms-row').last
    trash.get_by_role('button',name='查看').click()
    page.get_by_text('模拟回收站正文',exact=False).wait_for()
    page.once('dialog',lambda dialog:dialog.dismiss())
    trash.get_by_role('button',name='恢复').click()
    assert not any(c['op']=='restore_sms' for c in fixture()['calls'])
    page.once('dialog',lambda dialog:dialog.accept())
    trash.get_by_role('button',name='恢复').click()
    page.wait_for_function("() => document.querySelector('#sms-management-state').textContent.includes('已恢复')")
    page.locator('#trashBack').click()
    assert page.locator('#trashCard').is_hidden() and page.locator('#messagesWorkspace').is_visible()
    row = page.locator('#messageList [data-message="00000000-0000-4000-8000-000000000040"]')
    row.click()
    page.locator('#sms-compare').click()
    page.get_by_text('模拟候选旧短信',exact=False).wait_for()
    page.once('dialog',lambda dialog:dialog.accept())
    page.locator('#delete-sms').click()
    page.wait_for_function("() => document.querySelector('#sms-management-state').textContent.includes('已移到')")
    assert row.count()==0
    assert sum(c['op']=='delete_sms' for c in fixture()['calls'])==1
    assert sum(c['op']=='restore_sms' for c in fixture()['calls'])==1
    page.locator('#sms-read-all').click()
    page.get_by_text('收件箱没有短信',exact=True).wait_for()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('ready',consoleData=dict(deleted=[],visibility='3'))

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
    page.locator('[data-summary="call"]').click()
    assert page.locator('#recentMessages [data-summary-call]').count()==3
    assert page.locator('#summaryLink').get_attribute('href')=='#phone'
    page.locator('#recentMessages [data-summary-call]').first.click()
    page.locator('#page-phone.active').wait_for()
    page.locator('#callDetailOutput').get_by_text('0100000000',exact=False).wait_for()
    page.locator('#callDetailClose').click()
    page.evaluate("location.hash='messages'")
    page.locator('#page-messages.active').wait_for()
    page.locator('[data-filter="all"]').click()
    fixture('ready',consoleData=dict(head=40,visibility='71'))
    click(page,'refreshButton')
    wait_unread(0)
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

    fixture('records',consoleData=dict(head=3,visibility='8',deleted=[],hiddenCalls=[]))
    page.locator('[data-filter="otp"]').click()
    page.locator('[data-otp]').wait_for()
    assert page.locator('[data-otp]').all_text_contents()==['482610']
    confirm('#otpClear',False)
    page.wait_for_function("() => !document.getElementById('otpClear').disabled && !document.getElementById('smsRecordsState').textContent")
    assert not any(c['op']=='set_sms_deleted_batch' for c in fixture()['calls'])
    fixture('records-mismatch')
    confirm('#otpClear')
    status('sms','操作结果待核对')
    assert page.locator('#otpClear').is_disabled()
    fixture('records')
    page.locator('#smsReconcile').click()
    status('sms','已刷新设备记录')
    page.locator('#smsSelect').click()
    page.locator('#smsAllShown').click()
    assert page.locator('#messageList input:checked').count()==1
    confirm('#smsBatch')
    status('sms','已移到回收站 1')
    assert page.locator('[data-otp]').count()==0
    page.locator('[data-filter="all"]').click()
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
    page.get_by_text('0100000000',exact=False).wait_for()
    page.locator('#callDetailClose').click()
    page.locator('#callSelect').click()
    assert page.locator('[data-call-select]').count()==2
    page.locator('[data-call-select]').first.check()
    confirm('#callBatch')
    status('call','已删除 1')
    confirm('#callClear')
    status('call','已删除 1')
    assert page.locator('[data-call-detail]').count()==1
    assert page.locator('[data-call-detail]').get_attribute('data-call-detail').endswith('032')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    fixture('ready',consoleData=dict(head=40,visibility='9',deleted=[],hiddenCalls=[]))
    page.evaluate('''() => {
        window.confirm=window.recordConfirm.original;
        delete window.recordConfirm;
    }''')
    print('PASS workspace record ranges, mismatch reconciliation and active call exclusion at 390px')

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
    assert page.locator('#browserLogin').is_disabled()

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
    page.locator('.phone-manual > summary').click()
    page.get_by_text('已恢复准备回执，可查询或取消。',exact=True).wait_for()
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
    live.get_by_text('0100000000',exact=False).wait_for()
    assert page.locator('#c-ph-keys').get_attribute('data-mode')=='call'
    assert page.locator('#phone-tone-send').is_disabled()
    assert page.locator('#phone-number').get_attribute('readonly') is not None
    assert live.get_by_role('button',name='接听',exact=True).is_visible()
    live.get_by_role('button',name='拒接',exact=True).click()
    page.wait_for_function("() => document.querySelector('#phone-state').textContent.includes('来电已拒接')")
    assert sum(c['op']=='submit_call' for c in fixture()['calls'])==1
    page.reload()
    page.wait_for_url('**/#phone')
    page.get_by_text('操作回执',exact=True).click()
    page.locator('#phone-query').click()
    page.wait_for_function("() => document.querySelector('#phone-state').textContent.includes('操作状态：已提交')")
    assert sum(c['op']=='submit_call' for c in fixture()['calls'])==1
    page.locator('#phone-close').click()
    page.wait_for_function("() => document.querySelector('#phone-state').textContent.includes('已保存回执')")
    assert page.locator('#phone-query').is_disabled()
    fixture('ready')

def verify_network_policy(page):
    fixture('network-fallback')
    page.locator('#networkDetailsRefresh').click()
    page.locator('#networkLinks').get_by_text('192.168.1.9/24',exact=True).wait_for()
    page.locator('#scanWifi').click()
    page.wait_for_function("() => document.querySelector('.wifi-card .pill').textContent.includes('缓存')")
    assert page.locator('#wifiList .wifi-row').last.get_attribute('aria-disabled')=='true'
    page.locator('#limitButton').click()
    assert page.locator('#policyAckRow').is_visible()
    page.locator('#policyEnabled').check()
    page.locator('#policyGb').fill('6.5')
    page.locator('#policyResetDay').fill('15')
    page.locator('#policyAckGap').check()
    page.locator('#policySave').click()
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent.includes('正在核对')")
    page.reload()
    page.wait_for_url('**/#network')
    page.locator('#limitButton').click()
    assert page.locator('#policySave').is_disabled()
    fixture('network-applied')
    page.locator('#policyQuery').click()
    page.wait_for_function("() => document.querySelector('#policyStatus').textContent.includes('已应用')")
    assert sum(c['op']=='set_network_policy' for c in fixture()['calls'])==1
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

def verify_workspace(browser):
    widths=tuple(map(int,os.getenv("RSH_WORKSPACE_WIDTHS","320,390,960,1440,1536,2400").split(",")))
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
        if width == 390:
            page.locator('#browserPairDetails > summary').click()
            page.locator('#pairPin').fill('0'*64)
            page.locator('#requestPairing').click()
            page.wait_for_function("() => document.querySelector('#pairResult').textContent.includes('不一致')")
            assert not any(c['op']=='pair_challenge' for c in fixture()['calls'])
            page.locator('#pairPin').fill(bytes(fixture()['device']).hex())
            page.locator('#requestPairing').click()
            page.wait_for_function("() => document.querySelector('#pairResult').textContent.includes('申请编号')")
            assert sum(c['op']=='pair_proof' for c in fixture()['calls'])==1
            assert page.locator('.app-shell').is_hidden()
        page.goto(origin + '/#settings')
        page.wait_for_url('**/#login?next=settings')
        page.reload()
        page.keyboard.press('Escape')
        assert page.get_by_role('heading', name='登录设备').is_visible()
        assert not page.locator('#page-settings').is_visible()
        page.locator('#browserLogin').click()
        page.wait_for_url('**/#settings')
        page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
        assert page.locator('#loginPage').is_hidden()
        assert page.locator('#page-settings .usb-share-card').is_visible()
        assert page.locator('.workspace-card').get_attribute('href') == '#settings'
        assert page.locator('#page-settings .resource-list .progress-track i').evaluate_all(
            "els => els.every(e => e.getBoundingClientRect().width === 0)")
        card = page.locator('.usb-share-card').bounding_box()
        title = page.locator('#usb-share-heading').bounding_box()
        assert title['x'] >= card['x'] + 14 and title['y'] >= card['y'] + 14
        page.evaluate("location.hash = 'overview'")
        page.wait_for_function("() => document.querySelectorAll('#recentMessages [data-message]').length === 4")
        if width == 390:
            fixture('refresh-busy')
            page.locator('#refreshButton').click()
            page.wait_for_function("() => document.querySelector('#syncTime').textContent.startsWith('刚刚')")
            reads=fixture()['calls']
            for op in ('system_status','line_status','call_status','network_diagnostics','inbox_recent','calls_recent'):
                busy=next(i for i,call in enumerate(reads) if call['op']==op and call.get('busy'))
                assert any(call['op']==op and not call.get('busy') for call in reads[busy+1:]),op
            fixture('ready')
            print('PASS busy status and history reads recover during refresh')
            fixture('sim-absent')
            page.locator('#refreshButton').click()
            page.wait_for_function("() => document.querySelector('#simLineState').textContent==='未插 SIM'")
            page.locator('#quickSmsButton').click()
            page.locator('#smsRecipient').fill('12345')
            page.locator('#smsBody').fill('模拟草稿')
            assert page.locator('#sendSms').is_disabled() and page.locator('#prepareSmsReview').is_disabled()
            assert '未插 SIM' in page.locator('#composeModeNote').text_content()
            page.keyboard.press('Escape')
            assert page.locator('#phone-dial').is_disabled()
            assert page.locator('#phone-manual-prepare').is_disabled()
            fixture('ready')
            page.locator('#refreshButton').click()
            page.wait_for_function("() => document.querySelector('#simLineState').textContent==='SIM 就绪'")
            page.locator('#quickSmsButton').click()
            assert page.locator('#smsBody').input_value()=='模拟草稿'
            assert page.locator('#sendSms').is_enabled()
            page.locator('#smsRecipient').fill('')
            page.locator('#smsBody').fill('')
            page.keyboard.press('Escape')
            print('PASS confirmed SIM absence disables new communication but preserves drafts')
        assert page.locator('#page-overview .device-hero').is_visible()
        assert page.locator('#page-overview .metric-card').count() == 4
        page.locator('#themeButton').click()
        page.locator('[data-theme-choice=porcelain]').click()
        page.keyboard.press('Escape')
        assert page.locator('#page-overview .metric-card:nth-child(4) strong').text_content() == '39'
        page.wait_for_function("() => document.querySelector('.chart-total strong').textContent === '设备暂未提供网络监测'")
        page.wait_for_function("() => [...document.querySelectorAll('#nknTopbarCounts [data-count]')].map(e=>e.textContent).join() === '1,2,3'")
        assert '国内节点' in page.locator('#nknTopbarCounts [data-status]').text_content()
        stats=page.locator('#nknTopbarCounts').bounding_box()
        bar=page.locator('.topbar').bounding_box()
        assert abs((stats['x']+stats['width']/2)-(bar['x']+bar['width']/2))<3,(width,stats,bar)
        right=page.locator('.topbar-right').bounding_box()
        if width<=1520:
            assert stats['y']>right['y']+right['height']-1
        else:
            left=page.locator('.breadcrumb').bounding_box()
            assert left['x']+left['width']<stats['x'] and stats['x']+stats['width']<right['x'],(width,left,stats,right)
        assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), (width,page.locator('.app-shell *').evaluate_all(
            "els=>els.filter(e=>e.getBoundingClientRect().right>innerWidth+.5).slice(0,16).map(e=>[e.tagName,e.id,e.className,e.getBoundingClientRect().right])"))
        audit_workspace_accessibility(page,width)
        if width >= 1440:
            device = page.locator('.device-hero').bounding_box()
            signal = page.locator('#page-overview .signal-card').bounding_box()
            assert device['x'] + device['width'] < signal['x'] and abs(device['y'] - signal['y']) < 2
            out = Path('.local/workspace-console')
            out.mkdir(parents=True, exist_ok=True)
            page.screenshot(path=str(out/f'overview-{width}.png'), full_page=True)
        page.locator('#recentMessages [data-message]').first.click()
        page.wait_for_function("() => document.querySelector('#messageDetail .message-body')?.textContent.startsWith('通知40')")
        if width <= 760:
            page.locator('[data-message-back]').click()
        page.locator('#moreMessages').click()
        page.wait_for_function("() => document.querySelectorAll('#messageList [data-message]').length === 32")
        if width == 390:
            verify_sms_management(page)
            verify_comms_summary(page)
            verify_bulk_records(page)
        for name in ('phone','network','hardware','sim','bluetooth','gnss','forwarding','security','processes','events','tools','settings'):
            page.evaluate('(name) => { location.hash = name; }', name)
            page.wait_for_function("name => document.querySelector('.page.active').id === 'page-' + name", arg=name)
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth'), (width,name,page.locator('.page.active *').evaluate_all("els=>els.filter(e=>e.getBoundingClientRect().right>innerWidth+1).slice(0,18).map(e=>[e.tagName,e.id,e.className,e.getBoundingClientRect().right])"))
            if name == 'phone' and width == 390:
                verify_phone(page)
                verify_manual_phone(page)
            if name == 'sim':
                toggle = page.locator('#data-roaming-toggle')
                page.wait_for_function("() => !document.querySelector('#data-roaming-toggle').disabled")
                page.once('dialog', lambda dialog: dialog.dismiss())
                toggle.click()
                assert not page.locator('#data-roaming-dialog').is_visible()
                page.once('dialog', lambda dialog: dialog.accept())
                toggle.click()
                assert page.locator('#data-roaming-submit').is_disabled()
                page.locator('#data-roaming-ack').check()
                page.locator('#data-roaming-submit').click()
                page.wait_for_function("() => document.querySelector('#data-roaming-toggle').getAttribute('aria-checked') === 'true'")
                toggle.click()
                page.wait_for_function("() => !document.querySelector('#data-roaming-toggle').disabled && document.querySelector('#data-roaming-label').textContent === '关闭'")
            if name == 'events':
                page.wait_for_function("() => document.querySelector('#eventSyncState').textContent.includes('已读到当前末尾')")
                assert '收到短信' in page.locator('#smsDeviceEvents li').inner_text()
                assert '发现通话' in page.locator('#callsDeviceEvents li').inner_text()
                page.locator('#eventsRefresh').click()
                page.wait_for_function("() => document.querySelector('#eventSyncState').textContent.includes('0 条短信事件')")
                page.locator('#eventsRestart').click()
                page.wait_for_function("() => document.querySelector('#eventSyncState').textContent.includes('1 条短信事件')")
                assert page.locator('#smsDeviceEvents li').count()==1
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
                    page.get_by_text('一次性配对码 000042。请在 N1 输入。',exact=True).wait_for()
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
                page.locator('#ap-wifi-ssid').fill('Fixture-LAN')
                page.locator('#ap-wifi-passphrase').fill('synthetic-password')
                page.locator('#ap-wifi-show').check()
                assert page.locator('#ap-wifi-passphrase').get_attribute('type')=='text'
                page.locator('#ap-wifi-begin').click()
                page.wait_for_function("() => !document.querySelector('#ap-wifi-confirm').hidden")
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
                    assert '117.0' in page.locator('#hwMemoryTrendPath').get_attribute('d')
                    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
                    fixture('network-sample-gap')
                    page.evaluate("location.hash='network'")
                    page.locator('#networkDetailsRefresh').click()
                    page.wait_for_function("() => document.querySelector('#networkReceiveRate').textContent==='—'")
                    assert page.locator('#networkSendRate').text_content()=='—'
                    assert bars.last.evaluate("(bar)=>bar.style.getPropertyValue('--sample-height')")=='0%'
                    fixture('ready')
                    print('PASS workspace radio frequencies, receive/transmit samples, quota counters and no-signal projection')
            if name == 'forwarding':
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
                assert '已失效' not in page.locator('#airsimPairingMeta').text_content()
                if width == 390:
                    assert page.locator('#airsimPair').is_disabled()
                    fixture('ready', airsimData={'window_seconds':None,'pairings':[
                        {'id':'1'*24,'device_hint':'a1b2','last_peer':'192.0.2.73','last_seen_ms':1765440000000}
                    ]})
                    airsim_pair = page.locator('.airsim-row').filter(has_text='a1b2')
                    airsim_pair.wait_for()
                    assert '192.0.2.73' in airsim_pair.inner_text()
                    assert page.locator('#airsimPairingTicket').is_hidden()

                    fixture('airsim-denied')
                    page.locator('#airsimRead').click()
                    page.wait_for_function("() => document.querySelector('#airsimState').textContent === '状态待确认'")
                    assert airsim_pair.is_visible() and airsim_pair.get_by_role('button').is_disabled()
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
                    print('PASS workspace AirSIM read-only pairing refresh, failed state and single revoke/close')
            if name == 'processes':
                page.wait_for_function("() => !document.querySelector('#processRefresh').disabled")
                assert page.locator('#processRows tr').count() == 2, (page.locator('#processState').text_content(), fixture()['calls'][-12:], fixture()['failures'], errors)
                page.locator('#processHideSleeping').check()
                assert page.locator('#processRows tr').count() == 1
            if name == 'tools':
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
                nkn.get_by_role('button',name='只读核对引擎状态').click()
                page.wait_for_function("() => document.querySelector('#nknControls').textContent.includes('已只读核对')")
                assert nkn.get_by_role('button',name='请求运行引擎').is_enabled()
                assert nkn.get_by_role('button',name='请求开启远程功能').is_disabled()
                stats = page.locator('#nknToolsCounts')
                stats.get_by_role('button',name='查询公开统计').click()
                page.wait_for_function("() => document.querySelector('#nknToolsCounts [data-status]').textContent.startsWith('国内节点')")
                assert stats.locator('[data-count]').all_text_contents() == ['1','2','3']
        page.wait_for_function("() => document.querySelector('#usb-share-toggle').getAttribute('aria-checked') === 'true'")
        page.locator('#usb-share-toggle').click()
        page.wait_for_function("() => document.querySelector('#usb-share-toggle').getAttribute('aria-checked') === 'false'")
        page.locator('#checkUpdate').click()
        page.wait_for_function("() => document.querySelector('#update-package-current').textContent === '当前 143'")
        assert page.locator('#firmwareModal').is_visible()
        assert page.url == origin + '/#settings'
        page.locator('#update-package').set_input_files(dict(name='fixture.rshapp', mimeType='application/octet-stream', buffer=b'test application'))
        page.wait_for_function("() => !document.querySelector('#update-package-submit').disabled")
        assert page.locator('#update-package-epoch').inner_text() == '144'
        page.once('dialog', lambda dialog: dialog.dismiss())
        page.locator('#update-package-submit').click()
        assert page.locator('#update-package-submit').is_enabled()
        page.once('dialog', lambda dialog: dialog.accept())
        page.locator('#update-package-submit').click()
        page.wait_for_function("() => document.querySelector('#update-package-receipt').textContent.includes('通过健康检查')")
        assert page.locator('#update-package-submit').is_disabled()
        assert page.locator('#update-package-current').inner_text() == '当前 144'
        fixture('no-update-provider')
        page.locator('#update-package-query').click()
        page.wait_for_function("() => document.querySelector('#update-package-state').textContent.includes('未启用网页安装服务')")
        assert page.locator('#update-package-submit').is_disabled()
        fixture('ready')
        assert page.evaluate('document.documentElement.scrollWidth <= innerWidth')
        page.keyboard.press('Escape')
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
        page.locator('#accountLogout').click()
        page.wait_for_url('**/#login?next=account')
        page.reload()
        assert page.locator('#loginPage').is_visible() and not page.locator('.app-shell').is_visible()
        if width==390:
            verify_password_reconnect(page)
        assert not errors, (width, errors)
        ctx.close()
        print(f'PASS workspace layout, signed session, lists, tools and legacy access {width}px')


with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=os.getenv('WEB3_WEB_CHROMIUM'),headless=True,args=['--no-sandbox','--disable-dev-shm-usage'])
    try:
        verify_workspace(browser)
        for width in ([] if os.getenv("RSH_WORKSPACE_ONLY") == "1" else [320,390,960,1440]):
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
        assert page.locator('#deviceLoginForm').is_hidden() and page.locator('#browserPairDetails').is_hidden()
        assert page.locator('#firstOwnerUsb a').get_attribute('href')=='http://10.55.0.2/'
        context.close()
        print('PASS uninitialized HTTPS login directs users to USB setup')
    finally:browser.close()
