# SPDX-License-Identifier: AGPL-3.0-only
"""Phone checks for the web workspace: overflow, touch size, text entry, contrast, keyboard."""
import os

PAGES = ('overview', 'messages', 'phone', 'network', 'hardware', 'sim', 'bluetooth', 'wifi-setup', 'gnss', 'forwarding',
         'security', 'processes', 'events', 'tools', 'history', 'account', 'settings')
WIDTHS = (320, 360, 390, 430)

# Every finding is a string that names the element, so a failure can be acted on.
AUDIT = r'''() => {
  const found=new Set(),add=(kind,e,extra)=>found.add(kind+' '+e.tagName.toLowerCase()+(e.id?'#'+e.id:'.'+String(e.className?.baseVal??e.className).trim().split(/\s+/).join('.'))+' '+(e.textContent||e.placeholder||e.getAttribute('aria-label')||'').trim().replace(/\s+/g,' ').slice(0,18)+' '+extra);
  const root=document.querySelector('#loginPage:not([hidden])')||document.body;
  const shown=e=>{const r=e.getBoundingClientRect(),s=getComputedStyle(e);return r.width>1&&r.height>1&&s.visibility==='visible'&&+s.opacity>0&&e.checkVisibility();};
  const wide=document.documentElement.scrollWidth-innerWidth;
  if(wide>0)found.add('overflow page '+wide+'px');
  for(const e of root.querySelectorAll('button,a[href],input,select,textarea,summary,[role=button],[role=switch]')){
    if(!shown(e)||e.type==='hidden')continue;
    let box=e.getBoundingClientRect();
    if(['checkbox','radio'].includes(e.type)&&e.closest('label'))box=e.closest('label').getBoundingClientRect();
    // A pseudo element may extend the area that reacts to a finger.
    let w=box.width,h=box.height;
    for(const hit of [getComputedStyle(e,'::before'),getComputedStyle(e,'::after')])if(hit.content!=='none'&&hit.position==='absolute'&&hit.pointerEvents!=='none'){w=Math.max(w,parseFloat(hit.width)||0);h=Math.max(h,parseFloat(hit.height)||0);}
    // Links inside a sentence are exempt, as in WCAG 2.5.8.
    const inline=e.tagName==='A'&&getComputedStyle(e).display==='inline'&&e.parentElement.textContent.trim().length>e.textContent.trim().length+4;
    if(!inline&&(h<43.5||w<43.5))add('small',e,Math.round(w)+'x'+Math.round(h));
    if(box.right>innerWidth+1||box.left<-1){let p=e.parentElement,clip=false;for(;p;p=p.parentElement)if(['auto','scroll','hidden'].includes(getComputedStyle(p).overflowX)&&p!==document.body)clip=true;if(!clip)add('outside',e,Math.round(box.right));}
    if(e.matches('input:not([type=checkbox]):not([type=radio]):not([type=range]):not([type=file]),select,textarea')){
      if(parseFloat(getComputedStyle(e).fontSize)<16)add('zoom',e,getComputedStyle(e).fontSize);
      if(!e.labels?.length&&!e.getAttribute('aria-label')&&!e.getAttribute('aria-labelledby'))add('unnamed',e,'');
      if(e.matches('input')&&!e.getAttribute('autocomplete')&&['password','tel','email'].includes(e.type))add('autocomplete',e,e.type);
    }
  }
  const parse=c=>{const m=c.match(/[\d.]+/g)?.map(Number);if(!m)return null;if(c.startsWith('color(srgb'))return [m[0]*255,m[1]*255,m[2]*255,m[3]??1];return c.startsWith('rgb')?[m[0],m[1],m[2],m[3]??1]:null;};
  const lum=c=>{const f=c.slice(0,3).map(v=>{v/=255;return v<=.03928?v/12.92:((v+.055)/1.055)**2.4;});return .2126*f[0]+.7152*f[1]+.0722*f[2];};
  const over=(a,b)=>[0,1,2].map(i=>a[i]*a[3]+b[i]*(1-a[3])).concat(1);
  const walker=document.createTreeWalker(root,NodeFilter.SHOW_TEXT);
  while(walker.nextNode()){
    const e=walker.currentNode.parentElement;
    if(!walker.currentNode.textContent.trim()||!e||!shown(e)||e.closest('svg,script,style,[aria-hidden=true],:disabled,[aria-disabled=true],option'))continue;
    const layers=[];let fade=1,image=false;
    for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);fade*=+s.opacity;if(s.backgroundImage!=='none'){image=true;break;}const c=parse(s.backgroundColor);if(!c){image=true;break;}if(c[3])layers.push(c);if(c[3]===1)break;}
    if(image||!layers.length||layers.at(-1)[3]!==1)continue;
    const back=layers.reverse().reduce((b,c)=>over(c,b)),s=getComputedStyle(e),ink=parse(s.color);if(!ink)continue;
    const front=over([...ink.slice(0,3),ink[3]*fade],back),[x,y]=[lum(front),lum(back)].sort((a,b)=>b-a),ratio=(x+.05)/(y+.05);
    const size=parseFloat(s.fontSize),large=size>=24||size>=18.66&&+s.fontWeight>=700;
    if(ratio<(large?3:4.5)-.01)add('contrast',e,ratio.toFixed(2));
  }
  return [...found];
}'''


def hit(target, width):
    """Check the actual tap point, including sticky chrome and the simulated IME."""
    assert target.evaluate("""el=>{
      const r=el.getBoundingClientRect(), v=visualViewport;
      return r.width>=44 && r.height>=44 && r.left>=0 && r.right<=innerWidth+1 &&
        r.top>=v.offsetTop && r.bottom<=v.offsetTop+v.height+1 &&
        el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
    }"""), (width, target, target.bounding_box())


def mobile_actions(page, fixture, expect, width):
    # Request live data again so the management capability and message IDs agree.
    fixture('mobile-inbox', consoleData=dict(deleted=[2]))
    page.goto(page.url.split('#')[0]+'#messages')
    page.reload()
    page.locator('#page-messages.active').wait_for()
    page.locator('#messageList [data-message]').first.tap()
    body = page.locator('#messageDetail .message-body')
    expect(body).to_contain_text('正文结束')
    text = '长中文通知，核对正文与换行。'*24+'\n'+'A'*120+'正文结束'
    assert body.inner_text() == text
    assert body.evaluate('el=>el.scrollWidth<=el.clientWidth+1 && el.scrollHeight<=el.clientHeight+1')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    inbox = page.locator('#messagesWorkspace .inbox-panel')
    expect(inbox).to_be_hidden()
    page.set_viewport_size(dict(width=1440, height=760))
    expect(inbox).to_be_visible()
    left, right = inbox.bounding_box(), page.locator('#messageDetail').bounding_box()
    assert left['x'] + left['width'] <= right['x'] + 1 and right['x'] + right['width'] <= 1441
    assert body.inner_text() == text and body.evaluate('el=>el.scrollWidth<=el.clientWidth+1')
    page.set_viewport_size(dict(width=width, height=760))
    expect(inbox).to_be_hidden()
    page.locator('#messageDetail [data-message-back]').tap()
    expect(inbox).to_be_visible()
    page.locator('#trashButton').tap()
    row = page.locator('#trash-list .sms-row').first
    view = row.get_by_role('button', name='查看')
    view.scroll_into_view_if_needed()
    hit(view, width)
    view.tap()
    trash = page.locator('#trash-detail')
    expect(trash).to_contain_text(text)
    assert trash.evaluate("""el=>{
      el.scrollTop=el.scrollHeight;
      return el.scrollWidth<=el.clientWidth+1 && el.scrollTop+el.clientHeight>=el.scrollHeight-1;
    }""")
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.locator('#trashBack').tap()

    fixture('ready')
    page.evaluate("location.hash='network'")
    page.locator('#page-network.active').wait_for()
    page.locator('#manualWifi').tap()
    ssid = page.locator('#wifiSsid')
    ssid.tap()
    ssid.fill('测试无线网络名称')
    password = page.locator('#wifiPassphrase')
    password.tap()
    # The browser pans the visual viewport as well as shrinking it for the keyboard.
    page.evaluate("""()=>{
      const v=visualViewport;
      Object.defineProperties(v,{height:{configurable:true,value:290},offsetTop:{configurable:true,value:120}});
      v.dispatchEvent(new Event('resize'));
    }""")
    expect(password).to_be_focused()
    assert page.locator('#wifiModal .modal').evaluate('''el=>{
      const r=el.getBoundingClientRect(), v=visualViewport;
      return r.top>=v.offsetTop && r.bottom<=v.offsetTop+v.height;
    }'''), (width, 'network dialog outside visual viewport')
    hit(password, width)
    page.keyboard.insert_text('fixture-only')
    start = page.locator('#wifiBegin')
    start.scroll_into_view_if_needed()
    hit(start, width)
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.evaluate("""()=>{
      const v=visualViewport;
      delete v.height; delete v.offsetTop; v.dispatchEvent(new Event('resize'));
    }""")
    page.keyboard.press('Escape')
    expect(page.locator('#wifiModal')).to_be_hidden()

    fixture('phone-mobile', consoleData=dict(connected=False))
    page.evaluate("location.hash='phone'")
    page.locator('#phone-refresh').tap()
    expect(page.locator('#phoneMetaStage')).to_have_text('有来电')
    expect(page.locator('#phone-hangup')).to_be_hidden()
    page.locator('.phone-manual > summary').tap()
    page.locator('#phone-manual-kind').select_option('accept')
    page.locator('#phone-manual-prepare').tap()
    page.once('dialog', lambda dialog: dialog.accept())
    page.locator('#phone-manual-submit').tap()
    hangup = page.locator('#phone-hangup')
    expect(hangup).to_be_enabled()
    expect(page.locator('#phoneMetaStage')).to_have_text('通话中')
    page.set_viewport_size(dict(width=width, height=355))
    page.evaluate("window.scrollTo({top:document.body.scrollHeight,behavior:'instant'})")
    page.locator('#phoneActivity').tap()
    hit(hangup, width)
    hangup.tap()
    expect(hangup).to_be_hidden()
    page.set_viewport_size(dict(width=width, height=760))
    data = fixture()
    assert not data['failures'], data['failures']
    assert [c['op'] for c in data['calls'] if c['op'] in ('prepare_call','submit_call','wifi_trial','submit_sms')] == [
        'prepare_call','submit_call','prepare_call','submit_call']
    print(f'PASS mobile long inbox/trash, keyboard Wi-Fi focus and leased hangup {width}px', flush=True)


def trust_checks(page, fixture, expect, width):
    # The current workspace uses password login only. Exercise the separate
    # client pairing API directly, without introducing a second login control.
    fixture('identity-changed')
    start = len(fixture()['calls'])
    page.reload()
    expect(page.locator('#loginStatus')).to_contain_text('请使用用户名和密码重新登录')
    expect(page.locator('#loginTrust')).to_be_visible()
    expect(page.locator('#loginTrust')).to_contain_text('证书警告，请停止登录')
    expect(page.locator('#loginPage')).to_be_visible()
    assert not any(c['op'] in ('challenge', 'authenticate', 'pair_challenge') for c in fixture()['calls'][start:])
    fixture('deny-login')
    page.locator('#loginUsername').fill('fixture-owner')
    page.locator('#loginPassword').fill('fixture-password')
    page.locator('#passwordLogin').tap()
    expect(page.locator('#loginStatus')).to_contain_text('登录已失效或权限不足')
    expect(page.locator('#loginPassword')).to_have_value('')
    expect(page.locator('#loginPage')).to_be_visible()
    fixture('ready')
    start = len(fixture()['calls'])
    mismatch, receipt = page.evaluate("""async () => {
      const {RustSimHubAPI} = await import('/workspace/api-client.js');
      const api = new RustSimHubAPI();
      await api.init();
      const scopes=['status.read','sms.read','calls.read'];
      let mismatch;
      try { await api.pair(scopes, (api.pin[0]==='1'?'0':'1')+api.pin.slice(1)); }
      catch (error) { mismatch=error.message; }
      return [mismatch,Boolean((await api.pair(scopes,api.pin)).pairing_id)];
    }""")
    assert mismatch == '设备公钥与输入值不一致，未申请配对' and receipt
    assert [c['op'] for c in fixture()['calls'][start:] if c['op'].startswith('pair_')] == ['pair_challenge','pair_proof']
    page.route('**/api/v2', lambda route: route.abort('connectionrefused'))
    page.reload()
    expect(page.locator('#loginStatus')).to_have_text('暂时连不上设备，请检查网络后重新连接。')
    expect(page.locator('#retryLoginConnection')).to_be_visible()
    expect(page.locator('#retryLoginConnection')).to_be_enabled()
    expect(page.locator('#passwordLogin')).to_be_disabled()
    assert not fixture()['failures']
    print(f'PASS changed identity, denied login, pairing pin and offline status {width}px', flush=True)


def keyboard(page, expect, width):
    """A dialog and its message stay above a keyboard that covers 320px."""
    page.evaluate("()=>{location.hash='messages';}")
    page.locator('#page-messages.active').wait_for()
    page.locator('#composeButton').click()
    page.locator('#composeModal.open').wait_for()
    page.evaluate('''()=>{const v=visualViewport,full=v.height;window.covered=320;
      Object.defineProperty(v,'height',{configurable:true,get:()=>full-window.covered});v.dispatchEvent(new Event('resize'));}''')
    edge = 760 - 320
    recipient = page.locator('#smsRecipient')
    recipient.tap()
    expect(recipient).to_be_focused()
    hit(recipient, width)
    content = page.locator('#smsBody')
    content.tap()
    page.keyboard.insert_text('长中文输入测试。'*20)
    expect(content).to_be_focused()
    expect(content).to_have_value('长中文输入测试。'*20)
    hit(content, width)
    box = page.locator('#composeModal .modal').bounding_box()
    assert box['y'] >= 0 and box['y'] + box['height'] <= edge, (width, 'dialog behind keyboard', box)
    last = page.locator('#composeModal .modal-actions button').last
    last.scroll_into_view_if_needed()
    hit(last, width)
    box = last.bounding_box()
    assert box['y'] + box['height'] <= edge, (width, 'button behind keyboard', box)
    expect(page.locator('.mobile-nav')).to_be_hidden()
    page.evaluate("()=>{const t=document.createElement('div');t.className='toast';t.textContent='合成提示';document.querySelector('#toastContainer').append(t);}")
    box = page.locator('.toast').last.bounding_box()
    assert box['y'] + box['height'] <= edge, (width, 'message behind keyboard', box)
    page.evaluate("()=>{window.covered=0;visualViewport.dispatchEvent(new Event('resize'));}")
    assert not page.evaluate("()=>document.documentElement.classList.contains('keyboard-open')")


def audit(browser, origin, fixture, expect):
    """Walk every page as a phone does. Returns {finding: [where, ...]}."""
    found = {}
    widths = tuple(map(int, os.getenv('RSH_MOBILE_WIDTHS', ','.join(map(str, WIDTHS))).split(',')))
    for width in widths:
        fixture('ready', reset=True, consoleData=dict(head=40, deleted=[], visibility='0', realm='fixture', line=7))
        ctx = browser.new_context(viewport=dict(width=width, height=760), is_mobile=True, has_touch=True, reduced_motion='reduce', timezone_id='Asia/Shanghai')
        page = ctx.new_page()
        page.set_default_timeout(9000)
        page.route('**/*', lambda route: route.continue_() if route.request.url.startswith(origin + '/') else route.abort())

        def check(where):
            shots = os.getenv('RSH_MOBILE_SHOTS')
            for theme in ('porcelain', 'dark', 'arctic', 'ember', 'violet', 'rose'):
                page.evaluate('theme=>{document.documentElement.dataset.theme=theme;}', theme)
                if shots:
                    page.screenshot(path=f'{shots}/{where}-{width}-{theme}.png', full_page=True)
                for line in page.evaluate(AUDIT):
                    found.setdefault(line, []).append(f'{where}@{width}/{theme}')

        page.goto(origin)
        page.wait_for_url('**/#login')
        check('login')
        page.locator('#loginUsername').fill('fixture-owner')
        page.locator('#loginPassword').fill('fixture-password')
        reveal = page.locator('#revealLoginPassword')
        reveal.tap()
        expect(page.locator('#loginPassword')).to_have_attribute('type', 'text')
        expect(reveal).to_have_accessible_name('隐藏密码')
        page.locator('#passwordLogin').click()
        expect(page.locator('#loginPassword')).to_have_attribute('type', 'password')
        page.locator('#page-overview.active .device-hero').wait_for()
        page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
        # Use real choices here. Direct theme changes in check() only sample contrast.
        page.set_viewport_size(dict(width=width, height=568))
        page.locator('#themeButton').tap()
        for choice in page.locator('[data-theme-choice]').all():
            choice.tap()
            expect(choice).to_have_attribute('aria-pressed', 'true')
            expect(page.locator('#themeCurrent')).to_contain_text(choice.locator('strong').inner_text())
            assert page.locator('.theme-footer button').evaluate('''button => {
              const r=button.getBoundingClientRect();
              return r.bottom<=innerHeight && document.elementFromPoint(r.x+10,r.y+10)===button;
            }'''),width
        page.set_viewport_size(dict(width=568, height=320))
        for label in page.locator('.theme-meta strong').all():
            assert label.evaluate('''e => {
              const r=e.getBoundingClientRect(), box=e.closest('button').getBoundingClientRect();
              return r.top>=box.top && r.bottom<=box.bottom && r.bottom<innerHeight;
            }'''), 'theme label clipped in landscape'
        page.locator('.theme-footer button').tap()
        page.set_viewport_size(dict(width=width, height=760))
        for name in PAGES:
            page.evaluate('name=>{location.hash=name;}', name)
            page.wait_for_function("name=>document.querySelector('.page.active')?.id==='page-'+name", arg=name)
            page.evaluate("()=>document.querySelectorAll('.page.active details').forEach(d=>{d.open=true;})")
            page.wait_for_timeout(120)
            if name == 'network':
                rates = page.locator('.network-summary .small-stat')
                sizes = rates.evaluate_all('(cards)=>cards.map(c=>c.getBoundingClientRect().width)')
                assert len(sizes)==2 and abs(sizes[0]-sizes[1]) < 1, (width,sizes)
                expect(page.locator('.network-primary .pill')).to_be_visible()
                expect(page.locator('#wifiEmptyText')).to_contain_text('扫描网络')
                fixture('wifi-catalogue-failed')
                page.locator('#scanWifi').tap()
                expect(page.locator('#wifiEmptyText')).to_contain_text('无法读取')
                fixture('ready')
                page.locator('#scanWifi').tap()
                expect(page.locator('#wifiEmpty')).to_be_hidden()
                expect(page.locator('#wifiList')).to_contain_text('Fixture-Open')
                expect(page.locator('#toastContainer')).not_to_contain_text('无法读取 Wi-Fi')
                assert page.locator('.wifi-row').filter(has_text='Fixture-Open').locator('use[href="#i-lock"]').count()==0
            check(name)
        mobile_actions(page, fixture, expect, width)
        keyboard(page, expect, width)
        trust_checks(page, fixture, expect, width)
        ctx.close()
    return found
