import { chromium } from 'playwright-core';
import fs from 'node:fs';

const base = process.env.LINEAGEFS_URL || 'http://127.0.0.1:47820';
const count = Number(process.env.LINEAGEFS_SYNTHETIC || 500000);
const edge = process.env.LINEAGEFS_EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';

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
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
await page.goto(base + '/', { waitUntil: 'networkidle', timeout: 30000 });
await page.waitForFunction(() => window.__lineagefs && window.__lineagefs.files.size > 0, null, { timeout: 30000 });
await page.waitForTimeout(800);

const inject = await page.evaluate((count) => {
  const app = window.__lineagefs;
  const t0 = performance.now();
  const data = new Float32Array(count * 12);
  const u32 = new Uint32Array(data.buffer);
  const cols = 1000;
  const cw = 110;
  const ch = 90;
  for (let i = 0; i < count; i++) {
    const f = i * 12;
    const col = i % cols;
    const row = Math.floor(i / cols);
    data[f] = col * cw;
    data[f + 1] = row * ch;
    data[f + 2] = 96;
    data[f + 3] = 72;
    data[f + 4] = 0.01;
    data[f + 5] = 0.01;
    data[f + 6] = 0.05;
    data[f + 7] = 0.05;
    u32[f + 8] = 0;
    u32[f + 9] = 0;
    u32[f + 10] = (i + 1) >>> 0;
    u32[f + 11] = 0;
  }
  app.renderer.setInstances(data, count);
  window.__benchData = data;
  return {
    injectMs: performance.now() - t0,
    count,
    backend: app.renderer.backend,
    bufferBytes: count * 48,
  };
}, count);

async function sampleCamera(label, x, y, zoom) {
  await page.evaluate(({ x, y, zoom }) => {
    const cam = window.__lineagefs.camera;
    cam.x = x;
    cam.y = y;
    cam.zoom = zoom;
    cam.targetX = x;
    cam.targetY = y;
    cam.targetZoom = zoom;
    cam.animating = false;
  }, { x, y, zoom });
  await page.waitForTimeout(1400);
  const samples = [];
  for (let i = 0; i < 6; i++) {
    await page.waitForTimeout(550);
    samples.push(await page.evaluate(() => window.__lineagefs.fps));
  }
  const avg = samples.reduce((a, b) => a + b, 0) / samples.length;
  const min = Math.min(...samples);
  const max = Math.max(...samples);
  const stats = await page.evaluate(() => ({
    fps: window.__lineagefs.fps,
    vram: window.__lineagefs.renderer.stats.vramBytes,
    backend: window.__lineagefs.renderer.backend,
  }));
  return { label, x, y, zoom, fpsAvg: Number(avg.toFixed(1)), fpsMin: Number(min.toFixed(1)), fpsMax: Number(max.toFixed(1)), ...stats };
}

const worldW = 999 * 110 + 96;
const worldH = (Math.ceil(count / 1000) - 1) * 90 + 72;
const cx = worldW / 2;
const cy = worldH / 2;
const fitZoom = Math.max(0.015, Math.min((1440 - 160) / worldW, (900 - 160) / worldH));
const fit = await sampleCamera('fit-all', cx, cy, fitZoom);
const mid = await sampleCamera('mid-zoom', cx, cy, 0.08);
const focused = await sampleCamera('focused', cx, cy, 1.0);
const minZoom = await sampleCamera('min-zoom', cx, cy, 0.015);

await browser.close();
console.log(JSON.stringify({ base, count, inject, fit, mid, focused, minZoom, errors: errors.slice(0, 3) }, null, 2));
process.exit(errors.length ? 1 : 0);
