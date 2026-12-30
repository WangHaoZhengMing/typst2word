import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { after, before, test } from 'node:test';
import { chromium } from 'playwright-core';
import { createServer } from 'vite';
import JSZip from 'jszip';

let server;
let browser;

before(async () => {
  server = await createServer({ server: { host: '127.0.0.1', port: 0 }, logLevel: 'error' });
  await server.listen();
  browser = await chromium.launch({ channel: 'chrome', headless: true });
});

after(async () => {
  await browser?.close();
  await server?.close();
});

async function studio(t, fake = false) {
  const page = await browser.newPage({ locale: 'zh-CN' });
  t.after(() => page.close());
  page.setDefaultTimeout(15000);
  if (fake) {
    await page.addInitScript(() => {
      window.Worker = class {
        constructor() { window.engine = this; }
        terminate() {}
        send(data) { this.onmessage?.({ data }); }
        postMessage({ action, id }) {
          if (action === 'boot') {
            this.send({ type: 'booted' });
            this.send({ id, ok: true, result: {} });
          } else {
            this.finish = () => this.send({ id, ok: true, result: {
              docxBuffer: new ArrayBuffer(8), elapsedMs: 1, report: { unsupported_elements: [] },
            } });
            if (!window.hold) this.finish();
          }
        }
      };
    });
  }
  await page.goto(server.resolvedUrls.local[0]);
  await page.getByRole('tab', { name: '粘贴代码' }).click();
  const source = page.locator('.paste-textarea');
  const convert = page.locator('.primary-btn');
  const download = page.locator('.download-btn');
  await source.fill('#outline()\n= Section\n#block(stroke: 1pt)[Original text]');
  return { page, source, convert, download };
}

test('real WASM export, input edits, and failed recompilation cannot offer an old file', async (t) => {
  const { page, source, convert, download } = await studio(t);
  await convert.click({ timeout: 60000 });
  await download.waitFor();
  assert.match(await page.locator('.result-card').innerText(), /Word 表格/);
  const saved = page.waitForEvent('download');
  await download.click();
  const zip = await JSZip.loadAsync(await readFile(await (await saved).path()));
  const body = await zip.file('word/document.xml').async('string');
  assert.match(body, / TOC /);
  assert.match(body, /Original text/);
  await source.fill('#let invalid = (');
  await download.waitFor({ state: 'detached' });
  await convert.click();
  await page.getByRole('alert').waitFor();
  assert.equal(await download.count(), 0);
  assert.ok(await convert.isEnabled());
  await source.fill('Corrected text');
  await page.getByRole('alert').waitFor({ state: 'detached' });
  assert.equal(await download.count(), 0);
  await convert.click();
  await download.waitFor();
});

test('switching the entry point and replacing a file invalidate uploaded results', async (t) => {
  const { page, convert, download } = await studio(t, true);
  await page.getByRole('tab', { name: '上传文件' }).click();
  const input = page.locator('input[type=file][accept*=".typ"]');
  const file = (name, text) => ({ name, mimeType: 'text/plain', buffer: Buffer.from(text) });
  await input.setInputFiles([file('main.typ', 'First'), file('other.typ', 'Second')]);
  await convert.click();
  await download.waitFor();
  assert.equal(await page.locator('.result-name').innerText(), 'main.docx');
  await page.getByRole('button', { name: '设为入口' }).click();
  await download.waitFor({ state: 'detached' });
  await convert.click();
  await download.waitFor();
  assert.equal(await page.locator('.result-name').innerText(), 'other.docx');
  await input.setInputFiles(file('other.typ', 'Replaced'));
  await download.waitFor({ state: 'detached' });
});

test('changes during export and changes to name, mode, fonts and inputs invalidate results', async (t) => {
  const { page, source, convert, download } = await studio(t, true);
  await page.evaluate(() => { window.hold = true; });
  await convert.click();
  await source.fill('New text');
  await page.evaluate(() => { window.hold = false; window.engine.finish(); });
  await page.locator('.primary-btn:enabled').waitFor();
  assert.equal(await download.count(), 0);
  for (const change of [
    () => page.locator('#paste-filename').fill('revision.typ'),
    () => page.getByRole('radio', { name: '不嵌入' }).click(),
    async () => {
      await page.locator('.advanced-toggle').click();
      await page.getByPlaceholder('key', { exact: true }).fill('mode');
      await page.getByPlaceholder('value', { exact: true }).press('Enter');
    },
    () => page.getByRole('tab', { name: '上传文件' }).click(),
  ]) {
    await convert.click();
    await download.waitFor();
    await change();
    await download.waitFor({ state: 'detached' });
  }
});

test('worker crash releases the conversion and restart keeps the source', async (t) => {
  const { page, source, convert, download } = await studio(t, true);
  await page.evaluate(() => { window.hold = true; });
  await convert.click();
  await page.evaluate(() => { window.hold = false; window.engine.onerror({ message: 'test crash' }); });
  await page.getByRole('button', { name: '重启引擎' }).click();
  assert.match(await source.inputValue(), /Original text/);
  await convert.click();
  await download.waitFor();
});

test('both worker error events reject every pending call and all later calls', async (t) => {
  const { page } = await studio(t, true);
  const results = await page.evaluate(async () => {
    const { TypstWordWorkerClient } = await import('/src/lib/worker-client.ts');
    window.hold = true;
    const statuses = [];
    for (const type of ['onerror', 'onmessageerror']) {
      const client = new TypstWordWorkerClient();
      const calls = [client.exportDocx(), client.inspectIr()];
      window.engine[type]({ message: 'test failure' });
      calls.push(client.exportDocx());
      const result = await Promise.race([
        Promise.allSettled(calls),
        new Promise((resolve) => setTimeout(() => resolve([]), 1500)),
      ]);
      statuses.push(...result.map((r) => r.status));
      client.destroy();
    }
    return statuses;
  });
  assert.deepEqual(results, Array(6).fill('rejected'));
});

test('language switching keeps input and export, remembers the choice and handles regional tags', async (t) => {
  const { page, source, convert, download } = await studio(t, true);
  const select = page.locator('select.language');
  const original = await source.inputValue();
  await convert.click();
  await download.waitFor();
  const titles = new Set();
  await page.setViewportSize({ width: 375, height: 800 });
  for (const lang of ['zh-CN', 'en', 'de', 'ja', 'es', 'ko', 'zh-TW', 'fr']) {
    await select.selectOption(lang);
    assert.equal(await page.locator('html').getAttribute('lang'), lang);
    titles.add(await page.locator('h1').innerText());
    assert.equal(await source.inputValue(), original);
    assert.ok(await download.isVisible());
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), lang);
  }
  assert.equal(titles.size, 8);
  await page.reload();
  assert.equal(await select.inputValue(), 'fr');
  await page.goto(server.resolvedUrls.local[0] + '?lang=zh-HK');
  assert.equal(await select.inputValue(), 'zh-TW');
  await page.goto(server.resolvedUrls.local[0] + '?lang=jp');
  assert.equal(await select.inputValue(), 'ja');
});
