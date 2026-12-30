import type { AtlasManager } from './atlas';
import type { Camera } from './camera';

export interface RendererStats {
  backend: 'webgpu' | 'canvas2d';
  fps: number;
  frameMs: number;
  vramBytes: number;
  adapter: string;
}

export interface Renderer {
  readonly backend: 'webgpu' | 'canvas2d';
  readonly stats: RendererStats;
  init(canvas: HTMLCanvasElement): Promise<void>;
  setAtlas(atlas: AtlasManager): void;
  resize(w: number, h: number, dpr: number): void;
  setInstances(data: Float32Array, count: number): void;
  setOverlay(vertices: Float32Array, count: number): void;
  render(camera: Camera, timeMs: number): void;
  destroy(): void;
}

const CAMERA_WGSL = /* wgsl */ `
struct Camera {
  center: vec2<f32>,
  zoom: f32,
  pad0: f32,
  viewport: vec2<f32>,
  time: f32,
  pad1: f32,
};
@group(0) @binding(0) var<uniform> cam: Camera;
`;

const BG_WGSL = /* wgsl */ `
${CAMERA_WGSL}
struct VSOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
};
@vertex fn vs(@builtin(vertex_index) vi: u32) -> VSOut {
  var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
  var o: VSOut;
  o.pos = vec4<f32>(p[vi], 0.0, 1.0);
  o.ndc = p[vi];
  return o;
}
@fragment fn fs(in: VSOut) -> @location(0) vec4<f32> {
  let screen = (in.ndc * 0.5 + 0.5) * cam.viewport;
  let world = (screen - cam.viewport * 0.5) / cam.zoom + cam.center;
  let spacing = 180.0;
  let g = abs(fract(world / spacing - vec2<f32>(0.5)) - vec2<f32>(0.5)) / fwidth(world / spacing);
  let line = 1.0 - min(min(g.x, g.y), 1.0);
  let d = length((in.ndc - vec2<f32>(0.0, -0.1)) * vec2<f32>(1.0, 1.2));
  let glow = exp(-d * 2.2);
  var col = mix(vec3<f32>(0.018, 0.028, 0.052), vec3<f32>(0.046, 0.086, 0.148), glow);
  col += vec3<f32>(0.35, 0.55, 0.85) * line * 0.055;
  let vig = smoothstep(1.35, 0.25, length(in.ndc));
  col *= mix(0.70, 1.0, vig);
  return vec4<f32>(col, 1.0);
}
`;

const CARD_WGSL = /* wgsl */ `
${CAMERA_WGSL}
@group(1) @binding(0) var atlasTex: texture_2d<f32>;
@group(1) @binding(1) var atlasSampler: sampler;

struct VSIn {
  @location(0) pos: vec2<f32>,
  @location(1) size: vec2<f32>,
  @location(2) uv_rect: vec4<f32>,
  @location(3) stack_depth: u32,
  @location(4) highlight: u32,
  @location(5) file_lo: u32,
  @location(6) file_hi: u32,
};
struct VSOut {
  @builtin(position) clip: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) local: vec2<f32>,
  @location(2) size: vec2<f32>,
  @location(3) @interpolate(flat) highlight: u32,
  @location(4) @interpolate(flat) stack_depth: u32,
};
@vertex fn vs(in: VSIn, @builtin(vertex_index) vi: u32) -> VSOut {
  var corners = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0)
  );
  let c = corners[vi];
  let world = in.pos + c * in.size;
  let ndc = vec2<f32>(
    (world.x - cam.center.x) * cam.zoom / (cam.viewport.x * 0.5),
    -(world.y - cam.center.y) * cam.zoom / (cam.viewport.y * 0.5)
  );
  var o: VSOut;
  o.clip = vec4<f32>(ndc, 0.0, 1.0);
  o.uv = mix(in.uv_rect.xy, in.uv_rect.zw, c);
  o.local = c;
  o.size = in.size;
  o.highlight = in.highlight;
  o.stack_depth = in.stack_depth;
  return o;
}
@fragment fn fs(in: VSOut) -> @location(0) vec4<f32> {
  let tex = textureSample(atlasTex, atlasSampler, in.uv);
  let p = abs(in.local - vec2<f32>(0.5)) * in.size;
  let r = 9.0;
  let q = p - (in.size * 0.5 - vec2<f32>(r));
  let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
  let aa = 1.0 - smoothstep(-1.0, 1.0, d);
  var col = tex.rgb;
  let edge = smoothstep(-4.0, -1.2, d) - smoothstep(-1.2, 0.0, d);
  var border = vec3<f32>(1.0, 1.0, 1.0);
  var border_alpha = 0.14;
  var tint = vec3<f32>(0.0);
  var tint_amt = 0.0;
  if (in.highlight == 1u) {
    border = vec3<f32>(1.0, 0.82, 0.45); border_alpha = 0.95;
    tint = vec3<f32>(1.0, 0.75, 0.35); tint_amt = 0.12;
  } else if (in.highlight == 2u) {
    border = vec3<f32>(0.96, 0.62, 0.04); border_alpha = 0.95;
    tint = vec3<f32>(0.96, 0.62, 0.04); tint_amt = 0.18;
  } else if (in.highlight == 3u) {
    border = vec3<f32>(0.02, 0.71, 0.83); border_alpha = 0.95;
    tint = vec3<f32>(0.02, 0.71, 0.83); tint_amt = 0.18;
  } else if (in.highlight == 4u) {
    border = vec3<f32>(0.93, 0.29, 0.6); border_alpha = 0.95;
    tint = vec3<f32>(0.93, 0.29, 0.6); tint_amt = 0.20;
  }
  if (in.stack_depth > 0u) {
    border_alpha = max(border_alpha, 0.55);
    border = mix(border, vec3<f32>(0.96, 0.62, 0.04), 0.5);
  }
  col = mix(col, tint, tint_amt);
  col = mix(col, border, edge * border_alpha);
  return vec4<f32>(col, aa);
}
`;

const OVERLAY_WGSL = /* wgsl */ `
${CAMERA_WGSL}
struct VSIn {
  @location(0) pos: vec2<f32>,
  @location(1) color: vec4<f32>,
};
struct VSOut {
  @builtin(position) clip: vec4<f32>,
  @location(0) color: vec4<f32>,
};
@vertex fn vs(in: VSIn) -> VSOut {
  let ndc = vec2<f32>(
    (in.pos.x - cam.center.x) * cam.zoom / (cam.viewport.x * 0.5),
    -(in.pos.y - cam.center.y) * cam.zoom / (cam.viewport.y * 0.5)
  );
  var o: VSOut;
  o.clip = vec4<f32>(ndc, 0.0, 1.0);
  o.color = in.color;
  return o;
}
@fragment fn fs(in: VSOut) -> @location(0) vec4<f32> {
  return in.color;
}
`;

export class WebGPURenderer implements Renderer {
  readonly backend = 'webgpu' as const;
  stats: RendererStats = { backend: 'webgpu', fps: 0, frameMs: 0, vramBytes: 0, adapter: 'WebGPU' };
  device!: GPUDevice;
  context!: GPUCanvasContext;
  format!: GPUTextureFormat;
  bc7Supported = false;
  private canvas!: HTMLCanvasElement;
  private cameraBuffer!: GPUBuffer;
  private cameraBindGroup!: GPUBindGroup;
  private bgPipeline!: GPURenderPipeline;
  private cardPipeline!: GPURenderPipeline;
  private overlayPipeline!: GPURenderPipeline;
  private atlasBindGroup: GPUBindGroup | null = null;
  private instanceBuffer: GPUBuffer | null = null;
  private instanceCapacity = 0;
  private instanceCount = 0;
  private cpuInstances: Float32Array | null = null;
  private cullBuffer: GPUBuffer | null = null;
  private cullCapacity = 0;
  private cullScratch = new Float32Array(0);
  private visibleCount = 0;
  private culledDraw = false;
  private cullKey = '';
  private overlayBuffer: GPUBuffer | null = null;
  private overlayCapacity = 0;
  private overlayCount = 0;
  private dpr = 1;
  private width = 1;
  private height = 1;
  private atlasVram = 0;

  async init(canvas: HTMLCanvasElement): Promise<void> {
    this.canvas = canvas;
    if (!navigator.gpu) throw new Error('WebGPU not supported');
    const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
    if (!adapter) throw new Error('No WebGPU adapter');
    this.bc7Supported = adapter.features.has('texture-compression-bc');
    const requiredFeatures: GPUFeatureName[] = [];
    if (this.bc7Supported) requiredFeatures.push('texture-compression-bc');
    this.device = await adapter.requestDevice({ requiredFeatures });
    this.stats.adapter = (adapter as unknown as { info?: { description?: string; vendor?: string; architecture?: string } }).info?.description
      || (adapter as unknown as { info?: { vendor?: string; architecture?: string } }).info?.vendor
      || 'WebGPU';
    this.context = canvas.getContext('webgpu') as GPUCanvasContext;
    this.format = navigator.gpu.getPreferredCanvasFormat();
    this.context.configure({ device: this.device, format: this.format, alphaMode: 'opaque' });

    this.cameraBuffer = this.device.createBuffer({
      size: 32,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    const cameraLayout = this.device.createBindGroupLayout({
      entries: [{ binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } }],
    });
    this.cameraBindGroup = this.device.createBindGroup({
      layout: cameraLayout,
      entries: [{ binding: 0, resource: { buffer: this.cameraBuffer } }],
    });
    const atlasLayout = this.device.createBindGroupLayout({
      entries: [
        { binding: 0, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
        { binding: 1, visibility: GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } },
      ],
    });

    const bgModule = this.device.createShaderModule({ code: BG_WGSL });
    this.bgPipeline = this.device.createRenderPipeline({
      layout: this.device.createPipelineLayout({ bindGroupLayouts: [cameraLayout] }),
      vertex: { module: bgModule, entryPoint: 'vs' },
      fragment: { module: bgModule, entryPoint: 'fs', targets: [{ format: this.format }] },
      primitive: { topology: 'triangle-list' },
    });

    const cardModule = this.device.createShaderModule({ code: CARD_WGSL });
    this.cardPipeline = this.device.createRenderPipeline({
      layout: this.device.createPipelineLayout({ bindGroupLayouts: [cameraLayout, atlasLayout] }),
      vertex: {
        module: cardModule,
        entryPoint: 'vs',
        buffers: [
          {
            arrayStride: 48,
            stepMode: 'instance',
            attributes: [
              { shaderLocation: 0, offset: 0, format: 'float32x2' },
              { shaderLocation: 1, offset: 8, format: 'float32x2' },
              { shaderLocation: 2, offset: 16, format: 'float32x4' },
              { shaderLocation: 3, offset: 32, format: 'uint32' },
              { shaderLocation: 4, offset: 36, format: 'uint32' },
              { shaderLocation: 5, offset: 40, format: 'uint32' },
              { shaderLocation: 6, offset: 44, format: 'uint32' },
            ],
          },
        ],
      },
      fragment: {
        module: cardModule,
        entryPoint: 'fs',
        targets: [
          {
            format: this.format,
            blend: {
              color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
              alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
            },
          },
        ],
      },
      primitive: { topology: 'triangle-list' },
    });

    const overlayModule = this.device.createShaderModule({ code: OVERLAY_WGSL });
    this.overlayPipeline = this.device.createRenderPipeline({
      layout: this.device.createPipelineLayout({ bindGroupLayouts: [cameraLayout] }),
      vertex: {
        module: overlayModule,
        entryPoint: 'vs',
        buffers: [
          {
            arrayStride: 24,
            stepMode: 'vertex',
            attributes: [
              { shaderLocation: 0, offset: 0, format: 'float32x2' },
              { shaderLocation: 1, offset: 8, format: 'float32x4' },
            ],
          },
        ],
      },
      fragment: {
        module: overlayModule,
        entryPoint: 'fs',
        targets: [
          {
            format: this.format,
            blend: {
              color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
              alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
            },
          },
        ],
      },
      primitive: { topology: 'triangle-list' },
    });

    this.device.lost.then((info) => {
      console.error('[webgpu] device lost', info.message);
    });
  }

  setAtlas(atlas: AtlasManager): void {
    if (!atlas.texture) return;
    const layout = this.cardPipeline.getBindGroupLayout(1);
    const sampler = this.device.createSampler({
      magFilter: 'linear',
      minFilter: 'linear',
      mipmapFilter: 'linear',
      addressModeU: 'clamp-to-edge',
      addressModeV: 'clamp-to-edge',
    });
    this.atlasBindGroup = this.device.createBindGroup({
      layout,
      entries: [
        { binding: 0, resource: atlas.texture.createView() },
        { binding: 1, resource: sampler },
      ],
    });
    this.atlasVram = atlas.vramBytes;
    this.stats.vramBytes = this.atlasVram + 4 * 1024 * 1024;
  }

  resize(w: number, h: number, dpr: number): void {
    this.width = Math.max(1, w);
    this.height = Math.max(1, h);
    this.dpr = Math.min(2, dpr || 1);
    this.canvas.width = Math.max(1, Math.floor(this.width * this.dpr));
    this.canvas.height = Math.max(1, Math.floor(this.height * this.dpr));
    this.context.configure({ device: this.device, format: this.format, alphaMode: 'opaque' });
  }

  setInstances(data: Float32Array, count: number): void {
    if (!this.device) return;
    if (count > this.instanceCapacity) {
      this.instanceBuffer?.destroy();
      this.instanceCapacity = Math.max(1024, Math.ceil(count * 1.25));
      this.instanceBuffer = this.device.createBuffer({
        size: this.instanceCapacity * 48,
        usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
      });
    }
    this.instanceCount = count;
    this.cpuInstances = data;
    this.cullKey = '';
    this.culledDraw = false;
    this.visibleCount = 0;
    if (count > 0 && this.instanceBuffer) {
      this.device.queue.writeBuffer(this.instanceBuffer, 0, data.buffer, data.byteOffset, count * 48);
    }
  }

  private updateCulling(camera: Camera) {
    if (!this.cpuInstances || this.instanceCount === 0) {
      this.culledDraw = false;
      this.visibleCount = 0;
      return;
    }
    const zoom = Math.max(camera.zoom, 0.0001);
    const key = `${camera.x.toFixed(1)}|${camera.y.toFixed(1)}|${camera.zoom.toFixed(4)}|${this.width}x${this.height}|${this.instanceCount}`;
    if (key === this.cullKey) return;
    this.cullKey = key;
    const margin = 64 / zoom;
    const halfW = this.width * 0.5 / zoom + margin;
    const halfH = this.height * 0.5 / zoom + margin;
    const minX = camera.x - halfW;
    const maxX = camera.x + halfW;
    const minY = camera.y - halfH;
    const maxY = camera.y + halfH;
    const data = this.cpuInstances;
    const count = this.instanceCount;
    const minWorld = 1.2 / zoom;
    const sampleMask = 2.2 / zoom;
    let visible = 0;
    for (let i = 0; i < count; i++) {
      const f = i * 12;
      const w = data[f + 2];
      const h = data[f + 3];
      const size = Math.max(w, h);
      if (size < minWorld) continue;
      if (size < sampleMask && (i & 3) !== 0) continue;
      const x = data[f];
      const y = data[f + 1];
      if (x + w < minX || x > maxX || y + h < minY || y > maxY) continue;
      visible++;
    }
    if (visible > count * 0.75) {
      this.culledDraw = false;
      this.visibleCount = count;
      return;
    }
    if (visible === 0) {
      this.culledDraw = true;
      this.visibleCount = 0;
      return;
    }
    if (visible > this.cullCapacity) {
      this.cullBuffer?.destroy();
      this.cullCapacity = Math.max(256, Math.ceil(visible * 1.25));
      this.cullBuffer = this.device.createBuffer({
        size: this.cullCapacity * 48,
        usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
      });
      this.cullScratch = new Float32Array(this.cullCapacity * 12);
    }
    let dst = 0;
    for (let i = 0; i < count; i++) {
      const f = i * 12;
      const w = data[f + 2];
      const h = data[f + 3];
      const size = Math.max(w, h);
      if (size < minWorld) continue;
      if (size < sampleMask && (i & 3) !== 0) continue;
      const x = data[f];
      const y = data[f + 1];
      if (x + w < minX || x > maxX || y + h < minY || y > maxY) continue;
      this.cullScratch.set(data.subarray(f, f + 12), dst);
      dst += 12;
    }
    if (this.cullBuffer) {
      this.device.queue.writeBuffer(this.cullBuffer, 0, this.cullScratch.buffer, 0, visible * 48);
      this.visibleCount = visible;
      this.culledDraw = true;
    }
  }

  setOverlay(vertices: Float32Array, count: number): void {
    if (!this.device) return;
    if (count > this.overlayCapacity) {
      this.overlayBuffer?.destroy();
      this.overlayCapacity = Math.max(4096, Math.ceil(count * 1.5));
      this.overlayBuffer = this.device.createBuffer({
        size: this.overlayCapacity * 24,
        usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
      });
    }
    this.overlayCount = count;
    if (count > 0 && this.overlayBuffer) {
      this.device.queue.writeBuffer(this.overlayBuffer, 0, vertices.buffer, vertices.byteOffset, count * 24);
    }
  }

  render(camera: Camera, timeMs: number): void {
    if (!this.device || !this.atlasBindGroup) return;
    const camData = new Float32Array([
      camera.x,
      camera.y,
      camera.zoom,
      0,
      this.width,
      this.height,
      timeMs / 1000,
      0,
    ]);
    this.device.queue.writeBuffer(this.cameraBuffer, 0, camData);

    const encoder = this.device.createCommandEncoder();
    const view = this.context.getCurrentTexture().createView();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view,
          clearValue: { r: 0.02, g: 0.03, b: 0.06, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    pass.setPipeline(this.bgPipeline);
    pass.setBindGroup(0, this.cameraBindGroup);
    pass.draw(3);

    this.updateCulling(camera);
    if (this.instanceBuffer && this.instanceCount > 0) {
      const drawBuffer = this.culledDraw ? this.cullBuffer : this.instanceBuffer;
      const drawCount = this.culledDraw ? this.visibleCount : this.instanceCount;
      if (drawBuffer && drawCount > 0) {
        pass.setPipeline(this.cardPipeline);
        pass.setBindGroup(0, this.cameraBindGroup);
        pass.setBindGroup(1, this.atlasBindGroup);
        pass.setVertexBuffer(0, drawBuffer);
        pass.draw(6, drawCount);
      }
    }

    if (this.overlayBuffer && this.overlayCount > 0) {
      pass.setPipeline(this.overlayPipeline);
      pass.setBindGroup(0, this.cameraBindGroup);
      pass.setVertexBuffer(0, this.overlayBuffer);
      pass.draw(this.overlayCount);
    }
    pass.end();
    this.device.queue.submit([encoder.finish()]);
  }

  destroy(): void {
    this.instanceBuffer?.destroy();
    this.cullBuffer?.destroy();
    this.overlayBuffer?.destroy();
    this.cameraBuffer?.destroy();
  }
}

export class Canvas2DRenderer implements Renderer {
  readonly backend = 'canvas2d' as const;
  stats: RendererStats = { backend: 'canvas2d', fps: 0, frameMs: 0, vramBytes: 0, adapter: 'Canvas2D fallback' };
  private canvas!: HTMLCanvasElement;
  private ctx!: CanvasRenderingContext2D;
  private atlas: AtlasManager | null = null;
  private instances: Float32Array = new Float32Array(0);
  private count = 0;
  private overlay: Float32Array = new Float32Array(0);
  private overlayCount = 0;
  private width = 1;
  private height = 1;
  private dpr = 1;
  private bgGrad: CanvasGradient | null = null;
  private tileColors = new Map<string, string>();
  private sampleCanvas: HTMLCanvasElement | null = null;

  async init(canvas: HTMLCanvasElement): Promise<void> {
    this.canvas = canvas;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('Canvas2D unavailable');
    this.ctx = ctx;
  }

  setAtlas(atlas: AtlasManager): void {
    this.atlas = atlas;
    this.stats.vramBytes = atlas.vramBytes;
    this.tileColors.clear();
  }

  private tileColor(atlasCanvas: HTMLCanvasElement, u0: number, v0: number, u1: number, v1: number): string {
    const key = `${Math.round(u0)}|${Math.round(v0)}|${Math.round(u1)}|${Math.round(v1)}`;
    const cached = this.tileColors.get(key);
    if (cached) return cached;
    try {
      if (!this.sampleCanvas) {
        this.sampleCanvas = document.createElement('canvas');
        this.sampleCanvas.width = 1;
        this.sampleCanvas.height = 1;
      }
      const sctx = this.sampleCanvas.getContext('2d', { willReadFrequently: true });
      if (!sctx) return '#1e293b';
      sctx.clearRect(0, 0, 1, 1);
      sctx.drawImage(atlasCanvas, u0, v0, Math.max(1, u1 - u0), Math.max(1, v1 - v0), 0, 0, 1, 1);
      const d = sctx.getImageData(0, 0, 1, 1).data;
      const color = `rgb(${d[0]},${d[1]},${d[2]})`;
      this.tileColors.set(key, color);
      return color;
    } catch {
      return '#1e293b';
    }
  }

  resize(w: number, h: number, dpr: number): void {
    this.width = Math.max(1, w);
    this.height = Math.max(1, h);
    this.dpr = Math.min(2, dpr || 1);
    this.canvas.width = Math.max(1, Math.floor(this.width * this.dpr));
    this.canvas.height = Math.max(1, Math.floor(this.height * this.dpr));
    this.bgGrad = null;
  }

  setInstances(data: Float32Array, count: number): void {
    this.instances = data;
    this.count = count;
  }

  setOverlay(vertices: Float32Array, count: number): void {
    this.overlay = vertices;
    this.overlayCount = count;
  }

  render(camera: Camera, timeMs: number): void {
    const ctx = this.ctx;
    const w = this.width;
    const h = this.height;
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    if (!this.bgGrad) {
      const grad = ctx.createRadialGradient(w * 0.5, h * 0.42, 0, w * 0.5, h * 0.42, Math.max(w, h) * 0.75);
      grad.addColorStop(0, '#0c1a2e');
      grad.addColorStop(0.55, '#07101f');
      grad.addColorStop(1, '#04070e');
      this.bgGrad = grad;
    }
    ctx.fillStyle = this.bgGrad;
    ctx.fillRect(0, 0, w, h);

    const spacing = 180 * camera.zoom;
    if (spacing > 18) {
      ctx.strokeStyle = 'rgba(120,160,220,0.055)';
      ctx.lineWidth = 1;
      const [wx0, wy0] = camera.screenToWorld(0, 0);
      const startX = Math.floor(wx0 / 180) * 180;
      const startY = Math.floor(wy0 / 180) * 180;
      for (let x = startX; x < wx0 + w / camera.zoom + 180; x += 180) {
        const sx = (x - camera.x) * camera.zoom + w / 2;
        ctx.beginPath();
        ctx.moveTo(sx, 0);
        ctx.lineTo(sx, h);
        ctx.stroke();
      }
      for (let y = startY; y < wy0 + h / camera.zoom + 180; y += 180) {
        const sy = (y - camera.y) * camera.zoom + h / 2;
        ctx.beginPath();
        ctx.moveTo(0, sy);
        ctx.lineTo(w, sy);
        ctx.stroke();
      }
    }

    const bounds = camera.visibleBounds(80);
    const data = this.instances;
    const atlasCanvas = this.atlas?.fallbackCanvas ?? null;
    const atlasW = atlasCanvas?.width ?? 0;
    const atlasH = atlasCanvas?.height ?? 0;
    const zoom = camera.zoom;
    const camX = camera.x;
    const camY = camera.y;
    const halfW = w * 0.5;
    const halfH = h * 0.5;
    const dense = this.count > 2000;
    for (let i = 0; i < this.count; i++) {
      const f = i * 12;
      const x = data[f];
      const y = data[f + 1];
      const cw = data[f + 2];
      const ch = data[f + 3];
      if (x + cw < bounds.minX || x > bounds.maxX || y + ch < bounds.minY || y > bounds.maxY) continue;
      const sw = cw * zoom;
      const sh = ch * zoom;
      const maxDim = sw > sh ? sw : sh;
      if (dense) {
        if (maxDim < 5 && (i & 3) !== 0) continue;
        if (maxDim < 10 && (i & 1) !== 0) continue;
      }
      const sx = (x - camX) * zoom + halfW;
      const sy = (y - camY) * zoom + halfH;
      if (sw < 2 || sh < 2) {
        if (sw >= 0.4 && sh >= 0.4 && (i & 7) === 0) {
          ctx.fillStyle = 'rgba(150,190,240,0.55)';
          ctx.fillRect(sx, sy, 1.5, 1.5);
        }
        continue;
      }
      const highlight = data[f + 9];
      const stackDepth = data[f + 8];
      let border = 'rgba(255,255,255,0.16)';
      if (highlight === 1) border = '#ffd27a';
      else if (highlight === 2) border = '#f59e0b';
      else if (highlight === 3) border = '#06b6d4';
      else if (highlight === 4) border = '#ee4d99';
      else if (stackDepth > 0) border = 'rgba(245,158,11,0.65)';
      if (sw < 28 || sh < 28) {
        if (sw < 12 || sh < 12) {
          if (atlasCanvas) {
            const u0 = data[f + 4] * atlasW;
            const v0 = data[f + 5] * atlasH;
            const u1 = data[f + 6] * atlasW;
            const v1 = data[f + 7] * atlasH;
            ctx.fillStyle = this.tileColor(atlasCanvas, u0, v0, u1, v1);
          } else {
            ctx.fillStyle = '#1e293b';
          }
          ctx.fillRect(sx, sy, sw, sh);
        } else if (atlasCanvas) {
          const u0 = data[f + 4] * atlasW;
          const v0 = data[f + 5] * atlasH;
          const u1 = data[f + 6] * atlasW;
          const v1 = data[f + 7] * atlasH;
          ctx.drawImage(atlasCanvas, u0, v0, u1 - u0, v1 - v0, sx, sy, sw, sh);
        } else {
          ctx.fillStyle = '#1e293b';
          ctx.fillRect(sx, sy, sw, sh);
        }
        if (highlight > 0 || stackDepth > 0) {
          ctx.strokeStyle = border;
          ctx.lineWidth = highlight > 0 ? 1.5 : 1;
          ctx.strokeRect(sx, sy, sw, sh);
        }
        continue;
      }
      ctx.save();
      ctx.beginPath();
      const r = Math.min(9 * zoom, sw / 2, sh / 2);
      roundRect(ctx, sx, sy, sw, sh, r);
      ctx.clip();
      if (atlasCanvas) {
        const u0 = data[f + 4] * atlasW;
        const v0 = data[f + 5] * atlasH;
        const u1 = data[f + 6] * atlasW;
        const v1 = data[f + 7] * atlasH;
        ctx.drawImage(atlasCanvas, u0, v0, u1 - u0, v1 - v0, sx, sy, sw, sh);
      } else {
        ctx.fillStyle = '#1e293b';
        ctx.fillRect(sx, sy, sw, sh);
      }
      ctx.restore();
      ctx.strokeStyle = border;
      ctx.lineWidth = highlight > 0 ? 2 : 1;
      ctx.beginPath();
      roundRect(ctx, sx, sy, sw, sh, r);
      ctx.stroke();
    }

    const ov = this.overlay;
    for (let i = 0; i < this.overlayCount; i += 3) {
      const a = i * 6;
      const b = (i + 1) * 6;
      const c = (i + 2) * 6;
      const [ax, ay] = camera.worldToScreen(ov[a], ov[a + 1]);
      const [bx, by] = camera.worldToScreen(ov[b], ov[b + 1]);
      const [cx, cy] = camera.worldToScreen(ov[c], ov[c + 1]);
      ctx.fillStyle = `rgba(${Math.round(ov[a + 2] * 255)},${Math.round(ov[a + 3] * 255)},${Math.round(ov[a + 4] * 255)},${ov[a + 5]})`;
      ctx.beginPath();
      ctx.moveTo(ax, ay);
      ctx.lineTo(bx, by);
      ctx.lineTo(cx, cy);
      ctx.closePath();
      ctx.fill();
    }
  }

  destroy(): void {}
}

function roundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  const rr = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.moveTo(x + rr, y);
  ctx.arcTo(x + w, y, x + w, y + h, rr);
  ctx.arcTo(x + w, y + h, x, y + h, rr);
  ctx.arcTo(x, y + h, x, y, rr);
  ctx.arcTo(x, y, x + w, y, rr);
  ctx.closePath();
}
