import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const base = process.env.LINEAGEFS_URL || 'http://127.0.0.1:47820';
const edge = process.env.LINEAGEFS_EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const shots = process.env.LINEAGEFS_E2E_SHOTS || '';
const results = [];
const fail = (name, detail) => { results.push({ name, ok: false, detail }); console.error(`FAIL ${name}: ${detail}`); };
const pass = (name, detail = '') => { results.push({ name, ok: true, detail }); console.log(`PASS ${name}${detail ? ' ' + detail : ''}`); };
const assert = (name, cond, detail = '') => { if (cond) pass(name, detail); else fail(name, detail); };

const browser = await chromium.launch({
  executablePath: fs.existsSync(edge) ? edge : undefined,
  headless: true,
  args: ['--enable-unsafe-webgpu', '--ignore-gpu-blocklist', '--enable-features=Vulkan'],
});
const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
const pageErrors = [];
page.on('pageerror', (e) => pageErrors.push(e.message));

await page.goto(base + '/', { waitUntil: 'networkidle', timeout: 30000 });
await page.waitForFunction(() => window.__lineagefs && window.__lineagefs.files.size > 0, null, { timeout: 30000 });
await page.waitForTimeout(1500);

const state = await page.evaluate(() => ({
  files: window.__lineagefs.files.size,
  islands: window.__lineagefs.islands.size,
  stacks: window.__lineagefs.stacks.size,
  edges: window.__lineagefs.edgeCount,
  backend: window.__lineagefs.renderer.backend,
  fps: window.__lineagefs.fps,
  vram: window.__lineagefs.renderer.stats.vramBytes,
  topStats: document.querySelector('#top-stats')?.innerText.replace(/\n/g, ' | ') || '',
}));
assert('load-files', state.files > 0, `${state.files} files`);
assert('load-islands', state.islands > 0, `${state.islands} islands`);
assert('load-stacks', state.stacks > 0, `${state.stacks} stacks`);
assert('renderer', state.backend === 'webgpu' || state.backend === 'canvas2d', `${state.backend} ${state.fps.toFixed(1)}fps vram=${state.vram}`);
assert('fps', state.fps > 20, `${state.fps.toFixed(1)}fps`);
assert('vram-cap', state.vram <= 384 * 1024 * 1024, `${(state.vram / 1024 / 1024).toFixed(0)}MB`);

for (const kind of ['pdf', 'image', 'code', 'text', 'spreadsheet', 'presentation', 'document']) {
  const id = await page.evaluate((kind) => [...window.__lineagefs.files.values()].find((f) => f.kind === kind)?.id, kind);
  if (!id) { pass(`quicklook-${kind}`, 'no sample'); continue; }
  await page.evaluate((id) => window.__lineagefs.openQuickLook(id), id);
  await page.waitForTimeout(550);
  const info = await page.evaluate(() => ({
    title: document.querySelector('.ql-title-text h2')?.textContent || '',
    hasPdf: !!document.querySelector('.pdf-page'),
    hasImg: !!document.querySelector('.image-stage img'),
    hasTable: !!document.querySelector('.table-scroll table'),
    hasCode: !!document.querySelector('.code-view'),
    hasMd: !!document.querySelector('.markdown-view'),
    text: document.querySelector('#ql-body')?.innerText.slice(0, 80) || '',
  }));
  const ok = kind === 'pdf' ? info.hasPdf : kind === 'image' ? info.hasImg : kind === 'spreadsheet' ? info.hasTable : kind === 'code' ? info.hasCode : kind === 'text' ? info.hasMd || info.text.length > 0 : info.text.length > 0;
  assert(`quicklook-${kind}`, ok, info.title.slice(0, 40));
  if (shots) await page.screenshot({ path: path.join(shots, `e2e-quicklook-${kind}.png`) });
  await page.keyboard.press('Escape');
  await page.waitForTimeout(200);
}

await page.fill('#search-input', 'budget');
await page.waitForTimeout(350);
const searchCount = await page.locator('.search-item').count();
assert('search-results', searchCount > 0, `${searchCount} results`);
if (searchCount > 0) {
  await page.locator('.search-item').first().click();
  await page.waitForTimeout(450);
  const selected = await page.evaluate(() => window.__lineagefs.selectedId);
  assert('search-select', selected != null, `selected=${selected}`);
}

await page.evaluate(() => window.__lineagefs.fitAll());
await page.waitForTimeout(500);
const card = await page.evaluate(() => {
  const app = window.__lineagefs;
  const f = [...app.files.values()].find((f) => f.kind === 'pdf') || [...app.files.values()][0];
  const rec = app.store.get(f.id);
  const [sx, sy] = app.camera.worldToScreen(rec.x + rec.w / 2, rec.y + rec.h / 2);
  return { sx, sy };
});
await page.mouse.click(card.sx, card.sy, { button: 'right' });
await page.waitForTimeout(250);
const ctx = await page.evaluate(() => ({
  visible: !document.querySelector('#context-menu')?.classList.contains('hidden'),
  items: document.querySelectorAll('#context-menu .ctx-item').length,
}));
assert('context-menu', ctx.visible && ctx.items >= 5, `${ctx.items} items`);
await page.keyboard.press('Escape');

await page.locator('.island-item').first().click();
await page.waitForTimeout(500);
const islandInfo = await page.evaluate(() => document.querySelector('#inspector-body')?.innerText || '');
assert('island-focus', islandInfo.includes('项目岛屿') || islandInfo.length > 20, islandInfo.slice(0, 30).replace(/\n/g, ' '));

await page.click('#btn-archive-history');
await page.waitForTimeout(500);
const archive = await page.evaluate(() => ({
  visible: !document.querySelector('#archive-history')?.classList.contains('hidden'),
  panel: !!document.querySelector('.archive-panel'),
  text: document.querySelector('#archive-history')?.innerText.slice(0, 80) || '',
}));
assert('archive-history', archive.visible && archive.panel, archive.text.replace(/\n/g, ' '));
await page.keyboard.press('Escape');

assert('no-page-errors', pageErrors.length === 0, pageErrors.slice(0, 2).join('; '));
await browser.close();
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ base, passed: results.length - failed.length, failed: failed.length, state }, null, 2));
process.exit(failed.length ? 1 : 0);
