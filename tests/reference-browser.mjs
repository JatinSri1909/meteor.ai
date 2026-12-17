// Optional release-mode browser integration test. Uses a fresh local server.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createServer } from 'node:net';

test('reference workspace loads a turnaround, compares, accepts and undoes', {
  skip: !process.env.METEOR_REFERENCE_SHEET, timeout: 115000,
}, async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_ENTRY
    ? pathToFileURL(resolve(process.env.PLAYWRIGHT_ENTRY)) : 'playwright');
  const listener = createServer().listen(0,'127.0.0.1');
  await once(listener,'listening');
  const { port } = listener.address();
  listener.close();
  const server = spawn(process.env.METEOR_BIN || 'target/release/meteor',['serve','--port', String(port)], {windowsHide:true});
  let browser;
  try {
    await once(server.stdout,'data');
    browser = await chromium.launch({channel:'chrome',args:['--use-angle=swiftshader','--enable-unsafe-swiftshader']});
    const page = await browser.newPage({viewport:{width:1360,height:850}});
    const errors = [];
    page.on('pageerror',error=>errors.push(error.message));
    if (process.env.THREE_ROOT) {
      await page.route('https://unpkg.com/three@0.170.0/**',route=>{
        const file=new URL(route.request().url()).pathname.split('/').slice(2).join('/');
        return route.fulfill({path:resolve(process.env.THREE_ROOT,file),contentType:'application/javascript',headers:{'Access-Control-Allow-Origin':'*'}});
      });
    }
    await page.goto('http://127.0.0.1:'+port,{waitUntil:'domcontentloaded'});
    const action = name=>page.locator('#reference-workspace [data-action="'+name+'"]');
    await page.click('#reference-open');
    const file = page.waitForEvent('filechooser');
    await action('sheet').click();
    await (await file).setFiles(process.env.METEOR_REFERENCE_SHEET);
    await page.waitForSelector('#ref-list button:nth-child(3)');
    await page.locator('#ref-list button').first().click();
    await page.waitForFunction(()=>document.querySelector('#ref-reference').naturalWidth>0 && document.querySelector('#ref-list button').getAttribute('aria-pressed')==='true');
    await page.selectOption('#ref-brush','-1');
    await page.locator('#ref-mask').click({position:{x:10,y:10}});
    await action('update').click();
    await page.waitForSelector('#ref-mask',{state:'hidden'});
    await page.fill('#ref-feature','nose');
    await action('mark-feature').click();
    await page.locator('#ref-mask').click({position:{x:131,y:52}});
    await action('update').click();
    await page.waitForSelector('#ref-mask',{state:'hidden'});
    assert.match(await page.textContent('#ref-feature-list'),/nose/);
    await page.check('#ref-round');
    await page.check('#ref-estimate');
    await action('build').click();
    await page.waitForFunction(()=>document.querySelector('#ref-report').textContent.includes('ready') || document.querySelector('#ref-message').textContent.length>0, null, {timeout:60000});
    assert.equal(await page.textContent('#ref-message'),'');
    await page.waitForFunction(()=>document.querySelector('#ref-overlay').naturalWidth>0);
    console.log(await page.textContent('#ref-report'));
    assert.match(await page.textContent('#ref-report'),/Silhouette overlap 9\d/);
    const originalMap=await page.locator('#ref-error').getAttribute('src');
    await page.selectOption('#ref-difference','color_error');
    await page.waitForFunction(original=>document.querySelector('#ref-error').src!==original,originalMap);
    await page.screenshot({path:'target/reference-workspace.png'});
    await action('accept').click();
    await page.waitForSelector('#reference-workspace',{state:'hidden'});
    await page.waitForFunction(()=>document.body.innerText.includes('Reconstruction'));
    await page.waitForTimeout(1500);
    await page.screenshot({path:'target/reference-live.png'});
    const undo=await page.request.post('http://127.0.0.1:'+port+'/api/tool',{data:{name:'undo',arguments:{}}});
    assert.ok((await undo.json()).ok);
    assert.deepEqual(errors,[]);
  } finally {
    await browser?.close();
    server.kill();
  }
});
