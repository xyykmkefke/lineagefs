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
await page.goto(base + '/', { waitUntil: 'networkidle', timeout: 30000 });
await page.waitForFunction(() => window.__lineagefs && window.__lineagefs.files.size > 0, null, { timeout: 30000 });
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

const results = {};
results.initial = await audit('initial page');
await page.click('#btn-help');
await page.waitForTimeout(150);
results.shortcutHelp = await audit('shortcut help dialog');
await page.keyboard.press('Escape');
await page.click('#btn-import');
await page.waitForTimeout(150);
results.importDialog = await audit('import dialog');
await page.keyboard.press('Escape');
await page.click('#btn-archive-history');
await page.waitForTimeout(300);
results.archiveDialog = await audit('archive history dialog');
await page.keyboard.press('Escape');

await browser.close();
const total = Object.values(results).reduce((a, r) => a + r.violations.length, 0);
console.log(`\nTOTAL_VIOLATIONS=${total}`);
process.exit(process.env.LINEAGEFS_A11Y_STRICT === '1' && total > 0 ? 1 : 0);
