import { chromium } from 'playwright-core';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const base = process.env.LINEAGEFS_URL || 'http://127.0.0.1:47820';
const edge = process.env.LINEAGEFS_EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const here = path.dirname(fileURLToPath(import.meta.url));
const axePath = path.resolve(here, '../node_modules/axe-core/axe.min.js');
const axeSource = fs.readFileSync(axePath, 'utf8');

const browser = await chromium.launch({
  executablePath: fs.existsSync(edge) ? edge : undefined,
  headless: true,
  args: ['--enable-unsafe-webgpu', '--ignore-gpu-blocklist', '--enable-features=Vulkan'],
});
const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, bypassCSP: true });
if (process.env.LINEAGEFS_FORCE_CANVAS2D === '1') {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'gpu', { value: undefined, configurable: true });
  });
}
const cdp = await page.context().newCDPSession(page);
await page.goto(base + '/', { waitUntil: 'networkidle', timeout: 30000 });
await page.waitForFunction(() => window.__lineagefs && window.__lineagefs.files.size > 0, null, { timeout: 60000, polling: 250 });
await page.waitForTimeout(1200);

async function audit(label) {
  await page.addScriptTag({ content: axeSource });
  const result = await page.evaluate(async () => {
    const r = await window.axe.run(document, {
      runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] },
    });
    return {
      violations: r.violations.map((v) => ({
        id: v.id,
        impact: v.impact,
        help: v.help,
        nodes: v.nodes.slice(0, 5).map((n) => ({ target: n.target, summary: n.failureSummary })),
      })),
      passes: r.passes.length,
      incomplete: r.incomplete.length,
    };
  });
  console.log(`\n== ${label} ==`);
  console.log(`passes=${result.passes} incomplete=${result.incomplete} violations=${result.violations.length}`);
  for (const v of result.violations) {
    console.log(`- [${v.impact}] ${v.id}: ${v.help}`);
    for (const n of v.nodes) console.log(`    ${JSON.stringify(n.target)} ${String(n.summary || '').replace(/\n/g, ' ').slice(0, 140)}`);
  }
  return result;
}

async function axSnapshot() {
  const { nodes } = await cdp.send('Accessibility.getFullAXTree');
  return nodes
    .filter((n) => !n.ignored && n.name?.value)
    .map((n) => ({ role: n.role?.value || '', name: n.name.value }));
}

const axFailures = [];
function assertAx(label, nodes, checks) {
  for (const check of checks) {
    const ok = nodes.some((n) => check.role === n.role && n.name.includes(check.name));
    console.log(`AX ${label} ${check.role} "${check.name}": ${ok ? 'OK' : 'MISSING'}`);
    if (!ok) axFailures.push(`${label}:${check.role}:${check.name}`);
  }
}

const results = {};
results.initial = await audit('initial page');
const initialAx = await axSnapshot();
assertAx('initial', initialAx, [
  { role: 'image', name: 'LineageFS' },
  { role: 'textbox', name: '搜索' },
  { role: 'button', name: '归档历史' },
  { role: 'button', name: '快捷键' },
  { role: 'button', name: '索引目录' },
  { role: 'button', name: '整理建议' },
]);
await page.click('#btn-help');
await page.waitForTimeout(150);
results.shortcutHelp = await audit('shortcut help dialog');
await page.keyboard.press('Escape');
await page.click('#btn-roots');
await page.waitForSelector('#roots-dialog:not(.hidden)', { timeout: 10000 });
results.rootsDialog = await audit('roots dialog');
const rootsAx = await axSnapshot();
assertAx('roots-dialog', rootsAx, [
  { role: 'dialog', name: '索引目录' },
  { role: 'textbox', name: '文件夹绝对路径' },
  { role: 'button', name: '添加目录' },
]);
await page.keyboard.press('Escape');
await page.click('#btn-organize');
await page.waitForFunction(() => {
  const body = document.querySelector('#organize-body');
  return body && body.innerText.length > 0 && !body.innerText.includes('正在分析');
}, null, { timeout: 15000, polling: 150 });
results.organizeDialog = await audit('organize suggestions dialog');
const organizeAx = await axSnapshot();
assertAx('organize-dialog', organizeAx, [{ role: 'dialog', name: '整理建议' }]);
await page.keyboard.press('Escape');
await page.click('#btn-import');
await page.waitForTimeout(150);
results.importDialog = await audit('import dialog');
await page.keyboard.press('Escape');
await page.click('#btn-archive-history');
await page.waitForTimeout(300);
results.archiveDialog = await audit('archive history dialog');
await page.keyboard.press('Escape');

await page.evaluate(async () => {
  const app = window.__lineagefs;
  const stack = [...app.stacks.values()].find((s) => s.member_file_ids.length >= 2);
  if (!stack) return;
  const oldId = stack.member_file_ids.find((id) => id !== stack.head_file_id);
  if (oldId != null) await app.selectFile(oldId);
});
await page.waitForSelector('[data-action="archive"]', { timeout: 30000 });
await page.locator('[data-action="archive"]').first().click();
await page.waitForFunction(() => document.querySelectorAll('.archive-preview-move').length > 0, null, { timeout: 30000, polling: 250 });
results.archivePreview = await audit('archive preview dialog');
const previewAx = await axSnapshot();
assertAx('archive-preview', previewAx, [
  { role: 'dialog', name: '确认归档旧版本' },
  { role: 'button', name: '确认归档' },
]);
await page.keyboard.press('Escape');

await page.emulateMedia({ reducedMotion: 'reduce' });
const reducedMotion = await page.evaluate(async () => {
  const cam = window.__lineagefs.camera;
  const sx = cam.x;
  const sy = cam.y;
  const sz = cam.zoom;
  const tx = sx + 180;
  const ty = sy + 120;
  const tz = Math.min(8, Math.max(0.015, sz + 0.2));
  cam.animateTo(tx, ty, tz, 420);
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const style = getComputedStyle(document.querySelector('#btn-help'));
  return {
    media: matchMedia('(prefers-reduced-motion: reduce)').matches,
    instant: Math.abs(cam.x - tx) < 1e-6 && Math.abs(cam.y - ty) < 1e-6 && Math.abs(cam.zoom - tz) < 1e-6 && cam.animating === false,
    transition: style.transitionDuration,
  };
});
const motionOk = reducedMotion.media && reducedMotion.instant && parseFloat(reducedMotion.transition) < 0.01;
console.log(`REDUCED_MOTION ${motionOk ? 'OK' : 'FAIL'} ${JSON.stringify(reducedMotion)}`);
const motionFailures = motionOk ? [] : [`reduced-motion:${JSON.stringify(reducedMotion)}`];
results.reducedMotion = await audit('reduced motion');

await browser.close();
const total = Object.values(results).reduce((a, r) => a + r.violations.length, 0);
console.log(`\nTOTAL_VIOLATIONS=${total}`);
console.log(`AX_TREE_FAILURES=${axFailures.length}${axFailures.length ? ' ' + axFailures.join('; ') : ''}`);
console.log(`MOTION_FAILURES=${motionFailures.length}${motionFailures.length ? ' ' + motionFailures.join('; ') : ''}`);
process.exit(process.env.LINEAGEFS_A11Y_STRICT === '1' && (total > 0 || axFailures.length > 0 || motionFailures.length > 0) ? 1 : 0);
