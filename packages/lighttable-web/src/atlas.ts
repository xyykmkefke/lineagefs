import { getAtlas } from './api';
import { KIND_COLORS, type AtlasMeta, type FileKind, type FileMeta } from './types';

const FALLBACK_SIZE = 1024;
const FALLBACK_TILE = 64;
const FALLBACK_GRID = FALLBACK_SIZE / FALLBACK_TILE;

const KIND_GLYPHS: Record<string, string> = {
  document: 'DOC',
  spreadsheet: 'XLS',
  presentation: 'PPT',
  pdf: 'PDF',
  code: '</>',
  text: 'TXT',
  image: 'IMG',
  audio: 'WAV',
  video: 'MP4',
  data: 'CSV',
  archive: 'ZIP',
  ebook: 'EPUB',
  other: 'FILE',
};

const KIND_ORDER: FileKind[] = [
  'document',
  'spreadsheet',
  'presentation',
  'pdf',
  'code',
  'text',
  'image',
  'audio',
  'video',
  'data',
  'archive',
  'ebook',
  'other',
];

export class AtlasManager {
  texture: GPUTexture | null = null;
  meta: AtlasMeta | null = null;
  bc7 = false;
  vramBytes = 0;
  fallbackCanvas: HTMLCanvasElement | null = null;

  async load(device: GPUTextureDevice, bc7Supported: boolean): Promise<void> {
    const meta = await getAtlas();
    if (meta && bc7Supported) {
      try {
        const tex = device.createTexture({
          size: [meta.width, meta.height, 1],
          format: 'bc7-rgba-unorm',
          usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
        });
        device.queue.writeTexture(
          { texture: tex },
          meta.data as unknown as BufferSource,
          { offset: 0, bytesPerRow: meta.width * 4, rowsPerImage: meta.height / 4 },
          { width: meta.width, height: meta.height, depthOrArrayLayers: 1 },
        );
        this.texture = tex;
        this.meta = meta;
        this.bc7 = true;
        this.vramBytes = meta.width * meta.height;
        return;
      } catch (err) {
        console.warn('[atlas] BC7 upload failed, falling back to procedural atlas', err);
      }
    }
    this.buildFallback(device);
  }

  buildFallbackCanvasOnly(): void {
    this.fallbackCanvas = this.buildFallbackCanvas();
    this.meta = null;
    this.bc7 = false;
    this.vramBytes = FALLBACK_SIZE * FALLBACK_SIZE * 4;
  }

  private buildFallbackCanvas(): HTMLCanvasElement {
    const canvas = document.createElement('canvas');
    canvas.width = FALLBACK_SIZE;
    canvas.height = FALLBACK_SIZE;
    const ctx = canvas.getContext('2d')!;
    ctx.fillStyle = '#0b1220';
    ctx.fillRect(0, 0, FALLBACK_SIZE, FALLBACK_SIZE);
    KIND_ORDER.forEach((kind, i) => {
      const col = i % FALLBACK_GRID;
      const row = Math.floor(i / FALLBACK_GRID);
      const x = col * FALLBACK_TILE;
      const y = row * FALLBACK_TILE;
      const [r, g, b] = KIND_COLORS[kind] ?? KIND_COLORS.other;
      const grad = ctx.createLinearGradient(x, y, x + FALLBACK_TILE, y + FALLBACK_TILE);
      grad.addColorStop(0, `rgb(${Math.min(255, r + 30)},${Math.min(255, g + 30)},${Math.min(255, b + 30)})`);
      grad.addColorStop(1, `rgb(${Math.floor(r * 0.45)},${Math.floor(g * 0.45)},${Math.floor(b * 0.45)})`);
      ctx.fillStyle = grad;
      ctx.fillRect(x + 2, y + 2, FALLBACK_TILE - 4, FALLBACK_TILE - 4);
      ctx.strokeStyle = 'rgba(255,255,255,0.35)';
      ctx.lineWidth = 1;
      ctx.strokeRect(x + 2.5, y + 2.5, FALLBACK_TILE - 5, FALLBACK_TILE - 5);
      ctx.fillStyle = 'rgba(255,255,255,0.92)';
      ctx.font = '700 13px ui-monospace, SFMono-Regular, Menlo, monospace';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(KIND_GLYPHS[kind] ?? 'FILE', x + FALLBACK_TILE / 2, y + FALLBACK_TILE / 2);
    });
    return canvas;
  }

  private buildFallback(device: GPUTextureDevice) {
    const canvas = this.buildFallbackCanvas();
    const tex = device.createTexture({
      size: [FALLBACK_SIZE, FALLBACK_SIZE, 1],
      format: 'rgba8unorm',
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
    });
    device.queue.copyExternalImageToTexture({ source: canvas }, { texture: tex }, [FALLBACK_SIZE, FALLBACK_SIZE]);
    this.texture = tex;
    this.fallbackCanvas = canvas;
    this.meta = null;
    this.bc7 = false;
    this.vramBytes = FALLBACK_SIZE * FALLBACK_SIZE * 4;
  }

  uvForKind(kind: string): [number, number, number, number] {
    const idx = Math.max(0, KIND_ORDER.indexOf(kind as FileKind));
    const col = idx % FALLBACK_GRID;
    const row = Math.floor(idx / FALLBACK_GRID);
    const s = 1 / FALLBACK_GRID;
    return [col * s, row * s, (col + 1) * s, (row + 1) * s];
  }

  uvForFile(file: Pick<FileMeta, 'id' | 'kind'>): [number, number, number, number] {
    if (this.meta) {
      const uv = this.meta.tiles.get(file.id);
      if (uv) return uv;
    }
    return this.uvForKind(file.kind);
  }

  get backendLabel(): string {
    return this.bc7 ? 'BC7 4096²' : 'RGBA 1024²';
  }
}

type GPUTextureDevice = GPUDevice;
