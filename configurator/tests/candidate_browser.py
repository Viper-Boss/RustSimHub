# SPDX-License-Identifier: AGPL-3.0-only
"""Check the assembled recovery entry with real WebCrypto, IDB and WASM, no radio."""
import argparse
from http.server import ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Thread

from playwright.sync_api import sync_playwright
from browser import Handler, assemble

REALM = '11111111-1111-4111-8111-111111111111'
GRANT = '22222222-2222-4222-8222-222222222222'
CHOOSER = """
window.selections = [];
window.opens = 0;
Object.defineProperty(navigator, 'bluetooth', {value: {
  async requestDevice(options){
    selections.push({gesture:navigator.userActivation.isActive,options});
    if(!window.selectFake)throw new DOMException('cancelled','NotFoundError');
    const device = new EventTarget();
    device.gatt = {connect(){opens++; throw Error('unexpected open')},disconnect(){}};
    return device;
  }
}});
"""


def check(browser, origin, width, output):
    context = browser.new_context(viewport={'width': width, 'height': 910})
    page = context.new_page()
    page.set_default_timeout(7000)
    errors = []
    page.on('pageerror', lambda error: errors.append(str(error)))
    page.route('**/*', lambda route: route.continue_() if route.request.url.startswith(origin+'/') else route.abort())
    url = origin + '/RustSimHub/configurator/'
    if width == 320:
        page.add_init_script("Object.defineProperty(navigator,'bluetooth',{value:undefined})")
    else:
        page.add_init_script(CHOOSER)
    page.goto(url)
    if width == 320:
        page.locator('#state').filter(has_text='未提供网页蓝牙').wait_for()
        assert page.is_disabled('#connect') and page.is_disabled('#binding-key')
    else:
        page.wait_for_selector('#binding:enabled')
        page.fill('#pin', 'a'*65)
        page.fill('#binding-realm', REALM)
        assert page.is_disabled('#binding-key') and page.is_disabled('#connect')
        page.fill('#pin', 'a'*64)
        page.locator('#binding-state').filter(has_text='尚未登记').wait_for()
        assert page.is_disabled('#connect') and not page.evaluate('selections.length')
        page.click('#registration summary')
        page.click('#binding-key')
        page.locator('#binding-state').filter(has_text='批准此恢复公钥').wait_for()
        assert page.is_disabled('#connect')
        page.fill('#binding-grant', GRANT)
        page.fill('#binding-generation', '0')
        assert page.is_disabled('#binding-save')
        page.fill('#binding-generation', '1')
        page.click('#binding-save')
        page.wait_for_selector('#binding-state[data-ok=true]')
        assert not page.is_disabled('#connect') and not page.evaluate('selections.length')
        assert page.evaluate("""async realm=>{
          const b=await import('./src/security/recovery-binding.js');
          const key=await b.loadSigningKey('a'.repeat(64),realm,2);
          return !key.extractable && key.type==='private' && key.usages.join(',')==='sign';
        }""", REALM)
        page.click('#connect')
        page.locator('#state').filter(has_text='未选择设备').wait_for()
        assert page.evaluate('selections') == [{'gesture': True, 'options': {
            'filters':[{'services':['002c85a2-c6d6-411c-b266-9e99fb4cdd0a']}]}}]
        assert not page.is_disabled('#connect') and page.is_disabled('#begin')
        page.fill('#pin','b'*64)
        assert not page.input_value('#binding-public') and page.is_disabled('#connect')
        page.fill('#pin','a'*64)
        page.wait_for_selector('#binding-state[data-ok=true]')
        assert len(page.input_value('#binding-public'))==64
        # Remove the saved reference as another tab could do while this page stays open.
        page.evaluate("""async realm=>{
          window.selectFake=true;
          const b=await import('./src/security/recovery-binding.js');
          await b.forgetBinding('a'.repeat(64),realm,2);
        }""", REALM)
        page.click('#connect')
        page.locator('#state').filter(has_text='未提前登记').wait_for()
        assert page.is_disabled('#connect') and page.is_disabled('#begin')
        assert page.evaluate('selections.length===2 && opens===0')
    assert not errors, errors
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.screenshot(path=str(output / f'candidate-{width}.png'),full_page=True)
    context.close()
    print('PASS assembled recovery', width)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--browser', default='/usr/bin/chromium')
    parser.add_argument('--wasm', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args=parser.parse_args()
    args.output.mkdir(parents=True,exist_ok=True)
    with TemporaryDirectory() as tmp:
        Handler.artifact=Path(tmp)/'site'
        Handler.allowed=set(assemble(Handler.artifact,recovery_wasm=args.wasm.resolve())['files'])
        with ThreadingHTTPServer(('127.0.0.1',0),Handler) as server:
            thread=Thread(target=server.serve_forever,daemon=True)
            thread.start()
            try:
                with sync_playwright() as pw:
                    browser=pw.chromium.launch(executable_path=args.browser,headless=True)
                    try:
                        for width in (1440,390,320):
                            check(browser,f'http://127.0.0.1:{server.server_port}',width,args.output)
                    finally:
                        browser.close()
            finally:
                server.shutdown()
                thread.join(timeout=5)


if __name__=='__main__':
    main()
