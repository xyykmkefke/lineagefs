import type { CameraState } from './types';

export interface Bounds {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

let reducedMotionQuery: MediaQueryList | null = null;

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  if (!reducedMotionQuery) reducedMotionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
  return reducedMotionQuery.matches;
}

export class Camera {
  x = 0;
  y = 0;
  zoom = 1;
  targetX = 0;
  targetY = 0;
  targetZoom = 1;
  width = 1;
  height = 1;
  private animating = false;

  setViewport(w: number, h: number) {
    this.width = Math.max(1, w);
    this.height = Math.max(1, h);
  }

  get state(): CameraState {
    return { x: this.x, y: this.y, zoom: this.zoom };
  }

  worldToScreen(wx: number, wy: number): [number, number] {
    return [(wx - this.x) * this.zoom + this.width / 2, (wy - this.y) * this.zoom + this.height / 2];
  }

  screenToWorld(sx: number, sy: number): [number, number] {
    return [(sx - this.width / 2) / this.zoom + this.x, (sy - this.height / 2) / this.zoom + this.y];
  }

  panByScreen(dx: number, dy: number) {
    this.x -= dx / this.zoom;
    this.y -= dy / this.zoom;
    this.targetX = this.x;
    this.targetY = this.y;
    this.animating = false;
  }

  zoomAt(sx: number, sy: number, factor: number) {
    const before = this.screenToWorld(sx, sy);
    const next = Math.min(8, Math.max(0.015, this.zoom * factor));
    this.zoom = next;
    this.targetZoom = next;
    const after = this.screenToWorld(sx, sy);
    this.x += before[0] - after[0];
    this.y += before[1] - after[1];
    this.targetX = this.x;
    this.targetY = this.y;
    this.animating = false;
  }

  fitBounds(b: Bounds, padding = 120) {
    const bw = Math.max(1, b.maxX - b.minX);
    const bh = Math.max(1, b.maxY - b.minY);
    const zx = (this.width - padding * 2) / bw;
    const zy = (this.height - padding * 2) / bh;
    const z = Math.min(2.2, Math.max(0.015, Math.min(zx, zy)));
    this.animateTo((b.minX + b.maxX) / 2, (b.minY + b.maxY) / 2, z, 420);
  }

  animateTo(x: number, y: number, zoom: number, duration = 420) {
    this.targetX = x;
    this.targetY = y;
    this.targetZoom = Math.min(8, Math.max(0.015, zoom));
    if (prefersReducedMotion()) {
      this.x = this.targetX;
      this.y = this.targetY;
      this.zoom = this.targetZoom;
      this.animating = false;
      return;
    }
    this.animating = true;
    const start = performance.now();
    const sx = this.x;
    const sy = this.y;
    const sz = this.zoom;
    const step = (now: number) => {
      if (!this.animating) return;
      const t = Math.min(1, (now - start) / duration);
      const e = 1 - Math.pow(1 - t, 3);
      this.x = sx + (this.targetX - sx) * e;
      this.y = sy + (this.targetY - sy) * e;
      this.zoom = sz + (this.targetZoom - sz) * e;
      if (t < 1) requestAnimationFrame(step);
      else this.animating = false;
    };
    requestAnimationFrame(step);
  }

  update() {
    if (!this.animating) {
      if (prefersReducedMotion()) {
        this.x = this.targetX;
        this.y = this.targetY;
        this.zoom = this.targetZoom;
      } else {
        this.x += (this.targetX - this.x) * 0.18;
        this.y += (this.targetY - this.y) * 0.18;
        this.zoom += (this.targetZoom - this.zoom) * 0.18;
      }
    }
  }

  visibleBounds(margin = 120): Bounds {
    const [minX, minY] = this.screenToWorld(-margin, -margin);
    const [maxX, maxY] = this.screenToWorld(this.width + margin, this.height + margin);
    return { minX, minY, maxX, maxY };
  }
}
