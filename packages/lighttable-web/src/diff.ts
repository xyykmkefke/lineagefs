import { getQuickLook, thumbnailUrl } from './api';
import type { FileMeta, QuickLookData } from './types';

const WIPE_WGSL = /* wgsl */ `
struct Wipe {
  value: f32,
  pad0: f32,
  pad1: f32,
  pad2: f32,
};
@group(0) @binding(0) var<uniform> wipe: Wipe;
@group(0) @binding(1) var texA: texture_2d<f32>;
@group(0) @binding(2) var texB: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;

struct VSOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};
@vertex fn vs(@builtin(vertex_index) vi: u32) -> VSOut {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VSOut;
  o.pos = vec4<f32>(p[vi], 0.0, 1.0);
  o.uv = vec2<f32>((p[vi].x + 1.0) * 0.5, (1.0 - p[vi].y) * 0.5);
  return o;
}
@fragment fn fs(in: VSOut) -> @location(0) vec4<f32> {
  let a = textureSample(texA, samp, in.uv);
  let b = textureSample(texB, samp, in.uv);
  let w = wipe.value;
  var col = mix(a.rgb, b.rgb, step(w, in.uv.x));
  let line = 1.0 - smoothstep(0.0, 0.007, abs(in.uv.x - w));
  col = mix(col, vec3<f32>(1.0, 0.82, 0.45), line);
  let edge = 1.0 - smoothstep(0.0, 0.02, abs(in.uv.x - w));
  col += vec3<f32>(0.25, 0.18, 0.05) * edge;
  return vec4<f32>(col, 1.0);
}
`;

export class WipeDiffView {
  private canvas: HTMLCanvasElement;
  private fallback: HTMLElement;
  private device: GPUDevice | null = null;
  private context: GPUCanvasContext | null = null;
  private pipeline: GPURenderPipeline | null = null;
  private bindGroup: GPUBindGroup | null = null;
  private uniformBuffer: GPUBuffer | null = null;
  private value = 0.35;
  private ready = false;
  private fallbackUrls: [string, string] = ['', ''];
  gpuActive = false;

  constructor(canvas: HTMLCanvasElement, fallback: HTMLElement) {
    this.canvas = canvas;
    this.fallback = fallback;
  }

  async load(a: HTMLCanvasElement, b: HTMLCanvasElement, fallbackA: string, fallbackB: string): Promise<void> {
    this.fallbackUrls = [fallbackA, fallbackB];
    try {
      if (!navigator.gpu) throw new Error('no webgpu');
      const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
      if (!adapter) throw new Error('no adapter');
      const device = await adapter.requestDevice();
      this.device = device;
      const ctx = this.canvas.getContext('webgpu') as GPUCanvasContext;
      this.context = ctx;
      const format = navigator.gpu.getPreferredCanvasFormat();
      ctx.configure({ device, format, alphaMode: 'opaque' });
      const texA = this.makeTexture(device, a);
      const texB = this.makeTexture(device, b);
      this.uniformBuffer = device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
      const sampler = device.createSampler({ magFilter: 'linear', minFilter: 'linear' });
      const module = device.createShaderModule({ code: WIPE_WGSL });
      const layout = device.createBindGroupLayout({
        entries: [
          { binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
          { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
          { binding: 2, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
          { binding: 3, visibility: GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } },
        ],
      });
      this.pipeline = device.createRenderPipeline({
        layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }),
        vertex: { module, entryPoint: 'vs' },
        fragment: { module, entryPoint: 'fs', targets: [{ format }] },
        primitive: { topology: 'triangle-list' },
      });
      this.bindGroup = device.createBindGroup({
        layout,
        entries: [
          { binding: 0, resource: { buffer: this.uniformBuffer } },
          { binding: 1, resource: texA.createView() },
          { binding: 2, resource: texB.createView() },
          { binding: 3, resource: sampler },
        ],
      });
      this.ready = true;
      this.gpuActive = true;
      this.render();
    } catch (err) {
      console.warn('[diff] WebGPU wipe unavailable, using CSS fallback', err);
      this.gpuActive = false;
      this.renderFallback();
    }
  }

  private makeTexture(device: GPUDevice, source: HTMLCanvasElement): GPUTexture {
    const tex = device.createTexture({
      size: [source.width, source.height, 1],
      format: 'rgba8unorm',
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
    });
    device.queue.copyExternalImageToTexture({ source }, { texture: tex }, [source.width, source.height]);
    return tex;
  }

  setValue(v: number): void {
    this.value = Math.min(1, Math.max(0, v));
    if (this.ready) this.render();
    else this.renderFallback();
  }

  private render(): void {
    if (!this.device || !this.context || !this.pipeline || !this.bindGroup || !this.uniformBuffer) return;
    this.device.queue.writeBuffer(this.uniformBuffer, 0, new Float32Array([this.value, 0, 0, 0]));
    const encoder = this.device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: 0.02, g: 0.03, b: 0.06, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    pass.setPipeline(this.pipeline);
    pass.setBindGroup(0, this.bindGroup);
    pass.draw(3);
    pass.end();
    this.device.queue.submit([encoder.finish()]);
  }

  private renderFallback(): void {
    const [a, b] = this.fallbackUrls;
    this.fallback.innerHTML = `
      <div class="wipe-fallback">
        <img src="${a}" alt="version A" />
        <div class="wipe-fallback-b" style="clip-path: inset(0 0 0 ${(this.value * 100).toFixed(1)}%)"><img src="${b}" alt="version B" /></div>
        <div class="wipe-fallback-line" style="left:${(this.value * 100).toFixed(1)}%"></div>
      </div>`;
  }

  destroy(): void {
    this.ready = false;
    this.device?.destroy();
    this.device = null;
  }
}

export function textToCanvas(text: string, title: string, accent = '#f59e0b'): HTMLCanvasElement {
  const canvas = document.createElement('canvas');
  canvas.width = 512;
  canvas.height = 512;
  const ctx = canvas.getContext('2d')!;
  const bg = ctx.createLinearGradient(0, 0, 512, 512);
  bg.addColorStop(0, '#0b1424');
  bg.addColorStop(1, '#111c30');
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, 512, 512);
  ctx.fillStyle = accent;
  ctx.fillRect(0, 0, 512, 4);
  ctx.fillStyle = 'rgba(255,255,255,0.94)';
  ctx.font = '700 24px ui-monospace, SFMono-Regular, Menlo, monospace';
  ctx.fillText(title.slice(0, 34), 24, 48);
  ctx.fillStyle = 'rgba(148,163,184,0.92)';
  ctx.font = '17px ui-monospace, SFMono-Regular, Menlo, monospace';
  const lines = wrapText(ctx, text || '(empty)', 464);
  let y = 88;
  for (const line of lines) {
    if (y > 492) break;
    ctx.fillText(line, 24, y);
    y += 26;
  }
  return canvas;
}

function wrapText(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string[] {
  const out: string[] = [];
  for (const raw of text.split(/\r?\n/)) {
    if (raw.length === 0) {
      out.push('');
      continue;
    }
    let line = '';
    for (const ch of raw) {
      if (ctx.measureText(line + ch).width > maxWidth && line.length > 0) {
        out.push(line);
        line = ch;
      } else {
        line += ch;
      }
    }
    if (line) out.push(line);
    if (out.length > 200) break;
  }
  return out;
}

export async function quickLookToCanvas(data: QuickLookData, file: FileMeta): Promise<HTMLCanvasElement> {
  if (file.kind === 'image') {
    try {
      const img = await loadImage(thumbnailUrl(file.id, 512));
      const canvas = document.createElement('canvas');
      canvas.width = 512;
      canvas.height = 512;
      const ctx = canvas.getContext('2d')!;
      ctx.fillStyle = '#0b1424';
      ctx.fillRect(0, 0, 512, 512);
      const scale = Math.min(512 / img.width, 512 / img.height);
      const w = img.width * scale;
      const h = img.height * scale;
      ctx.drawImage(img, (512 - w) / 2, (512 - h) / 2, w, h);
      return canvas;
    } catch {
      // fall through to text rendering
    }
  }
  let text = data.text ?? '';
  if (data.pages && data.pages.length > 0) text = data.pages.join('\n\n');
  if (data.rows && data.rows.length > 0) text = data.rows.map((r) => r.join('  |  ')).join('\n');
  if (!text) text = data.message ?? `[${file.kind}] ${file.file_name}\n${file.size_bytes} bytes`;
  return textToCanvas(text, file.file_name, file.kind === 'pdf' ? '#f87171' : '#f59e0b');
}

function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error(`image load failed: ${url}`));
    img.src = url;
  });
}

export async function buildDiffPair(a: FileMeta, b: FileMeta): Promise<{
  canvasA: HTMLCanvasElement;
  canvasB: HTMLCanvasElement;
  textA: string;
  textB: string;
  fallbackA: string;
  fallbackB: string;
}> {
  const [qa, qb] = await Promise.all([getQuickLook(a.id), getQuickLook(b.id)]);
  const [canvasA, canvasB] = await Promise.all([quickLookToCanvas(qa, a), quickLookToCanvas(qb, b)]);
  const textA = qa.text ?? qa.pages?.join('\n\n') ?? qa.rows?.map((r) => r.join(' | ')).join('\n') ?? qa.message ?? '';
  const textB = qb.text ?? qb.pages?.join('\n\n') ?? qb.rows?.map((r) => r.join(' | ')).join('\n') ?? qb.message ?? '';
  return {
    canvasA,
    canvasB,
    textA,
    textB,
    fallbackA: canvasA.toDataURL('image/png'),
    fallbackB: canvasB.toDataURL('image/png'),
  };
}

export interface DiffLine {
  kind: 'same' | 'add' | 'del';
  text: string;
}

export function lineDiff(a: string, b: string, maxLines = 400): DiffLine[] {
  const al = a.split(/\r?\n/).slice(0, maxLines);
  const bl = b.split(/\r?\n/).slice(0, maxLines);
  const n = al.length;
  const m = bl.length;
  if (n * m > 120000) {
    const out: DiffLine[] = [];
    const max = Math.max(n, m);
    for (let i = 0; i < max; i++) {
      if (al[i] === bl[i]) out.push({ kind: 'same', text: al[i] ?? '' });
      else {
        if (al[i] !== undefined) out.push({ kind: 'del', text: al[i] });
        if (bl[i] !== undefined) out.push({ kind: 'add', text: bl[i] });
      }
    }
    return out;
  }
  const dp: Uint16Array[] = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i][j] = al[i] === bl[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (al[i] === bl[j]) {
      out.push({ kind: 'same', text: al[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      out.push({ kind: 'del', text: al[i] });
      i++;
    } else {
      out.push({ kind: 'add', text: bl[j] });
      j++;
    }
  }
  while (i < n) out.push({ kind: 'del', text: al[i++] });
  while (j < m) out.push({ kind: 'add', text: bl[j++] });
  return out;
}
