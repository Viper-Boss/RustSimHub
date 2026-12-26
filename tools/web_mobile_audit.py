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
    box = page.locator('#composeModal .modal').bounding_box()
    assert box['y'] >= 0 and box['y'] + box['height'] <= edge, (width, 'dialog behind keyboard', box)
    last = page.locator('#composeModal .modal-actions button').last
    last.scroll_into_view_if_needed()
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
            for theme in ('porcelain', 'dark'):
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
        page.locator('#passwordLogin').click()
        page.locator('#page-overview.active .device-hero').wait_for()
        page.wait_for_function("() => document.documentElement.dataset.session === 'signed-in'")
        for name in PAGES:
            page.evaluate('name=>{location.hash=name;}', name)
            page.wait_for_function("name=>document.querySelector('.page.active')?.id==='page-'+name", arg=name)
            page.evaluate("()=>document.querySelectorAll('.page.active details').forEach(d=>{d.open=true;})")
            page.wait_for_timeout(120)
            check(name)
        keyboard(page, expect, width)
        ctx.close()
    return found
