import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';

const base = process.env.LINEAGEFS_URL || 'http://127.0.0.1:47820';
const edge = process.env.LINEAGEFS_EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const shots = process.env.LINEAGEFS_E2E_SHOTS || '';
const minFps = Number(process.env.LINEAGEFS_MIN_FPS || 20);
const results = [];
const fail = (name, detail) => { results.push({ name, ok: false, detail }); console.error(`FAIL ${name}: ${detail}`); };
const pass = (name, detail = '') => { results.push({ name, ok: true, detail }); console.log(`PASS ${name}${detail ? ' ' + detail : ''}`); };
const assert = (name, cond, detail = '') => { if (cond) pass(name, detail); else fail(name, detail); };
const domClick = async (selector, index = 0) => {
  await page.locator(selector).nth(index).evaluate((el) => el.click());
};

const browser = await chromium.launch({
  executablePath: fs.existsSync(edge) ? edge : undefined,
  headless: true,
  args: ['--enable-unsafe-webgpu', '--ignore-gpu-blocklist', '--enable-features=Vulkan'],
});
const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
if (process.env.LINEAGEFS_FORCE_CANVAS2D === '1') {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'gpu', { value: undefined, configurable: true });
  });
}
const pageErrors = [];
const consoleErrors = [];
page.on('pageerror', (e) => pageErrors.push(e.message));
page.on('console', (msg) => { if (msg.type() === 'error') consoleErrors.push(msg.text()); });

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
assert('fps', state.fps > minFps, `${state.fps.toFixed(1)}fps`);
assert('vram-cap', state.vram <= 384 * 1024 * 1024, `${(state.vram / 1024 / 1024).toFixed(0)}MB`);
const versionCheck = await page.evaluate(async () => {
  const app = window.__lineagefs;
  const before = { ...app.versionInfo };
  const badge = document.querySelector('#status-version');
  await app.checkVersion();
  const after = { ...app.versionInfo };
  return {
    ui: before.ui,
    daemon: before.daemon,
    compatible: before.compatible,
    afterCompatible: after.compatible,
    badge: badge?.textContent || '',
    title: badge?.getAttribute('title') || '',
  };
});
assert('version-check', versionCheck.ui.length > 0 && versionCheck.ui === versionCheck.daemon && versionCheck.compatible && versionCheck.afterCompatible && versionCheck.badge === `v${versionCheck.ui}`, JSON.stringify(versionCheck));

const rootsApi = await page.evaluate(async () => {
  const r = await fetch('/api/roots');
  const j = await r.json();
  return { ok: r.ok, roots: j.roots?.length || 0, demo: !!j.demo_root, canPick: !!j.can_pick };
});
assert('roots-api', rootsApi.ok && rootsApi.roots >= 1 && rootsApi.demo, JSON.stringify(rootsApi));

const trigramApi = await page.evaluate(async () => {
  const r = await fetch('/api/search?q=tometry&limit=3');
  const j = await r.json();
  return { ok: r.ok, engine: j.engine, total: j.total };
});
assert('search-trigram-api', trigramApi.ok && trigramApi.engine === 'fts5-trigram' && trigramApi.total >= 1, JSON.stringify(trigramApi));

await domClick('#btn-roots');
await page.waitForFunction(() => !document.querySelector('#roots-dialog')?.classList.contains('hidden'), null, { timeout: 10000, polling: 100 });
const rootsDialog = await page.evaluate(() => ({
  visible: !document.querySelector('#roots-dialog')?.classList.contains('hidden'),
  title: document.querySelector('#roots-title')?.textContent || '',
  rows: document.querySelectorAll('.roots-row').length,
  input: !!document.querySelector('#root-path-input'),
  canClose: !!document.querySelector('#roots-dialog [data-roots-close]'),
}));
assert('roots-dialog', rootsDialog.visible && rootsDialog.title.includes('索引目录') && rootsDialog.rows >= 1 && rootsDialog.input && rootsDialog.canClose, JSON.stringify(rootsDialog));
await domClick('#roots-dialog [data-roots-close]');
await page.waitForFunction(() => document.querySelector('#roots-dialog')?.classList.contains('hidden'), null, { timeout: 10000, polling: 100 });

await domClick('#btn-organize');
await page.waitForFunction(() => {
  const host = document.querySelector('#organize-dialog');
  const body = document.querySelector('#organize-body');
  return host && !host.classList.contains('hidden') && body && body.innerText.length > 0 && !body.innerText.includes('正在分析');
}, null, { timeout: 15000, polling: 100 });
const organizeDialog = await page.evaluate(() => ({
  visible: !document.querySelector('#organize-dialog')?.classList.contains('hidden'),
  sections: document.querySelectorAll('.organize-section').length,
  cards: document.querySelectorAll('.organize-card').length,
  text: document.querySelector('#organize-body')?.innerText.slice(0, 120) || '',
}));
assert('organize-dialog', organizeDialog.visible && organizeDialog.sections >= 1 && organizeDialog.cards >= 1, JSON.stringify(organizeDialog));
await domClick('#organize-dialog [data-organize-close]');
await page.waitForFunction(() => document.querySelector('#organize-dialog')?.classList.contains('hidden'), null, { timeout: 10000, polling: 100 });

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
  await domClick('.search-item');
  await page.waitForTimeout(450);
  const selected = await page.evaluate(() => window.__lineagefs.selectedId);
  assert('search-select', selected != null, `selected=${selected}`);
}

await page.keyboard.press('/');
await page.waitForTimeout(120);
assert('search-slash-focus', await page.evaluate(() => document.activeElement?.id === 'search-input'));
await page.fill('#search-input', 'budget');
await page.waitForTimeout(300);
const searchUi = await page.evaluate(() => ({
  filters: document.querySelectorAll('.search-filter').length,
  mark: document.querySelectorAll('.search-name mark').length,
  count: document.querySelector('.search-count')?.textContent || '',
  items: document.querySelectorAll('.search-item').length,
}));
assert('search-filters', searchUi.filters === 7 && searchUi.mark > 0 && searchUi.count.includes('匹配'), JSON.stringify(searchUi));
await domClick('[data-search-filter="table"]');
await page.waitForFunction(() => document.querySelector('[data-search-filter="table"]')?.classList.contains('active') && document.querySelectorAll('.search-item').length > 0, null, { timeout: 15000, polling: 100 });
assert('search-filter-table', (await page.locator('.search-item').count()) > 0);
await domClick('[data-search-filter="code"]');
await page.waitForFunction(() => document.querySelector('[data-search-filter="code"]')?.classList.contains('active') && !!document.querySelector('.search-empty'), null, { timeout: 15000, polling: 100 });
const emptyText = await page.evaluate(() => document.querySelector('.search-empty')?.textContent || '');
assert('search-filter-empty', (await page.locator('.search-item').count()) === 0 && emptyText.includes('没有匹配'), emptyText);
await domClick('[data-search-filter="all"]');
await page.waitForFunction(() => document.querySelector('[data-search-filter="all"]')?.classList.contains('active') && document.querySelectorAll('.search-item').length > 0, null, { timeout: 15000, polling: 100 });
await page.keyboard.press('ArrowDown');
await page.waitForFunction(() => !!document.querySelector('.search-item.active'), null, { timeout: 10000, polling: 100 });
const activeIdx = await page.evaluate(() => [...document.querySelectorAll('.search-item')].findIndex((el) => el.classList.contains('active')));
assert('search-keyboard-active', activeIdx === 0, `active=${activeIdx}`);
await page.keyboard.press('Enter');
await page.waitForFunction(() => window.__lineagefs.selectedId != null && document.querySelector('#search-results')?.classList.contains('hidden'), null, { timeout: 10000, polling: 100 });
assert('search-keyboard-enter', await page.evaluate(() => window.__lineagefs.selectedId != null && document.querySelector('#search-results')?.classList.contains('hidden')));

const searchApi = await page.evaluate(async () => {
  const r = await fetch('/api/search?q=photometry&limit=5');
  const j = await r.json();
  return { ok: r.ok, engine: j.engine, total: j.total, hits: j.hits?.length || 0, snippet: j.hits?.[0]?.snippet || '' };
});
assert('search-api-fts', searchApi.ok && searchApi.engine === 'fts5-unicode61' && searchApi.total >= 1 && searchApi.hits >= 1 && searchApi.snippet.toLowerCase().includes('photometry'), JSON.stringify(searchApi));

await page.fill('#search-input', 'photometry');
await page.waitForFunction(
  () => document.querySelectorAll('.search-item').length > 0 && [...document.querySelectorAll('.search-snippet')].some((el) => (el.textContent || '').toLowerCase().includes('photometry')),
  null,
  { timeout: 15000, polling: 100 },
);
const contentSearch = await page.evaluate(() => ({
  items: document.querySelectorAll('.search-item').length,
  snippet: [...document.querySelectorAll('.search-snippet')].map((el) => el.textContent || '').find((t) => t.toLowerCase().includes('photometry')) || '',
  count: document.querySelector('.search-count')?.textContent || '',
}));
assert('search-content-fts', contentSearch.items > 0 && contentSearch.snippet.toLowerCase().includes('photometry') && contentSearch.count.includes('FTS5'), JSON.stringify(contentSearch));
await page.fill('#search-input', '');
await page.evaluate(() => document.querySelector('#search-input')?.blur());
await page.waitForTimeout(150);

await page.keyboard.press('Shift+/');
await page.waitForTimeout(220);
const help = await page.evaluate(() => ({
  visible: !document.querySelector('#shortcut-help')?.classList.contains('hidden'),
  rows: document.querySelectorAll('.shortcut-list > div').length,
}));
assert('shortcut-help', help.visible && help.rows >= 10, JSON.stringify(help));
if (shots) await page.screenshot({ path: path.join(shots, 'e2e-shortcut-help.png') });
await page.keyboard.press('Escape');
await page.waitForTimeout(120);
assert('shortcut-help-close', await page.evaluate(() => document.querySelector('#shortcut-help')?.classList.contains('hidden')));
await domClick('#btn-help');
await page.waitForTimeout(150);
assert('shortcut-help-button', await page.evaluate(() => !document.querySelector('#shortcut-help')?.classList.contains('hidden')));
await domClick('[data-help-close]');

await page.evaluate(() => window.__lineagefs.fitAll());
await page.waitForFunction(() => !window.__lineagefs.camera.animating, null, { timeout: 10000, polling: 100 }).catch(() => {});
await page.waitForTimeout(400);
const card = await page.evaluate(() => {
  const app = window.__lineagefs;
  const f = [...app.files.values()].find((f) => f.kind === 'pdf') || [...app.files.values()][0];
  const rec = app.store.get(f.id);
  const [sx, sy] = app.camera.worldToScreen(rec.x + rec.w / 2, rec.y + rec.h / 2);
  return { sx, sy };
});
await page.mouse.click(card.sx, card.sy, { button: 'right' });
await page.waitForFunction(() => !document.querySelector('#context-menu')?.classList.contains('hidden'), null, { timeout: 5000, polling: 100 }).catch(() => {});
await page.waitForTimeout(200);
const ctx = await page.evaluate(() => ({
  visible: !document.querySelector('#context-menu')?.classList.contains('hidden'),
  items: document.querySelectorAll('#context-menu .ctx-item').length,
}));
assert('context-menu', ctx.visible && ctx.items >= 5, `${ctx.items} items`);
await page.keyboard.press('Escape');

await domClick('.island-item');
await page.waitForTimeout(500);
const islandInfo = await page.evaluate(() => document.querySelector('#inspector-body')?.innerText || '');
assert('island-focus', islandInfo.includes('项目岛屿') || islandInfo.length > 20, islandInfo.slice(0, 30).replace(/\n/g, ' '));

const topology = await page.evaluate(async () => (await fetch('/api/export/topology')).json());
assert('export-topology', topology.format === 'lineagefs-topology/v1' && topology.nodes.length > 0, `${topology.nodes.length} nodes / ${topology.edges.length} edges`);
await domClick('#btn-import');
await page.waitForTimeout(180);
assert('import-dialog-open', await page.evaluate(() => !document.querySelector('#import-dialog')?.classList.contains('hidden')));
await page.setInputFiles('#import-file', { name: 'topology.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(topology)) });
await page.waitForTimeout(300);
const importPreview = await page.evaluate(() => ({
  grid: document.querySelectorAll('.import-grid > div').length,
  text: document.querySelector('.import-grid')?.innerText.replace(/\n/g, ' ') || '',
  confirm: !!document.querySelector('#import-confirm'),
  warning: document.querySelector('.import-warning')?.textContent || '',
}));
assert('import-preview', importPreview.grid === 6 && importPreview.confirm && importPreview.text.includes(String(topology.nodes.length)) && importPreview.warning.includes('不会移动'), importPreview.text.slice(0, 60));
if (shots) await page.screenshot({ path: path.join(shots, 'e2e-import-preview.png') });
await domClick('#import-dialog [data-import-close]', 1);
await page.waitForTimeout(150);
assert('import-cancel', await page.evaluate(() => document.querySelector('#import-dialog')?.classList.contains('hidden')));

await domClick('#btn-import');
await page.setInputFiles('#import-file', { name: 'bad.json', mimeType: 'application/json', buffer: Buffer.from('{bad') });
await page.waitForTimeout(250);
const importBad = await page.evaluate(() => ({
  error: document.querySelector('.import-error')?.textContent || '',
  confirm: !!document.querySelector('#import-confirm'),
}));
assert('import-invalid-json', importBad.error.includes('JSON 解析失败') && !importBad.confirm, importBad.error);
await domClick('#import-dialog [data-import-close]', 1);
await page.waitForTimeout(120);

const archivePreviewTarget = await page.evaluate(async () => {
  const app = window.__lineagefs;
  const stack = [...app.stacks.values()].find((s) => s.member_file_ids.length >= 2);
  if (!stack) return null;
  const oldId = stack.member_file_ids.find((id) => id !== stack.head_file_id);
  if (oldId == null) return null;
  await app.selectFile(oldId);
  return { oldId, stackId: stack.id };
});
if (archivePreviewTarget) {
  await page.waitForSelector('[data-action="archive"]', { timeout: 30000 });
  const archiveTrigger = page.locator('[data-action="archive"]').first();
  await archiveTrigger.focus();
  await archiveTrigger.evaluate((el) => el.click());
  await page.waitForFunction(
    () => !document.querySelector('#archive-preview')?.classList.contains('hidden') && document.querySelectorAll('.archive-preview-move').length > 0,
    null,
    { timeout: 30000, polling: 100 },
  );
  const archivePreview = await page.evaluate(() => {
    const host = document.querySelector('#archive-preview');
    const body = document.querySelector('#archive-preview-body');
    const inside = (el) => !!el && !!host && host.contains(el);
    const initialFocus = inside(document.activeElement);
    const tabEvent = (shiftKey = false) => new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true });
    document.activeElement?.dispatchEvent(tabEvent(true));
    const wrappedBack = inside(document.activeElement);
    document.activeElement?.dispatchEvent(tabEvent(false));
    const wrappedForward = inside(document.activeElement);
    let trapped = initialFocus && wrappedBack && wrappedForward;
    for (let i = 0; i < 8; i++) {
      document.activeElement?.dispatchEvent(tabEvent(false));
      if (!inside(document.activeElement)) trapped = false;
    }
    return {
      visible: !host?.classList.contains('hidden'),
      moves: document.querySelectorAll('.archive-preview-move').length,
      confirm: !!document.querySelector('[data-archive-preview-confirm]'),
      text: host?.innerText || '',
      role: host?.getAttribute('role') || '',
      modal: host?.getAttribute('aria-modal') || '',
      live: body?.getAttribute('aria-live') || '',
      initialFocus,
      trapped,
    };
  });
  assert('archive-preview', archivePreview.visible && archivePreview.moves >= 1 && archivePreview.confirm && archivePreview.text.includes('确认归档') && archivePreview.text.includes('.lineage_archive'), `${archivePreview.moves} moves`);
  assert('archive-preview-a11y', archivePreview.role === 'dialog' && archivePreview.modal === 'true' && archivePreview.live === 'polite' && archivePreview.initialFocus && archivePreview.trapped, JSON.stringify({ role: archivePreview.role, modal: archivePreview.modal, live: archivePreview.live, initialFocus: archivePreview.initialFocus, trapped: archivePreview.trapped }));
  await page.keyboard.press('Escape');
  await page.waitForTimeout(150);
  assert('archive-preview-cancel', await page.evaluate(() => document.querySelector('#archive-preview')?.classList.contains('hidden')));
  assert('archive-preview-focus-restore', await page.evaluate(() => document.activeElement?.getAttribute('data-action') === 'archive'));
  await page.waitForSelector('[data-action="archive"]', { timeout: 30000 });
  await archiveTrigger.focus();
  await archiveTrigger.evaluate((el) => el.click());
  await page.waitForFunction(
    () => {
      const b = document.querySelector('[data-archive-preview-confirm]');
      return b && !b.disabled;
    },
    null,
    { timeout: 30000, polling: 100 },
  );
  await page.evaluate(() => document.querySelector('[data-archive-preview-confirm]')?.focus());
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => document.querySelector('#archive-preview')?.classList.contains('hidden'), null, { timeout: 30000, polling: 100 });
  await page.waitForFunction(async () => {
    const h = await (await fetch('/api/archive/history')).json();
    return h.transactions.some((t) => t.status === 'committed');
  }, null, { timeout: 30000, polling: 250 });
  await page.waitForTimeout(500);
  assert('archive-preview-confirm', true, `stack ${archivePreviewTarget.stackId}`);
} else {
  pass('archive-preview', 'no stack');
  pass('archive-preview-a11y', 'no stack');
  pass('archive-preview-cancel', 'no stack');
  pass('archive-preview-focus-restore', 'no stack');
  pass('archive-preview-confirm', 'no stack');
}
const seededArchive = await page.evaluate(async () => {
  const h = await (await fetch('/api/archive/history')).json();
  if (h.transactions.some((t) => t.status === 'committed')) return { seeded: false };
  const stack = [...window.__lineagefs.stacks.values()].find((s) => s.member_file_ids.length >= 2);
  if (!stack) return { seeded: false };
  const health = await (await fetch('/api/health')).json();
  const r = await fetch('/api/archive', { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-LineageFS-Token': health.ws_token }, body: JSON.stringify({ stack_id: stack.id }) });
  return { seeded: r.ok, stackId: stack.id, status: r.status };
});
if (seededArchive.seeded) await page.waitForTimeout(1600);

await domClick('#btn-archive-history');
await page.waitForFunction(() => document.querySelectorAll('.archive-tx').length > 0, null, { timeout: 15000, polling: 100 });
const archive = await page.evaluate(() => ({
  visible: !document.querySelector('#archive-history')?.classList.contains('hidden'),
  panel: !!document.querySelector('.archive-panel'),
  filters: document.querySelectorAll('.archive-filter').length,
  count: document.querySelector('#archive-count')?.textContent || '',
  live: document.querySelector('#archive-count')?.getAttribute('aria-live') || '',
  text: document.querySelector('#archive-history')?.innerText.slice(0, 80) || '',
}));
assert('archive-history', archive.visible && archive.panel && archive.live === 'polite', archive.text.replace(/\n/g, ' '));
assert('archive-filters', archive.filters === 3 && archive.count.includes('条事务'), `${archive.filters} filters / ${archive.count}`);
const auditApi = await page.evaluate(async () => {
  const audit = await (await fetch('/api/archive/audit')).json();
  const exp = await (await fetch('/api/archive/export?format=json')).json();
  const md = await (await fetch('/api/archive/export?format=markdown')).text();
  return { ok: audit.ok, committed: audit.committed, format: exp.format, tx: exp.transactions?.length || 0, md: md.includes('LineageFS 归档审计报告') };
});
assert('archive-audit-api', auditApi.ok === true && auditApi.format === 'lineagefs-archive-audit/v1' && auditApi.tx >= 1 && auditApi.md, JSON.stringify(auditApi));
const auditUi = await page.evaluate(() => ({
  json: !!document.querySelector('[data-archive-export="json"]'),
  md: !!document.querySelector('[data-archive-export="markdown"]'),
  count: document.querySelector('#archive-count')?.textContent || '',
}));
assert('archive-audit-ui', auditUi.json && auditUi.md && auditUi.count.includes('审计'), JSON.stringify(auditUi));
if (await page.locator('[data-archive-detail]').count()) {
  await domClick('[data-archive-detail]');
  await page.waitForFunction(() => !!document.querySelector('.archive-detail'), null, { timeout: 15000, polling: 100 });
  const detail = await page.evaluate(() => ({
    detail: !!document.querySelector('.archive-detail'),
    moves: document.querySelectorAll('.archive-detail-move').length,
    grid: document.querySelectorAll('.archive-detail-grid > div').length,
    summary: !!document.querySelector('[data-copy-summary]'),
    audit: (document.querySelector('.archive-detail')?.innerText || '').includes('审计状态'),
  }));
  assert('archive-detail', detail.detail && detail.moves >= 1 && detail.grid >= 6 && detail.summary && detail.audit, JSON.stringify(detail));
  await domClick('[data-archive-detail]');
  await page.waitForFunction(() => !document.querySelector('.archive-detail'), null, { timeout: 15000, polling: 100 });
  assert('archive-detail-toggle', (await page.locator('.archive-detail').count()) === 0);
} else {
  pass('archive-detail', 'no transactions');
}

if (await page.locator('[data-restore]').count()) {
  await domClick('[data-restore]');
  await page.waitForFunction(() => document.querySelectorAll('.restore-preview-move').length > 0, null, { timeout: 30000, polling: 100 });
  const confirm = await page.evaluate(() => ({
    visible: !!document.querySelector('.archive-confirm'),
    confirmBtn: !!document.querySelector('[data-restore-confirm]'),
    moves: document.querySelectorAll('.restore-preview-move').length,
    text: document.querySelector('.archive-confirm')?.innerText || '',
  }));
  assert('archive-restore-confirm', confirm.visible && confirm.confirmBtn && confirm.text.includes('确认还原'), confirm.text.slice(0, 40).replace(/\n/g, ' '));
  assert('archive-restore-preview', confirm.moves >= 1 && confirm.text.includes('移回原路径'), `${confirm.moves} moves`);
  await domClick('[data-restore-cancel]');
  await page.waitForFunction(() => !document.querySelector('.archive-confirm'), null, { timeout: 15000, polling: 100 });
  assert('archive-restore-cancel', (await page.locator('.archive-confirm').count()) === 0);
  await domClick('[data-restore]');
  await page.waitForFunction(
    () => {
      const b = document.querySelector('[data-restore-confirm]');
      return b && !b.disabled;
    },
    null,
    { timeout: 30000, polling: 100 },
  );
  await domClick('[data-restore-confirm]');
  await page.waitForFunction(async () => {
    const h = await (await fetch('/api/archive/history')).json();
    return h.transactions.some((t) => t.status === 'restored');
  }, null, { timeout: 30000, polling: 250 });
  await page.waitForTimeout(800);
  const restored = await page.evaluate(async () => {
    const h = await (await fetch('/api/archive/history')).json();
    return {
      restored: h.transactions.some((t) => t.status === 'restored'),
      panel: !!document.querySelector('.archive-panel'),
      files: window.__lineagefs.files.size,
      restoreBtns: document.querySelectorAll('[data-restore]').length,
    };
  });
  assert('archive-restore-execute', restored.restored && restored.panel && restored.files === state.files, JSON.stringify(restored));
} else {
  pass('archive-restore-confirm', 'no committed transaction');
}

await domClick('[data-archive-filter="restored"]');
await page.waitForFunction(() => (document.querySelector('.archive-filter.active')?.textContent || '').includes('已还原'), null, { timeout: 15000, polling: 100 });
const restoredFilter = await page.evaluate(() => ({
  active: document.querySelector('.archive-filter.active')?.textContent || '',
  empty: document.querySelector('.archive-empty')?.textContent || '',
  cards: document.querySelectorAll('.archive-tx').length,
}));
assert('archive-filter-restored', restoredFilter.active.includes('已还原'), JSON.stringify(restoredFilter));
await domClick('[data-archive-filter="all"]');
await page.waitForFunction(() => (document.querySelector('.archive-filter.active')?.textContent || '').includes('全部'), null, { timeout: 15000, polling: 100 });
assert('archive-filter-all', await page.evaluate(() => (document.querySelector('.archive-filter.active')?.textContent || '').includes('全部')));
await page.keyboard.press('Escape');
await page.waitForTimeout(120);
assert('archive-escape-close', await page.evaluate(() => document.querySelector('#archive-history')?.classList.contains('hidden')));

const a11y = await page.evaluate(() => ({
  canvas: document.querySelector('#gpu-canvas')?.getAttribute('aria-label') || '',
  search: document.querySelector('#search-input')?.getAttribute('aria-label') || '',
  importLabel: document.querySelector('#import-dialog')?.getAttribute('aria-labelledby') || '',
  importTitle: !!document.querySelector('#import-title'),
  helpLabel: document.querySelector('#shortcut-help')?.getAttribute('aria-labelledby') || '',
  helpTitle: !!document.querySelector('#shortcut-title'),
  toasts: document.querySelector('#toasts')?.getAttribute('aria-live') || '',
  minimap: document.querySelector('#minimap')?.getAttribute('aria-label') || '',
  quicklookRole: document.querySelector('#quicklook')?.getAttribute('role') || '',
  searchLive: document.querySelector('#search-results')?.getAttribute('aria-live') || '',
}));
assert('a11y-landmarks', a11y.canvas.length > 0 && a11y.search.length > 0 && a11y.importLabel === 'import-title' && a11y.importTitle && a11y.helpLabel === 'shortcut-title' && a11y.helpTitle && a11y.toasts === 'polite' && a11y.minimap.length > 0 && a11y.quicklookRole === 'dialog' && a11y.searchLive === 'polite', JSON.stringify(a11y));

await page.focus('#btn-help');
await page.click('#btn-help');
await page.waitForTimeout(120);
const helpFocus = await page.evaluate(() => {
  const host = document.querySelector('#shortcut-help');
  const inside = (el) => !!el && !!host && host.contains(el);
  const initial = inside(document.activeElement);
  let trapped = true;
  for (let i = 0; i < 14; i++) {
    const ev = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    document.activeElement?.dispatchEvent(ev);
    if (!inside(document.activeElement)) trapped = false;
  }
  return { initial, trapped };
});
assert('a11y-help-focus-trap', helpFocus.initial && helpFocus.trapped, JSON.stringify(helpFocus));
await page.keyboard.press('Escape');
await page.waitForTimeout(120);
assert('a11y-help-focus-restore', await page.evaluate(() => document.activeElement?.id === 'btn-help'));

await page.focus('#btn-import');
await page.click('#btn-import');
await page.waitForTimeout(150);
const importFocus = await page.evaluate(() => {
  const host = document.querySelector('#import-dialog');
  const inside = (el) => !!el && !!host && host.contains(el);
  const initial = inside(document.activeElement);
  let trapped = true;
  for (let i = 0; i < 12; i++) {
    const ev = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    document.activeElement?.dispatchEvent(ev);
    if (!inside(document.activeElement)) trapped = false;
  }
  return { initial, trapped };
});
assert('a11y-import-focus-trap', importFocus.initial && importFocus.trapped, JSON.stringify(importFocus));
await page.keyboard.press('Escape');
await page.waitForTimeout(120);
assert('a11y-import-focus-restore', await page.evaluate(() => document.activeElement?.id === 'btn-import'));

await page.focus('#btn-archive-history');
await page.click('#btn-archive-history');
await page.waitForTimeout(250);
const archiveFocus = await page.evaluate(() => {
  const host = document.querySelector('#archive-history');
  const inside = (el) => !!el && !!host && host.contains(el);
  const initial = inside(document.activeElement);
  let trapped = true;
  for (let i = 0; i < 12; i++) {
    const ev = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    document.activeElement?.dispatchEvent(ev);
    if (!inside(document.activeElement)) trapped = false;
  }
  return { initial, trapped };
});
assert('a11y-archive-focus-trap', archiveFocus.initial && archiveFocus.trapped, JSON.stringify(archiveFocus));
await page.keyboard.press('Escape');
await page.waitForTimeout(120);
assert('a11y-archive-focus-restore', await page.evaluate(() => document.activeElement?.id === 'btn-archive-history'));

const culling = await page.evaluate(async () => {
  const app = window.__lineagefs;
  if (app.renderer.backend !== 'webgpu') return { skipped: true };
  const cam = app.camera;
  const sx = cam.x;
  const sy = cam.y;
  const sz = cam.zoom;
  const f = [...app.files.values()][0];
  const tx = f.pos_x + 48;
  const ty = f.pos_y + 36;
  cam.x = tx;
  cam.y = ty;
  cam.zoom = 2.5;
  cam.targetX = tx;
  cam.targetY = ty;
  cam.targetZoom = 2.5;
  cam.animating = false;
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const visible = app.renderer.visibleCount;
  const total = app.renderer.instanceCount;
  const culled = app.renderer.culledDraw;
  cam.x = sx;
  cam.y = sy;
  cam.zoom = sz;
  cam.targetX = sx;
  cam.targetY = sy;
  cam.targetZoom = sz;
  cam.animating = false;
  return { skipped: false, visible, total, culled };
});
assert('webgpu-culling', culling.skipped || (culling.culled && culling.visible > 0 && culling.visible < culling.total), JSON.stringify(culling));

await page.emulateMedia({ reducedMotion: 'reduce' });
const reducedMotion = await page.evaluate(async () => {
  const cam = window.__lineagefs.camera;
  const sx = cam.x;
  const sy = cam.y;
  const sz = cam.zoom;
  const tx = sx + 240;
  const ty = sy + 160;
  const tz = Math.min(8, Math.max(0.015, sz + 0.25));
  cam.animateTo(tx, ty, tz, 420);
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const style = getComputedStyle(document.querySelector('#btn-help'));
  return {
    media: matchMedia('(prefers-reduced-motion: reduce)').matches,
    instant: Math.abs(cam.x - tx) < 1e-6 && Math.abs(cam.y - ty) < 1e-6 && Math.abs(cam.zoom - tz) < 1e-6 && cam.animating === false,
    transition: style.transitionDuration,
  };
});
assert('prefers-reduced-motion', reducedMotion.media && reducedMotion.instant && parseFloat(reducedMotion.transition) < 0.01, JSON.stringify(reducedMotion));

assert('no-csp-errors', !consoleErrors.some((t) => t.includes('Content Security Policy')), consoleErrors.filter((t) => t.includes('Content Security Policy')).slice(0, 2).join('; '));
assert('no-page-errors', pageErrors.length === 0, pageErrors.slice(0, 2).join('; '));
await browser.close();
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ base, passed: results.length - failed.length, failed: failed.length, state }, null, 2));
process.exit(failed.length ? 1 : 0);
