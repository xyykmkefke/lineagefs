import './styles.css';

declare const __APP_VERSION__: string;
import {
  getArchiveAudit,
  getArchiveExport,
  getArchiveHistory,
  getArchivePreview,
  getHealth,
  getOrganizeReport,
  detachFromStack,
  getInstances,
  getRoots,
  pickRoot,
  addDemoRoot,
  setRoots,
  getLineage,
  getMeta,
  getPdfDecompUrl,
  getRestorePreview,
  importTopology,
  postJson,
  restoreArchive,
  searchFiles,
  type ArchiveAudit,
  type ArchivePreview,
  type ArchiveTransaction,
  type RestorePreview,
} from './api';
import { AtlasManager } from './atlas';
import { Camera } from './camera';
import { Canvas2DRenderer, WebGPURenderer, type Renderer } from './renderer';
import { QuickLookController, escapeHtml, formatBytes, formatTime, kindLabel } from './quicklook';
import {
  CARD_H,
  CARD_W,
  HIGHLIGHT_ANCESTOR,
  HIGHLIGHT_DESCENDANT,
  HIGHLIGHT_HOVER,
  HIGHLIGHT_NONE,
  KIND_COLORS,
  RELATION_COLORS,
  RELATION_LABELS,
  type ClusterIsland,
  type FileMeta,
  type GraphDelta,
  type OrganizeReport,
  type RootsInfo,
  type Health,
  type InstanceRecord,
  type LineageEdge,
  type LineageView,
  type MetaResponse,
  type VersionStack,
  type SearchHit,
  type SearchResponse,
} from './types';

const $ = <T extends HTMLElement = HTMLElement>(id: string): T => document.getElementById(id) as T;

const ISLAND_PALETTE: [number, number, number][] = [
  [0.38, 0.65, 1.0],
  [0.96, 0.62, 0.04],
  [0.02, 0.71, 0.83],
  [0.93, 0.29, 0.6],
  [0.2, 0.83, 0.6],
  [0.65, 0.55, 0.98],
  [0.98, 0.45, 0.35],
  [0.85, 0.85, 0.35],
];

const CELL = 160;

class InstanceStore {
  records: InstanceRecord[] = [];
  data = new Float32Array(0);
  private u32 = new Uint32Array(0);
  idToIndex = new Map<number, number>();
  count = 0;
  private grid = new Map<string, number[]>();
  private gridDirty = true;
  private atlas: AtlasManager | null = null;
  private files: Map<number, FileMeta> = new Map();

  setAll(records: InstanceRecord[], files: Map<number, FileMeta>, atlas: AtlasManager) {
    this.files = files;
    this.atlas = atlas;
    this.records = records;
    this.count = records.length;
    this.data = new Float32Array(Math.max(1, this.count) * 12);
    this.u32 = new Uint32Array(this.data.buffer);
    this.idToIndex.clear();
    for (let i = 0; i < this.count; i++) {
      const rec = records[i];
      const file = files.get(rec.fileId);
      if (file) rec.uv = atlas.uvForFile(file);
      this.idToIndex.set(rec.fileId, i);
      this.writeRecord(i, rec);
    }
    this.gridDirty = true;
  }

  private writeRecord(i: number, rec: InstanceRecord) {
    const f = i * 12;
    this.data[f] = rec.x;
    this.data[f + 1] = rec.y;
    this.data[f + 2] = rec.w;
    this.data[f + 3] = rec.h;
    this.data[f + 4] = rec.uv[0];
    this.data[f + 5] = rec.uv[1];
    this.data[f + 6] = rec.uv[2];
    this.data[f + 7] = rec.uv[3];
    this.u32[f + 8] = rec.stackDepth;
    this.u32[f + 9] = rec.highlight;
    this.u32[f + 10] = rec.fileId >>> 0;
    this.u32[f + 11] = Math.floor(rec.fileId / 4294967296) >>> 0;
  }

  private ensureCapacity(extra: number) {
    if (this.count + extra <= this.records.length && this.data.length >= (this.count + extra) * 12) return;
    const nextCap = Math.max(16, Math.ceil((this.count + extra) * 1.25));
    const nextData = new Float32Array(nextCap * 12);
    nextData.set(this.data.subarray(0, this.count * 12));
    this.data = nextData;
    this.u32 = new Uint32Array(this.data.buffer);
  }

  upsert(rec: InstanceRecord, file: FileMeta | undefined, atlas: AtlasManager) {
    if (file) rec.uv = atlas.uvForFile(file);
    const existing = this.idToIndex.get(rec.fileId);
    if (existing !== undefined) {
      this.records[existing] = rec;
      this.writeRecord(existing, rec);
    } else {
      this.ensureCapacity(1);
      const idx = this.count;
      this.records[idx] = rec;
      this.idToIndex.set(rec.fileId, idx);
      this.count++;
      this.writeRecord(idx, rec);
    }
    this.gridDirty = true;
  }

  remove(fileId: number) {
    const idx = this.idToIndex.get(fileId);
    if (idx === undefined) return;
    const last = this.count - 1;
    if (idx !== last) {
      const moved = this.records[last];
      this.records[idx] = moved;
      this.idToIndex.set(moved.fileId, idx);
      this.writeRecord(idx, moved);
    }
    this.records.length = last;
    this.count = last;
    this.idToIndex.delete(fileId);
    this.gridDirty = true;
  }

  get(fileId: number): InstanceRecord | undefined {
    const idx = this.idToIndex.get(fileId);
    return idx === undefined ? undefined : this.records[idx];
  }

  setHighlight(fileId: number, state: number) {
    const idx = this.idToIndex.get(fileId);
    if (idx === undefined) return;
    this.records[idx].highlight = state;
    this.u32[idx * 12 + 9] = state;
  }

  setPosition(fileId: number, x: number, y: number) {
    const idx = this.idToIndex.get(fileId);
    if (idx === undefined) return;
    this.records[idx].x = x;
    this.records[idx].y = y;
    this.data[idx * 12] = x;
    this.data[idx * 12 + 1] = y;
    this.gridDirty = true;
  }

  setStackDepth(fileId: number, depth: number) {
    const idx = this.idToIndex.get(fileId);
    if (idx === undefined) return;
    this.records[idx].stackDepth = depth;
    this.u32[idx * 12 + 8] = depth;
  }

  private rebuildGrid() {
    this.grid.clear();
    for (let i = 0; i < this.count; i++) {
      const r = this.records[i];
      const cx = Math.floor((r.x + r.w / 2) / CELL);
      const cy = Math.floor((r.y + r.h / 2) / CELL);
      const key = `${cx},${cy}`;
      let arr = this.grid.get(key);
      if (!arr) {
        arr = [];
        this.grid.set(key, arr);
      }
      arr.push(i);
    }
    this.gridDirty = false;
  }

  hitTest(wx: number, wy: number): InstanceRecord | null {
    if (this.gridDirty) this.rebuildGrid();
    const cx = Math.floor(wx / CELL);
    const cy = Math.floor(wy / CELL);
    let best: InstanceRecord | null = null;
    let bestDist = Infinity;
    for (let dx = -1; dx <= 1; dx++) {
      for (let dy = -1; dy <= 1; dy++) {
        const arr = this.grid.get(`${cx + dx},${cy + dy}`);
        if (!arr) continue;
        for (const idx of arr) {
          const r = this.records[idx];
          if (wx >= r.x && wx <= r.x + r.w && wy >= r.y && wy <= r.y + r.h) {
            const d = (wx - (r.x + r.w / 2)) ** 2 + (wy - (r.y + r.h / 2)) ** 2;
            if (d < bestDist) {
              bestDist = d;
              best = r;
            }
          }
        }
      }
    }
    return best;
  }

  bounds() {
    if (this.count === 0) return { minX: -500, minY: -500, maxX: 500, maxY: 500 };
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (let i = 0; i < this.count; i++) {
      const r = this.records[i];
      if (r.x < minX) minX = r.x;
      if (r.y < minY) minY = r.y;
      if (r.x + r.w > maxX) maxX = r.x + r.w;
      if (r.y + r.h > maxY) maxY = r.y + r.h;
    }
    return { minX, minY, maxX, maxY };
  }
}

class OverlayBuilder {
  private arr: number[] = [];

  vertex(x: number, y: number, r: number, g: number, b: number, a: number) {
    this.arr.push(x, y, r, g, b, a);
  }

  tri(ax: number, ay: number, bx: number, by: number, cx: number, cy: number, color: [number, number, number, number]) {
    this.vertex(ax, ay, ...color);
    this.vertex(bx, by, ...color);
    this.vertex(cx, cy, ...color);
  }

  quad(ax: number, ay: number, bx: number, by: number, cx: number, cy: number, dx: number, dy: number, color: [number, number, number, number]) {
    this.tri(ax, ay, bx, by, cx, cy, color);
    this.tri(ax, ay, cx, cy, dx, dy, color);
  }

  line(x1: number, y1: number, x2: number, y2: number, width: number, color: [number, number, number, number]) {
    const dx = x2 - x1;
    const dy = y2 - y1;
    const len = Math.hypot(dx, dy);
    if (len < 1e-4) return;
    const nx = (-dy / len) * (width / 2);
    const ny = (dx / len) * (width / 2);
    this.quad(x1 + nx, y1 + ny, x2 + nx, y2 + ny, x2 - nx, y2 - ny, x1 - nx, y1 - ny, color);
  }

  polyline(points: [number, number][], width: number, color: [number, number, number, number]) {
    for (let i = 0; i < points.length - 1; i++) {
      this.line(points[i][0], points[i][1], points[i + 1][0], points[i + 1][1], width, color);
    }
  }

  polygon(points: [number, number][], color: [number, number, number, number]) {
    if (points.length < 3) return;
    const [x0, y0] = points[0];
    for (let i = 1; i < points.length - 1; i++) {
      this.tri(x0, y0, points[i][0], points[i][1], points[i + 1][0], points[i + 1][1], color);
    }
  }

  circle(cx: number, cy: number, r: number, color: [number, number, number, number], segments = 20) {
    for (let i = 0; i < segments; i++) {
      const a0 = (i / segments) * Math.PI * 2;
      const a1 = ((i + 1) / segments) * Math.PI * 2;
      this.tri(cx, cy, cx + Math.cos(a0) * r, cy + Math.sin(a0) * r, cx + Math.cos(a1) * r, cy + Math.sin(a1) * r, color);
    }
  }

  finish(): { vertices: Float32Array; count: number } {
    return { vertices: new Float32Array(this.arr), count: this.arr.length / 6 };
  }
}

let health: Health | null = null;
let files = new Map<number, FileMeta>();
let islands = new Map<number, ClusterIsland>();
let stacks = new Map<number, VersionStack>();
let edgeCount = 0;
let store = new InstanceStore();
const camera = new Camera();
let renderer: Renderer;
let atlas = new AtlasManager();
let ws: WebSocket | null = null;
let wsToken = '';
let wsReconnectTimer: number | null = null;

let hoveredId: number | null = null;
let selectedId: number | null = null;
let selectedIslandId: number | null = null;
let hoveredIslandId: number | null = null;
let currentLineage: LineageView | null = null;
const lineageCache = new Map<number, LineageView>();
let highlightedIds = new Set<number>();

const mouse = { x: 0, y: 0, inside: false };
let dragging:
  | {
      mode: 'pan' | 'card' | 'island';
      startX: number;
      startY: number;
      lastX: number;
      lastY: number;
      cardId?: number;
      islandId?: number;
      moved: boolean;
      downTarget: 'card' | 'island' | 'empty';
      downId?: number;
    }
  | null = null;

let quicklook: QuickLookController;
let contextTarget: { fileId?: number; islandId?: number } = {};
let lastFrame = performance.now();
let fpsFrames = 0;
let fpsAccum = 0;
let fpsValue = 0;
let frameMsValue = 0;
let lastLabelUpdate = 0;
let lastMinimapUpdate = 0;
let lastStatusUpdate = 0;
let islandLabelEls = new Map<number, HTMLElement>();
let cardLabelsVisible = false;

type ArchiveFilter = 'all' | 'committed' | 'restored';
let archiveTransactions: ArchiveTransaction[] = [];
let archiveFilter: ArchiveFilter = 'all';
let archiveDetailId: number | null = null;
let archiveConfirmId: number | null = null;
let archiveAudit: ArchiveAudit | null = null;
let archivePreview: ArchivePreview | null = null;
let archivePreviewError = '';
let archivePreviewBusy = false;
let restorePreview: RestorePreview | null = null;
let restorePreviewLoadingId: number | null = null;
let restorePreviewError = '';

type SearchGroup = 'all' | 'document' | 'pdf' | 'table' | 'code' | 'media' | 'other';
const SEARCH_GROUPS: { id: SearchGroup; label: string }[] = [
  { id: 'all', label: '全部' },
  { id: 'document', label: '文档' },
  { id: 'pdf', label: 'PDF' },
  { id: 'table', label: '表格/数据' },
  { id: 'code', label: '代码' },
  { id: 'media', label: '图片/媒体' },
  { id: 'other', label: '其他' },
];
let searchFilter: SearchGroup = 'all';
let searchActiveIndex = -1;
let searchServerSeq = 0;
let searchServerTimer: number | null = null;
let searchEngineLabel = 'local';

let versionInfo = { ui: __APP_VERSION__, daemon: '', desktop: '', compatible: false, checkedAtMs: 0 };
let versionMismatchWarned = false;

let rootsInfo: RootsInfo = { roots: [], demo_root: null, home: null, platform: '', can_pick: false };
let rootsDraft: string[] = [];
let rootsInputValue = '';
let rootsOnboarding = false;
let rootsBusy = false;
let rootsError = '';
let rootsNotice = '';

let organizeReport: OrganizeReport | null = null;
let organizeLoading = false;
let organizeError = '';

let importFileName = '';
let importFileSize = 0;
let importPayload: Record<string, unknown> | null = null;
let importError = '';

const canvas = $<HTMLCanvasElement>('gpu-canvas');
const islandLabelsEl = $('island-labels');
const cardLabelsEl = $('card-labels');
const tooltipEl = $('tooltip');
const contextMenuEl = $('context-menu');
const inspectorBody = $('inspector-body');
const inspectorKind = $('inspector-kind');
const versionStripEl = $('version-strip');
const searchInput = $<HTMLInputElement>('search-input');
const searchResultsEl = $('search-results');
const minimap = $<HTMLCanvasElement>('minimap');

async function init() {
  quicklook = new QuickLookController($('quicklook'), {
    onClose: () => {
      updateHover();
    },
    onSelectFile: (id) => {
      void selectFile(id);
    },
    onOpenExternal: (id) => void openExternal(id),
    onPdfDecomp: (id) => void openPdfDecomp(id),
    onArchive: (id) => void archiveFileStack(id),
    onToast: (msg, kind) => toast(msg, kind),
  });

  setupEvents();

  try {
    const gpu = new WebGPURenderer();
    await gpu.init(canvas);
    renderer = gpu;
    atlas = new AtlasManager();
    await atlas.load(gpu.device, gpu.bc7Supported);
    gpu.setAtlas(atlas);
  } catch (err) {
    console.warn('[renderer] WebGPU unavailable, falling back to Canvas2D', err);
    const c2d = new Canvas2DRenderer();
    await c2d.init(canvas);
    renderer = c2d;
    atlas = new AtlasManager();
    atlas.buildFallbackCanvasOnly();
    c2d.setAtlas(atlas);
  }

  resize();
  await loadInitial();
  await loadRoots(true);
  connectWS();
  (window as unknown as Record<string, unknown>).__lineagefs = {
    get camera() { return camera; },
    get store() { return store; },
    get files() { return files; },
    get islands() { return islands; },
    get stacks() { return stacks; },
    get hoveredId() { return hoveredId; },
    get selectedId() { return selectedId; },
    get currentLineage() { return currentLineage; },
    get quicklook() { return quicklook; },
    get renderer() { return renderer; },
    get versionInfo() { return versionInfo; },
    get rootsInfo() { return rootsInfo; },
    openRootsDialog,
    checkVersion,
    get fps() { return fpsValue; },
    get edgeCount() { return edgeCount; },
    selectFile,
    focusFile,
    fitAll,
    openQuickLook: (id: number) => quicklook.open(id),
  };
  requestAnimationFrame(renderLoop);
}

function resize() {
  const w = window.innerWidth;
  const h = window.innerHeight;
  camera.setViewport(w, h);
  renderer.resize(w, h, window.devicePixelRatio || 1);
}

async function loadInitial() {
  try {
    health = await getHealth();
    wsToken = health.ws_token;
    updateVersionInfo(health.version || '', health.desktop_version || '');
    const [meta, instances] = await Promise.all([getMeta(), getInstances()]);
    applyMeta(meta, instances, true);
    updateStats();
    renderIslandList();
    syncIslandLabels();
    renderInspector();
    renderVersionStrip();
    camera.fitBounds(store.bounds(), 150);
    camera.x = camera.targetX;
    camera.y = camera.targetY;
    camera.zoom = camera.targetZoom;
  } catch (err) {
    toast(`加载失败：${(err as Error).message}`, 'error');
    console.error(err);
  }
}

function applyMeta(meta: MetaResponse, instances: InstanceRecord[], initial: boolean) {
  files = new Map(meta.files.map((f) => [f.id, f]));
  islands = new Map(meta.islands.map((i) => [i.id, i]));
  stacks = new Map(meta.stacks.map((s) => [s.id, s]));
  edgeCount = meta.edge_count ?? meta.stats?.edges ?? meta.edges.length;
  store = new InstanceStore();
  store.setAll(instances, files, atlas);
  renderer.setInstances(store.data, store.count);
  if (!initial) {
    syncIslandLabels();
    renderIslandList();
    renderInspector();
    renderVersionStrip();
  }
}

async function reloadAll() {
  try {
    const [meta, instances] = await Promise.all([getMeta(), getInstances()]);
    applyMeta(meta, instances, false);
    updateStats();
    toast('图谱已重新载入', 'info');
  } catch (err) {
    toast(`重载失败：${(err as Error).message}`, 'error');
  }
}

function connectWS() {
  if (!wsToken) return;
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const url = `${proto}://${location.host}/ws?token=${encodeURIComponent(wsToken)}`;
  const statusEl = $('conn-status');
  try {
    ws = new WebSocket(url);
  } catch (err) {
    console.warn('[ws] connect failed', err);
    scheduleReconnect();
    return;
  }
  ws.onopen = () => {
    statusEl.classList.add('online');
    statusEl.classList.remove('offline');
    statusEl.querySelector('span')!.textContent = '实时连接';
  };
  ws.onclose = () => {
    statusEl.classList.remove('online');
    statusEl.classList.add('offline');
    statusEl.querySelector('span')!.textContent = '离线';
    scheduleReconnect();
  };
  ws.onerror = () => {
    statusEl.classList.remove('online');
    statusEl.classList.add('offline');
    statusEl.querySelector('span')!.textContent = '离线';
  };
  ws.onmessage = (ev) => {
    try {
      const msg = JSON.parse(ev.data as string);
      handleWsMessage(msg);
    } catch (err) {
      console.warn('[ws] bad message', err);
    }
  };
}

function scheduleReconnect() {
  if (wsReconnectTimer != null) return;
  wsReconnectTimer = window.setTimeout(() => {
    wsReconnectTimer = null;
    connectWS();
  }, 1500);
}

function handleWsMessage(msg: Record<string, unknown>) {
  const type = msg.type as string;
  if (type === 'hello') {
    updateStats();
    return;
  }
  if (type === 'graph_delta') {
    const delta = msg as unknown as GraphDelta;
    const changed = delta.upserted_files.length + delta.removed_file_ids.length;
    if (delta.rescan && changed > 2000) {
      void reloadAll();
      return;
    }
    applyDelta(delta);
    return;
  }
  if (type === 'graph_reloaded') {
    void reloadAll();
    return;
  }
  if (type === 'file_moved') {
    const id = Number(msg.file_id);
    const x = Number(msg.x);
    const y = Number(msg.y);
    const f = files.get(id);
    if (f) {
      f.pos_x = x;
      f.pos_y = y;
      f.is_pinned = true;
      store.setPosition(id, x, y);
      syncInstances();
      if (selectedId === id) renderInspector();
    }
    return;
  }
  if (type === 'island_moved') {
    const id = Number(msg.island_id);
    const x = Number(msg.x);
    const y = Number(msg.y);
    const isl = islands.get(id);
    if (isl) {
      const dx = x - isl.centroid_x;
      const dy = y - isl.centroid_y;
      isl.centroid_x = x;
      isl.centroid_y = y;
      isl.is_pinned = true;
      if (Math.abs(dx) > 0.01 || Math.abs(dy) > 0.01) {
        for (const f of files.values()) {
          if (f.island_id === id) {
            f.pos_x += dx;
            f.pos_y += dy;
            store.setPosition(f.id, f.pos_x, f.pos_y);
          }
        }
        syncInstances();
      }
      if (selectedIslandId === id) renderInspector();
    }
    return;
  }
  if (type === 'pin_updated') {
    if (msg.file_id != null) {
      const f = files.get(Number(msg.file_id));
      if (f) f.is_pinned = Boolean(msg.pinned);
      if (selectedId === Number(msg.file_id)) renderInspector();
    }
    if (msg.island_id != null) {
      const isl = islands.get(Number(msg.island_id));
      if (isl) isl.is_pinned = Boolean(msg.pinned);
      if (selectedIslandId === Number(msg.island_id)) renderInspector();
      renderIslandList();
    }
    return;
  }
  if (type === 'rescan_started') {
    toast('开始局部差量校验…', 'info');
    return;
  }
  if (type === 'rescan_complete') {
    toast(`差量校验完成 · 检查 ${msg.paths ?? 0} 个路径`, 'ok');
    return;
  }
  if (type === 'index_error') {
    toast(`索引错误：${msg.message}`, 'error');
    return;
  }
  if (type === 'lagged') {
    toast('事件流落后，正在重新载入图谱', 'warn');
    void reloadAll();
  }
}

function applyDelta(delta: GraphDelta) {
  for (const id of delta.removed_file_ids) {
    files.delete(id);
    store.remove(id);
    lineageCache.delete(id);
    if (hoveredId === id) hoveredId = null;
    if (selectedId === id) selectedId = null;
  }
  for (const isl of delta.upserted_islands) islands.set(isl.id, isl);
  for (const id of delta.removed_island_ids) {
    islands.delete(id);
    if (selectedIslandId === id) selectedIslandId = null;
  }
  for (const s of delta.upserted_stacks) stacks.set(s.id, s);
  for (const id of delta.removed_stack_ids) stacks.delete(id);
  edgeCount = Math.max(0, edgeCount + delta.added_edges.length - delta.removed_edge_ids.length);

  for (const f of delta.upserted_files) {
    files.set(f.id, f);
    const stack = f.version_stack_id != null ? stacks.get(f.version_stack_id) : undefined;
    const depth = stack ? Math.max(0, stack.member_file_ids.length - 1) : 0;
    const existing = store.get(f.id);
    const rec: InstanceRecord = existing
      ? { ...existing, x: f.pos_x, y: f.pos_y, stackDepth: depth }
      : {
          fileId: f.id,
          x: f.pos_x,
          y: f.pos_y,
          w: CARD_W,
          h: CARD_H,
          uv: atlas.uvForFile(f),
          stackDepth: depth,
          highlight: 0,
        };
    store.upsert(rec, f, atlas);
  }
  for (const s of delta.upserted_stacks) {
    for (const fid of s.member_file_ids) {
      const f = files.get(fid);
      if (f) store.setStackDepth(fid, Math.max(0, s.member_file_ids.length - 1));
    }
  }
  syncInstances();
  syncIslandLabels();
  renderIslandList();
  updateStats();
  renderVersionStrip();
  if (selectedId != null || selectedIslandId != null) renderInspector();
  if (hoveredId != null) {
    const rec = store.get(hoveredId);
    if (rec) showTooltip(rec);
  }
}

function syncInstances() {
  renderer.setInstances(store.data, store.count);
}

function updateStats() {
  const statsEl = $('top-stats');
  const fileCount = files.size;
  const islandCount = islands.size;
  const stackCount = stacks.size;
  statsEl.innerHTML = `
    <span class="stat-chip"><i class="dot blue"></i>${fileCount.toLocaleString()} 文件</span>
    <span class="stat-chip"><i class="dot amber"></i>${islandCount} 岛屿</span>
    <span class="stat-chip"><i class="dot cyan"></i>${stackCount} 版本栈</span>
    <span class="stat-chip"><i class="dot slate"></i>${edgeCount.toLocaleString()} 血缘边</span>`;
  $('island-count').textContent = String(islandCount);
  const backendEl = $('status-backend');
  backendEl.textContent = renderer.backend === 'webgpu' ? `WebGPU · ${atlas.backendLabel}` : 'Canvas2D fallback';
  const vram = renderer.stats.vramBytes || atlas.vramBytes;
  $('status-vram').textContent = `VRAM ${(vram / 1024 / 1024).toFixed(0)} / 384 MB`;
}

function islandColor(id: number): [number, number, number] {
  const idx = [...islands.keys()].indexOf(id);
  return ISLAND_PALETTE[(idx >= 0 ? idx : id) % ISLAND_PALETTE.length];
}

function shortTitle(title: string): string {
  const first = title.split(' / ')[0].trim();
  return first.length > 0 ? first : title;
}

function renderIslandList() {
  const list = $('island-list');
  const sorted = [...islands.values()].sort((a, b) => b.member_count - a.member_count);
  if (sorted.length === 0) {
    list.innerHTML = '<div class="empty-state small"><p>暂无岛屿</p></div>';
    return;
  }
  list.innerHTML = sorted
    .map((isl) => {
      const [r, g, b] = islandColor(isl.id);
      const active = selectedIslandId === isl.id ? 'active' : '';
      return `<button class="island-item ${active}" data-island-id="${isl.id}">
        <span class="island-swatch" style="background:rgb(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(b * 255)})"></span>
        <span class="island-info">
          <span class="island-title">${escapeHtml(shortTitle(isl.inferred_title))}${isl.is_pinned ? ' <i class="pin-dot">●</i>' : ''}</span>
          <span class="island-meta">${isl.member_count} 文件 · ${isl.keywords.slice(0, 3).map(escapeHtml).join(' / ') || '未标注'}</span>
        </span>
        <span class="island-arrow">›</span>
      </button>`;
    })
    .join('');
}

function syncIslandLabels() {
  const existing = new Set(islandLabelEls.keys());
  for (const id of islands.keys()) {
    existing.delete(id);
    if (!islandLabelEls.has(id)) {
      const el = document.createElement('button');
      el.className = 'island-label';
      el.dataset.islandId = String(id);
      islandLabelsEl.appendChild(el);
      islandLabelEls.set(id, el);
    }
  }
  for (const id of existing) {
    islandLabelEls.get(id)?.remove();
    islandLabelEls.delete(id);
  }
}

function updateLabels(now: number) {
  for (const [id, el] of islandLabelEls) {
    const isl = islands.get(id);
    if (!isl) {
      el.style.display = 'none';
      continue;
    }
    const [sx, sy] = camera.worldToScreen(isl.centroid_x, isl.centroid_y - isl.bounding_radius * 0.55);
    if (sx < -200 || sx > camera.width + 200 || sy < -100 || sy > camera.height + 100) {
      el.style.display = 'none';
      continue;
    }
    el.style.display = 'flex';
    el.style.transform = `translate(${sx.toFixed(1)}px, ${sy.toFixed(1)}px) translate(-50%, -50%)`;
    const [r, g, b] = islandColor(id);
    const active = selectedIslandId === id ? 'active' : hoveredIslandId === id ? 'hover' : '';
    el.className = `island-label ${active}`;
    el.innerHTML = `<span class="island-label-dot" style="background:rgb(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(b * 255)})"></span><span class="island-label-name">${escapeHtml(shortTitle(isl.inferred_title))}</span><span class="island-label-count">${isl.member_count}</span>${isl.is_pinned ? '<span class="island-label-pin">●</span>' : ''}`;
  }

  if (now - lastLabelUpdate < 120) return;
  lastLabelUpdate = now;
  const show = camera.zoom >= 0.85;
  if (!show) {
    if (cardLabelsVisible) {
      cardLabelsEl.innerHTML = '';
      cardLabelsVisible = false;
    }
    return;
  }
  const bounds = camera.visibleBounds(40);
  const visible: InstanceRecord[] = [];
  for (let i = 0; i < store.count; i++) {
    const r = store.records[i];
    if (r.x + r.w < bounds.minX || r.x > bounds.maxX || r.y + r.h < bounds.minY || r.y > bounds.maxY) continue;
    visible.push(r);
    if (visible.length > 220) break;
  }
  if (visible.length > 220) {
    if (cardLabelsVisible) {
      cardLabelsEl.innerHTML = '';
      cardLabelsVisible = false;
    }
    return;
  }
  cardLabelsVisible = true;
  cardLabelsEl.innerHTML = visible
    .map((r) => {
      const f = files.get(r.fileId);
      if (!f) return '';
      const [sx, sy] = camera.worldToScreen(r.x + r.w / 2, r.y + r.h + 4);
      const active = selectedId === f.id ? 'active' : hoveredId === f.id ? 'hover' : '';
      return `<button class="card-label ${active}" data-file-id="${f.id}" style="transform:translate(${sx.toFixed(1)}px, ${sy.toFixed(1)}px) translate(-50%, 0)">${escapeHtml(f.file_name)}</button>`;
    })
    .join('');
}

function updateMinimap(now: number) {
  if (now - lastMinimapUpdate < 140) return;
  lastMinimapUpdate = now;
  const ctx = minimap.getContext('2d');
  if (!ctx) return;
  const w = minimap.width;
  const h = minimap.height;
  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = 'rgba(6,12,24,0.86)';
  ctx.fillRect(0, 0, w, h);
  const b = store.bounds();
  const pad = 80;
  const minX = b.minX - pad;
  const minY = b.minY - pad;
  const maxX = b.maxX + pad;
  const maxY = b.maxY + pad;
  const sx = w / Math.max(1, maxX - minX);
  const sy = h / Math.max(1, maxY - minY);
  const s = Math.min(sx, sy);
  const ox = (w - (maxX - minX) * s) / 2;
  const oy = (h - (maxY - minY) * s) / 2;
  const mapX = (x: number) => (x - minX) * s + ox;
  const mapY = (y: number) => (y - minY) * s + oy;

  for (const isl of islands.values()) {
    const [r, g, bl] = islandColor(isl.id);
    ctx.fillStyle = `rgba(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(bl * 255)},0.28)`;
    ctx.strokeStyle = `rgba(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(bl * 255)},0.85)`;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.arc(mapX(isl.centroid_x), mapY(isl.centroid_y), Math.min(18, Math.max(4, isl.bounding_radius * s * 0.35)), 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
  }
  const [vx0, vy0] = camera.screenToWorld(0, 0);
  const [vx1, vy1] = camera.screenToWorld(camera.width, camera.height);
  ctx.strokeStyle = 'rgba(255,255,255,0.75)';
  ctx.lineWidth = 1.2;
  ctx.strokeRect(mapX(vx0), mapY(vy0), Math.max(2, (vx1 - vx0) * s), Math.max(2, (vy1 - vy0) * s));
}

function renderLoop(now: number) {
  const dt = now - lastFrame;
  lastFrame = now;
  fpsFrames++;
  fpsAccum += dt;
  if (fpsAccum >= 500) {
    fpsValue = (fpsFrames * 1000) / fpsAccum;
    frameMsValue = fpsAccum / fpsFrames;
    fpsFrames = 0;
    fpsAccum = 0;
    $('status-fps').textContent = `${fpsValue.toFixed(0)} fps · ${frameMsValue.toFixed(1)} ms`;
    const vram = renderer.stats.vramBytes || atlas.vramBytes;
    $('status-vram').textContent = `VRAM ${(vram / 1024 / 1024).toFixed(0)} / 384 MB`;
  }
  camera.update();
  updateHover();
  const overlay = buildOverlay();
  renderer.setOverlay(overlay.vertices, overlay.count);
  renderer.render(camera, now);
  updateLabels(now);
  updateMinimap(now);
  if (now - lastStatusUpdate > 100) {
    lastStatusUpdate = now;
    $('status-zoom').textContent = `${(camera.zoom * 100).toFixed(0)}%`;
  }
  requestAnimationFrame(renderLoop);
}

function buildOverlay(): { vertices: Float32Array; count: number } {
  const b = new OverlayBuilder();
  const zoom = camera.zoom;
  const islandList = [...islands.values()];
  for (const isl of islandList) {
    const [r, g, bl] = islandColor(isl.id);
    const selected = selectedIslandId === isl.id;
    const hovered = hoveredIslandId === isl.id;
    const fillA = selected ? 0.075 : hovered ? 0.05 : 0.022;
    const lineA = selected ? 0.68 : hovered ? 0.42 : 0.15;
    const fill: [number, number, number, number] = [r, g, bl, fillA];
    const line: [number, number, number, number] = [r, g, bl, lineA];
    const poly = isl.boundary_polygon;
    if (poly.length >= 3) {
      b.polygon(poly, fill);
      const closed = [...poly, poly[0]];
      b.polyline(closed, Math.max(1.2, 1.6 / zoom), line);
    } else {
      b.circle(isl.centroid_x, isl.centroid_y, isl.bounding_radius, fill, 32);
      const pts: [number, number][] = [];
      for (let i = 0; i <= 32; i++) {
        const a = (i / 32) * Math.PI * 2;
        pts.push([isl.centroid_x + Math.cos(a) * isl.bounding_radius, isl.centroid_y + Math.sin(a) * isl.bounding_radius]);
      }
      b.polyline(pts, Math.max(1.2, 1.6 / zoom), line);
    }
  }

  if (currentLineage && hoveredId != null) {
    const source = files.get(hoveredId);
    const srcRec = store.get(hoveredId);
    if (source && srcRec) {
      const sx = srcRec.x + srcRec.w / 2;
      const sy = srcRec.y + srcRec.h / 2;
      const drawGroup = (neighbors: LineageView['upstream'], color: [number, number, number], curveSign: number) => {
        const limit = Math.min(neighbors.length, 28);
        for (let i = 0; i < limit; i++) {
          const n = neighbors[i];
          const rec = store.get(n.file.id);
          if (!rec) continue;
          const tx = rec.x + rec.w / 2;
          const ty = rec.y + rec.h / 2;
          const dx = tx - sx;
          const dy = ty - sy;
          const dist = Math.hypot(dx, dy);
          if (dist < 1) continue;
          const nx = -dy / dist;
          const ny = dx / dist;
          const bend = Math.min(180, dist * 0.22) * curveSign;
          const c1x = sx + dx * 0.32 + nx * bend;
          const c1y = sy + dy * 0.32 + ny * bend;
          const c2x = sx + dx * 0.68 + nx * bend;
          const c2y = sy + dy * 0.68 + ny * bend;
          const pts: [number, number][] = [];
          const steps = 22;
          for (let s = 0; s <= steps; s++) {
            const t = s / steps;
            const mt = 1 - t;
            const x = mt * mt * mt * sx + 3 * mt * mt * t * c1x + 3 * mt * t * t * c2x + t * t * t * tx;
            const y = mt * mt * mt * sy + 3 * mt * mt * t * c1y + 3 * mt * t * t * c2y + t * t * t * ty;
            pts.push([x, y]);
          }
          const glow: [number, number, number, number] = [color[0], color[1], color[2], 0.11];
          const core: [number, number, number, number] = [color[0], color[1], color[2], 0.9];
          b.polyline(pts, Math.max(4, 8 / zoom), glow);
          b.polyline(pts, Math.max(1.4, 2.2 / zoom), core);
          const end = pts[pts.length - 1];
          const prev = pts[pts.length - 3];
          const ang = Math.atan2(end[1] - prev[1], end[0] - prev[0]);
          const size = Math.max(5, 9 / zoom);
          const a1 = ang + Math.PI * 0.82;
          const a2 = ang - Math.PI * 0.82;
          b.tri(
            end[0],
            end[1],
            end[0] + Math.cos(a1) * size,
            end[1] + Math.sin(a1) * size,
            end[0] + Math.cos(a2) * size,
            end[1] + Math.sin(a2) * size,
            core,
          );
          b.circle(tx, ty, Math.max(2.5, 4.5 / zoom), [color[0], color[1], color[2], 0.95], 12);
        }
      };
      drawGroup(currentLineage.upstream, [0.96, 0.62, 0.04], 1);
      drawGroup(currentLineage.downstream, [0.02, 0.71, 0.83], -1);
    }
  }
  return b.finish();
}

function updateHover() {
  if (quicklook?.isOpen || dragging) {
    if (hoveredId != null) void setHover(null);
    return;
  }
  if (!mouse.inside) {
    if (hoveredId != null) void setHover(null);
    hoveredIslandId = null;
    return;
  }
  const [wx, wy] = camera.screenToWorld(mouse.x, mouse.y);
  const rec = store.hitTest(wx, wy);
  if (rec) {
    hoveredIslandId = null;
    if (hoveredId !== rec.fileId) void setHover(rec.fileId);
    else positionTooltip();
    return;
  }
  if (hoveredId != null) void setHover(null);
  let found: ClusterIsland | null = null;
  for (const isl of islands.values()) {
    if (pointInPolygon(wx, wy, isl.boundary_polygon)) {
      found = isl;
      break;
    }
    if (Math.hypot(wx - isl.centroid_x, wy - isl.centroid_y) < isl.bounding_radius * 0.9) {
      found = isl;
    }
  }
  hoveredIslandId = found?.id ?? null;
}

function pointInPolygon(x: number, y: number, poly: [number, number][]): boolean {
  if (poly.length < 3) return false;
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const xi = poly[i][0];
    const yi = poly[i][1];
    const xj = poly[j][0];
    const yj = poly[j][1];
    const intersect = yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi + 1e-12) + xi;
    if (intersect) inside = !inside;
  }
  return inside;
}

async function setHover(id: number | null) {
  if (hoveredId === id) return;
  hoveredId = id;
  if (id == null) {
    currentLineage = null;
    applyHighlights();
    hideTooltip();
    renderVersionStrip();
    $('status-hover').textContent = '就绪';
    return;
  }
  const rec = store.get(id);
  const file = files.get(id);
  if (!rec || !file) return;
  applyHighlights();
  showTooltip(rec);
  renderVersionStrip();
  $('status-hover').textContent = `${file.file_name} · ${kindLabel(file.kind)} · ${formatBytes(file.size_bytes)}`;
  let view = lineageCache.get(id);
  if (!view) {
    try {
      view = await getLineage(id);
      lineageCache.set(id, view);
    } catch {
      return;
    }
  }
  if (hoveredId !== id) return;
  currentLineage = view;
  applyHighlights();
}

function applyHighlights() {
  const desired = new Map<number, number>();
  if (selectedId != null) desired.set(selectedId, 4);
  if (hoveredId != null) desired.set(hoveredId, HIGHLIGHT_HOVER);
  if (currentLineage) {
    for (const n of currentLineage.upstream) {
      if (!desired.has(n.file.id)) desired.set(n.file.id, HIGHLIGHT_ANCESTOR);
    }
    for (const n of currentLineage.downstream) {
      if (!desired.has(n.file.id)) desired.set(n.file.id, HIGHLIGHT_DESCENDANT);
    }
  }
  const all = new Set<number>([...highlightedIds, ...desired.keys()]);
  for (const id of all) {
    const state = desired.get(id) ?? HIGHLIGHT_NONE;
    store.setHighlight(id, state);
  }
  highlightedIds = new Set(desired.keys());
  syncInstances();
}

function showTooltip(rec: InstanceRecord) {
  const f = files.get(rec.fileId);
  if (!f) return;
  const isl = islands.get(f.island_id);
  const stack = f.version_stack_id != null ? stacks.get(f.version_stack_id) : undefined;
  tooltipEl.innerHTML = `
    <div class="tt-title"><span class="tt-dot kind-${f.kind}"></span>${escapeHtml(f.file_name)}</div>
    <div class="tt-meta">${kindLabel(f.kind)} · ${formatBytes(f.size_bytes)} · ${formatTime(f.modified_at_ms)}</div>
    <div class="tt-meta">${isl ? escapeHtml(isl.inferred_title) : '未归属岛屿'}${stack ? ` · 版本栈 ×${stack.member_file_ids.length}` : ''}${f.is_pinned ? ' · 已钉死' : ''}</div>
    <div class="tt-hint">点击检视 · Space 穿透预览</div>`;
  tooltipEl.classList.remove('hidden');
  positionTooltip();
}

function positionTooltip() {
  if (tooltipEl.classList.contains('hidden')) return;
  const pad = 16;
  const rect = tooltipEl.getBoundingClientRect();
  let x = mouse.x + 18;
  let y = mouse.y + 18;
  if (x + rect.width > window.innerWidth - pad) x = mouse.x - rect.width - 14;
  if (y + rect.height > window.innerHeight - pad) y = mouse.y - rect.height - 14;
  tooltipEl.style.left = `${Math.max(pad, x)}px`;
  tooltipEl.style.top = `${Math.max(pad, y)}px`;
}

function hideTooltip() {
  tooltipEl.classList.add('hidden');
}

async function selectFile(id: number | null) {
  selectedId = id;
  selectedIslandId = null;
  if (id == null) {
    currentLineage = null;
    applyHighlights();
    renderInspector();
    renderIslandList();
    renderVersionStrip();
    return;
  }
  let view: LineageView | null = lineageCache.get(id) ?? null;
  if (!view) {
    try {
      view = await getLineage(id);
      lineageCache.set(id, view);
    } catch {
      view = null;
    }
  }
  if (selectedId !== id) return;
  currentLineage = view;
  applyHighlights();
  renderInspector();
  renderIslandList();
  renderVersionStrip();
}

function selectIsland(id: number | null) {
  selectedIslandId = id;
  selectedId = null;
  currentLineage = null;
  applyHighlights();
  renderInspector();
  renderIslandList();
  renderVersionStrip();
}

function focusFile(id: number) {
  const f = files.get(id);
  if (!f) return;
  camera.animateTo(f.pos_x + CARD_W / 2, f.pos_y + CARD_H / 2, Math.max(camera.zoom, 1.25), 420);
}

function focusIsland(id: number) {
  const isl = islands.get(id);
  if (!isl) return;
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const f of files.values()) {
    if (f.island_id !== id) continue;
    minX = Math.min(minX, f.pos_x);
    minY = Math.min(minY, f.pos_y);
    maxX = Math.max(maxX, f.pos_x + CARD_W);
    maxY = Math.max(maxY, f.pos_y + CARD_H);
  }
  if (!Number.isFinite(minX)) {
    minX = isl.centroid_x - isl.bounding_radius;
    minY = isl.centroid_y - isl.bounding_radius;
    maxX = isl.centroid_x + isl.bounding_radius;
    maxY = isl.centroid_y + isl.bounding_radius;
  }
  camera.fitBounds({ minX, minY, maxX, maxY }, 180);
}

function fitAll() {
  camera.fitBounds(store.bounds(), 150);
}

function renderInspector() {
  if (selectedId != null) {
    const f = files.get(selectedId);
    if (!f) {
      selectedId = null;
      renderInspector();
      return;
    }
    const isl = islands.get(f.island_id);
    const stack = f.version_stack_id != null ? stacks.get(f.version_stack_id) : undefined;
    const view = lineageCache.get(f.id) ?? (currentLineage?.file.id === f.id ? currentLineage : null);
    inspectorKind.textContent = kindLabel(f.kind);
    inspectorKind.className = `badge kind-badge kind-${f.kind}`;
    const [r, g, b] = islandColor(f.island_id);
    const stackMembers = stack ? stack.member_file_ids.map((id) => files.get(id)).filter(Boolean) as FileMeta[] : [];
    inspectorBody.innerHTML = `
      <div class="insp-file-head">
        <div class="insp-icon kind-${f.kind}">${escapeHtml((f.extension || 'file').slice(0, 4).toUpperCase())}</div>
        <div class="insp-title">
          <h3 title="${escapeHtml(f.file_name)}">${escapeHtml(f.file_name)}</h3>
          <div class="insp-path" title="${escapeHtml(f.uri)}">${escapeHtml(f.uri)}</div>
        </div>
      </div>
      <div class="insp-actions">
        <button class="btn accent" data-action="quicklook">穿透预览 <kbd>Space</kbd></button>
        <button class="btn ghost" data-action="focus-file">定位</button>
        <button class="btn ghost" data-action="open">打开原文件</button>
        ${f.kind === 'pdf' ? '<button class="btn ghost" data-action="pdfdecomp">PdfDecomp 修订</button>' : ''}
        <button class="btn ghost" data-action="${f.is_pinned ? 'unpin-file' : 'pin-file'}">${f.is_pinned ? '解除钉死' : '钉死位置'}</button>
        <button class="btn ghost" data-action="copy-uri">复制 URI</button>
      </div>
      <div class="insp-grid">
        <div><span>大小</span><strong>${formatBytes(f.size_bytes)}</strong></div>
        <div><span>修改时间</span><strong>${formatTime(f.modified_at_ms)}</strong></div>
        <div><span>类型</span><strong>${kindLabel(f.kind)} · .${escapeHtml(f.extension || '—')}</strong></div>
        <div><span>状态</span><strong>${f.is_pinned ? '已钉死' : '自由布局'}${f.archived ? ' · 已归档' : ''}</strong></div>
      </div>
      <div class="insp-section">
        <div class="insp-section-title">所属岛屿</div>
        <button class="insp-island-link" data-island-id="${f.island_id}">
          <span class="island-swatch" style="background:rgb(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(b * 255)})"></span>
          <span>${isl ? escapeHtml(isl.inferred_title) : '未归属'}</span>
          <span class="muted">${isl ? `${isl.member_count} 文件` : ''}</span>
        </button>
      </div>
      ${stack ? `
        <div class="insp-section">
          <div class="insp-section-title">版本栈 · ${escapeHtml(stack.stem_title)} <span class="muted">${stackMembers.length} 个版本</span></div>
          <div class="insp-stack-list">
            ${stackMembers.map((m, i) => `<button class="insp-stack-item ${m.id === f.id ? 'active' : ''}" data-file-id="${m.id}">
              <span class="vtag">v${i + 1}</span>
              <span class="vname">${escapeHtml(m.file_name)}</span>
              <span class="vsize">${formatBytes(m.size_bytes)}</span>
              ${m.id === stack.head_file_id ? '<span class="head-tag">HEAD</span>' : ''}
            </button>`).join('')}
          </div>
          <div class="insp-stack-actions">
            <button class="btn ghost small" data-action="quicklook">胶片条预览</button>
            <button class="btn ghost small" data-action="archive">归档旧版本</button>
            ${stackMembers.length > 1 ? '<button class="btn ghost small" data-action="detach-from-stack" title="如果该文件被误归入版本栈，可将其分离为独立版本栈">从版本栈分离</button>' : ''}
          </div>
        </div>
      ` : ''}
      <div class="insp-section">
        <div class="insp-section-title">血缘关系 <span class="muted">${view ? `${view.upstream.length} 上游 · ${view.downstream.length} 下游` : '解析中…'}</span></div>
        ${view ? renderLineageSection('上游祖先', view.upstream, 'up') : '<div class="insp-loading">正在解析血缘…</div>'}
        ${view ? renderLineageSection('下游子孙', view.downstream, 'down') : ''}
      </div>
      <div class="insp-section">
        <div class="insp-section-title">关键词</div>
        <div class="chip-row">${(view?.file ? [] : []).join('')}${f.extension ? `<span class="chip">.${escapeHtml(f.extension)}</span>` : ''}<span class="chip">${escapeHtml(f.kind)}</span><span class="chip">${f.size_bytes} B</span></div>
      </div>`;
    if (!view) {
      void ensureLineage(f.id);
    }
    return;
  }

  if (selectedIslandId != null) {
    const isl = islands.get(selectedIslandId);
    if (!isl) {
      selectedIslandId = null;
      renderInspector();
      return;
    }
    inspectorKind.textContent = '项目岛屿';
    inspectorKind.className = 'badge muted';
    const [r, g, b] = islandColor(isl.id);
    const members = [...files.values()].filter((f) => f.island_id === isl.id).sort((a, b) => b.modified_at_ms - a.modified_at_ms);
    inspectorBody.innerHTML = `
      <div class="insp-island-head">
        <span class="island-swatch big" style="background:rgb(${Math.round(r * 255)},${Math.round(g * 255)},${Math.round(b * 255)})"></span>
        <div>
          <h3>${escapeHtml(shortTitle(isl.inferred_title))}</h3>
          <div class="insp-path">${escapeHtml(isl.inferred_title)} · ${isl.member_count} 个文件 · ${isl.is_pinned ? '已钉死' : '自由布局'}</div>
        </div>
      </div>
      <div class="insp-actions">
        <button class="btn accent" data-action="focus-island">适配岛屿</button>
        <button class="btn ghost" data-action="export-island">导出项目包</button>
        <button class="btn ghost" data-action="${isl.is_pinned ? 'unpin-island' : 'pin-island'}">${isl.is_pinned ? '解除钉死' : '钉死岛屿'}</button>
      </div>
      <div class="insp-grid">
        <div><span>质心</span><strong>${isl.centroid_x.toFixed(0)}, ${isl.centroid_y.toFixed(0)}</strong></div>
        <div><span>半径</span><strong>${isl.bounding_radius.toFixed(0)} px</strong></div>
        <div><span>成员</span><strong>${isl.member_count}</strong></div>
        <div><span>状态</span><strong>${isl.is_pinned ? '已钉死' : '自由布局'}</strong></div>
      </div>
      <div class="insp-section">
        <div class="insp-section-title">语义关键词</div>
        <div class="chip-row">${isl.keywords.map((k) => `<span class="chip">${escapeHtml(k)}</span>`).join('') || '<span class="muted">无</span>'}</div>
      </div>
      <div class="insp-section">
        <div class="insp-section-title">最近文件 <span class="muted">${members.length} 个</span></div>
        <div class="insp-member-list">
          ${members.slice(0, 12).map((m) => `<button class="insp-member" data-file-id="${m.id}">
            <span class="tt-dot kind-${m.kind}"></span>
            <span class="mname">${escapeHtml(m.file_name)}</span>
            <span class="mmeta">${formatBytes(m.size_bytes)}</span>
          </button>`).join('')}
        </div>
      </div>`;
    return;
  }

  inspectorKind.textContent = '未选择';
  inspectorKind.className = 'badge muted';
  inspectorBody.innerHTML = `
    <div class="empty-state">
      <div class="empty-orbit"></div>
      <p>悬停卡片点亮血缘光弧</p>
      <small>点击卡片查看详情，按 Space 原位穿透预览</small>
    </div>`;
}

function renderLineageSection(title: string, neighbors: LineageView['upstream'], dir: 'up' | 'down') {
  if (neighbors.length === 0) {
    return `<div class="lineage-group"><div class="lineage-group-title">${title}</div><div class="muted small">暂无</div></div>`;
  }
  const shown = neighbors.slice(0, 10);
  return `<div class="lineage-group">
    <div class="lineage-group-title"><i class="dot ${dir === 'up' ? 'amber' : 'cyan'}"></i>${title} <span class="muted">${neighbors.length}</span></div>
    ${shown.map((n) => {
      const color = RELATION_COLORS[n.edge.relation_type] ?? '#94a3b8';
      return `<button class="lineage-item" data-file-id="${n.file.id}" title="${escapeHtml(n.edge.evidence_detail)}">
        <span class="lineage-rel" style="color:${color};border-color:${color}44;background:${color}14">${RELATION_LABELS[n.edge.relation_type] ?? n.edge.relation_type}</span>
        <span class="lineage-name">${escapeHtml(n.file.file_name)}</span>
        <span class="lineage-conf">${Math.round(n.edge.confidence * 100)}%</span>
      </button>`;
    }).join('')}
    ${neighbors.length > shown.length ? `<div class="muted small">另有 ${neighbors.length - shown.length} 条…</div>` : ''}
  </div>`;
}

async function ensureLineage(id: number) {
  if (lineageCache.has(id)) return;
  try {
    const view = await getLineage(id);
    lineageCache.set(id, view);
    if (selectedId === id) {
      currentLineage = view;
      applyHighlights();
      renderInspector();
    }
  } catch {
    // ignore
  }
}

function renderVersionStrip() {
  const id = hoveredId ?? selectedId;
  if (id == null) {
    versionStripEl.classList.add('hidden');
    return;
  }
  const f = files.get(id);
  if (!f || f.version_stack_id == null) {
    versionStripEl.classList.add('hidden');
    return;
  }
  const stack = stacks.get(f.version_stack_id);
  if (!stack || stack.member_file_ids.length < 2) {
    versionStripEl.classList.add('hidden');
    return;
  }
  const members = stack.member_file_ids.map((mid) => files.get(mid)).filter(Boolean) as FileMeta[];
  versionStripEl.classList.remove('hidden');
  versionStripEl.innerHTML = `
    <div class="vs-head"><span class="vs-label">版本胶片条</span><span class="vs-title">${escapeHtml(stack.stem_title)}</span><span class="vs-count">${members.length} 版本</span></div>
    <div class="vs-chips">
      ${members.map((m, i) => `<button class="vs-chip ${m.id === f.id ? 'active' : ''}" data-file-id="${m.id}" title="${escapeHtml(m.file_name)}">
        <span class="vs-index">v${i + 1}</span>
        <span class="vs-name">${escapeHtml(m.file_name)}</span>
        <span class="vs-size">${formatBytes(m.size_bytes)}</span>
        ${m.id === stack.head_file_id ? '<span class="vs-head-tag">HEAD</span>' : ''}
      </button>`).join('')}
      <button class="vs-diff-btn" data-diff-stack="${stack.id}" title="GPU 卷帘门 Diff">◐ Diff</button>
    </div>`;
}

function showContextMenu(x: number, y: number, rec: InstanceRecord | null, isl: ClusterIsland | null) {
  contextTarget = {};
  const items: string[] = [];
  if (rec) {
    const f = files.get(rec.fileId);
    if (!f) return;
    contextTarget.fileId = f.id;
    const stack = f.version_stack_id != null ? stacks.get(f.version_stack_id) : undefined;
    items.push(`<button class="ctx-item" data-ctx="quicklook"><span>穿透预览</span><kbd>Space</kbd></button>`);
    items.push(`<button class="ctx-item" data-ctx="open"><span>打开原文件</span></button>`);
    items.push(`<button class="ctx-item" data-ctx="focus"><span>定位到卡片</span></button>`);
    items.push(`<div class="ctx-sep"></div>`);
    items.push(`<button class="ctx-item" data-ctx="${f.is_pinned ? 'unpin-file' : 'pin-file'}"><span>${f.is_pinned ? '解除钉死' : '钉死位置'}</span></button>`);
    if (stack && stack.member_file_ids.length > 1) {
      items.push(`<button class="ctx-item" data-ctx="archive"><span>归档旧版本</span></button>`);
      items.push(`<button class="ctx-item" data-ctx="diff"><span>GPU 卷帘门 Diff</span></button>`);
    }
    if (f.kind === 'pdf') {
      items.push(`<button class="ctx-item" data-ctx="pdfdecomp"><span>PdfDecomp 修订</span></button>`);
    }
    items.push(`<div class="ctx-sep"></div>`);
    items.push(`<button class="ctx-item" data-ctx="export-island"><span>导出所属岛屿拓扑</span></button>`);
    items.push(`<button class="ctx-item" data-ctx="copy-uri"><span>复制 URI</span></button>`);
  } else if (isl) {
    contextTarget.islandId = isl.id;
    items.push(`<button class="ctx-item" data-ctx="focus-island"><span>适配岛屿</span></button>`);
    items.push(`<button class="ctx-item" data-ctx="export-island"><span>导出项目包</span></button>`);
    items.push(`<button class="ctx-item" data-ctx="${isl.is_pinned ? 'unpin-island' : 'pin-island'}"><span>${isl.is_pinned ? '解除钉死' : '钉死岛屿'}</span></button>`);
  } else {
    return;
  }
  contextMenuEl.innerHTML = items.join('');
  contextMenuEl.classList.remove('hidden');
  const rect = contextMenuEl.getBoundingClientRect();
  const px = Math.min(x, window.innerWidth - rect.width - 12);
  const py = Math.min(y, window.innerHeight - rect.height - 12);
  contextMenuEl.style.left = `${Math.max(8, px)}px`;
  contextMenuEl.style.top = `${Math.max(8, py)}px`;
}

function hideContextMenu() {
  contextMenuEl.classList.add('hidden');
}

async function handleContextAction(action: string) {
  const { fileId, islandId } = contextTarget;
  hideContextMenu();
  if (action === 'quicklook' && fileId != null) {
    await quicklook.open(fileId);
    return;
  }
  if (action === 'open' && fileId != null) {
    await openExternal(fileId);
    return;
  }
  if (action === 'focus' && fileId != null) {
    await selectFile(fileId);
    focusFile(fileId);
    return;
  }
  if (action === 'pin-file' && fileId != null) {
    await pinFile(fileId, true);
    return;
  }
  if (action === 'unpin-file' && fileId != null) {
    await pinFile(fileId, false);
    return;
  }
  if (action === 'archive' && fileId != null) {
    await archiveFileStack(fileId);
    return;
  }
  if (action === 'diff' && fileId != null) {
    const f = files.get(fileId);
    if (f?.version_stack_id != null) {
      const stack = stacks.get(f.version_stack_id);
      if (stack) {
        await quicklook.open(stack.head_file_id, { stack, members: stack.member_file_ids.map((id) => files.get(id)).filter(Boolean) as FileMeta[] });
        quicklook.triggerDiff();
      }
    }
    return;
  }
  if (action === 'pdfdecomp' && fileId != null) {
    await openPdfDecomp(fileId);
    return;
  }
  if (action === 'copy-uri' && fileId != null) {
    const f = files.get(fileId);
    if (f) {
      await navigator.clipboard.writeText(f.uri).catch(() => undefined);
      toast('已复制 URI', 'ok');
    }
    return;
  }
  if (action === 'export-island') {
    const targetIsland = islandId ?? (fileId != null ? files.get(fileId)?.island_id : undefined);
    if (targetIsland != null) await exportIsland(targetIsland);
    return;
  }
  if (action === 'focus-island' && islandId != null) {
    selectIsland(islandId);
    focusIsland(islandId);
    return;
  }
  if (action === 'pin-island' && islandId != null) {
    await pinIsland(islandId, true);
    return;
  }
  if (action === 'unpin-island' && islandId != null) {
    await pinIsland(islandId, false);
  }
}

async function openExternal(id: number) {
  try {
    await postJson('/api/open', { file_id: id });
    toast('已调用系统默认应用打开', 'ok');
  } catch (err) {
    toast(`打开失败：${(err as Error).message}`, 'error');
  }
}

async function openPdfDecomp(id: number) {
  try {
    const info = await getPdfDecompUrl(id);
    if (info.url) {
      window.open(info.url, '_blank', 'noopener');
      toast('已打开 PdfDecomp 修订工作台', 'ok');
    } else {
      toast('PdfDecomp 未配置', 'warn');
    }
  } catch (err) {
    toast(`PdfDecomp 不可用：${(err as Error).message}`, 'warn');
  }
}

async function archiveFileStack(fileId: number) {
  const f = files.get(fileId);
  if (!f || f.version_stack_id == null) {
    toast('该文件没有版本栈', 'warn');
    return;
  }
  await openArchivePreview(f.version_stack_id);
}

async function openArchivePreview(stackId: number) {
  const host = $('archive-preview');
  archivePreview = null;
  archivePreviewError = '';
  archivePreviewBusy = false;
  rememberModalFocus('btn-archive-history');
  host.classList.remove('hidden');
  renderArchivePreview();
  focusModal(host);
  try {
    archivePreview = await getArchivePreview(stackId);
    renderArchivePreview();
    focusModal(host);
  } catch (err) {
    archivePreviewError = (err as Error).message;
    renderArchivePreview();
    focusModal(host);
  }
}

function renderArchivePreview() {
  const host = $('archive-preview');
  const body = host.querySelector<HTMLElement>('#archive-preview-body');
  if (!body) return;
  if (archivePreviewError) {
    body.innerHTML = `<div class="archive-empty">无法生成归档预览：${escapeHtml(archivePreviewError)}</div><div class="archive-preview-actions"><button class="archive-cancel" data-archive-preview-close>关闭</button></div>`;
    return;
  }
  if (!archivePreview) {
    body.innerHTML = '<div class="archive-empty">正在计算归档差异…</div>';
    return;
  }
  const p = archivePreview;
  const moves = p.moves
    .map(
      (m) => `<div class="archive-preview-move">
        <span class="name" title="${escapeHtml(m.file_name)}">${escapeHtml(m.file_name)}</span>
        <span class="size">${formatBytes(m.size_bytes)}</span>
        ${m.exists ? '' : '<span class="archive-preview-badge">文件缺失</span>'}
        <div class="archive-preview-paths"><span class="orig" title="${escapeHtml(m.original_path)}">${escapeHtml(m.original_path)}</span><span class="target" title="${escapeHtml(m.target_path)}">→ ${escapeHtml(m.target_path)}</span></div>
      </div>`,
    )
    .join('');
  const blocked = archivePreviewBusy || p.moves.some((m) => !m.exists);
  body.innerHTML = `<div class="archive-detail-grid archive-preview-summary">
      <div><span>版本栈</span><strong>${escapeHtml(p.stem_title)}</strong></div>
      <div><span>将归档旧版本</span><strong>${p.total_files} 个</strong></div>
      <div><span>总大小</span><strong>${formatBytes(p.total_bytes)}</strong></div>
      <div><span>HEAD 保持原位</span><strong title="${escapeHtml(p.head_path)}">${escapeHtml(p.head_path.split(/[\\/]/).pop() || p.head_path)}</strong></div>
    </div>
    <div class="archive-preview-list">${moves}</div>
    <div class="archive-preview-actions">
      <button class="archive-cancel" data-archive-preview-close>取消</button>
      <button class="archive-restore" data-archive-preview-confirm="${p.stack_id}" ${blocked ? 'disabled' : ''}>${archivePreviewBusy ? '归档中…' : `确认归档 ${p.total_files} 个旧版本`}</button>
    </div>`;
}

async function confirmArchivePreview(stackId: number) {
  if (archivePreviewBusy) return;
  archivePreviewBusy = true;
  renderArchivePreview();
  const ok = await archiveStack(stackId);
  archivePreviewBusy = false;
  if (ok) closeArchivePreview();
  else renderArchivePreview();
}

async function archiveStack(stackId: number): Promise<boolean> {
  try {
    const res = await postJson<{ transaction: { id: number; archived_count?: number } }>('/api/archive', { stack_id: stackId });
    toast(`已归档旧版本 · 事务 #${res.transaction?.id ?? '?'}（原始文件零改动）`, 'ok');
    return true;
  } catch (err) {
    toast(`归档失败：${(err as Error).message}`, 'error');
    return false;
  }
}

function archiveExtensionSummary(tx: ArchiveTransaction): string {
  const counts = new Map<string, number>();
  for (const m of tx.moves) {
    const name = m.original_path.split(/[\\/]/).pop() || m.original_path;
    const dot = name.lastIndexOf('.');
    const ext = dot > 0 ? name.slice(dot).toLowerCase() : '无扩展名';
    counts.set(ext, (counts.get(ext) || 0) + 1);
  }
  return [...counts.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([ext, n]) => `${ext} ×${n}`).join(' · ');
}

function archiveSummaryText(tx: ArchiveTransaction): string {
  return [
    `LineageFS 归档事务 #${tx.id}`,
    `状态: ${tx.status}`,
    `类型: ${tx.kind}`,
    `备注: ${tx.note || '无'}`,
    `创建: ${formatTime(tx.created_at_ms)}`,
    `还原: ${tx.restored_at_ms ? formatTime(tx.restored_at_ms) : '未还原'}`,
    `文件数: ${tx.moves.length}`,
    `扩展名: ${archiveExtensionSummary(tx) || '无'}`,
    ...tx.moves.map((m) => `${m.original_path} -> ${m.archived_path}`),
  ].join('\n');
}

async function copyText(text: string, okMessage: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast(okMessage, 'ok');
  } catch {
    toast('复制失败：剪贴板不可用', 'warn');
  }
}

let modalReturnFocus: HTMLElement | null = null;

function rememberModalFocus(fallbackId = '') {
  const active = document.activeElement;
  if (
    active instanceof HTMLElement &&
    active !== document.body &&
    !active.closest('.import-dialog, .archive-history, .archive-preview, .shortcut-help, #context-menu')
  ) {
    modalReturnFocus = active;
    return;
  }
  modalReturnFocus = fallbackId ? $(fallbackId) : null;
}

function restoreModalFocus() {
  const target = modalReturnFocus;
  modalReturnFocus = null;
  if (target && target.isConnected) target.focus();
}

function modalFocusables(container: HTMLElement): HTMLElement[] {
  return Array.from(
    container.querySelectorAll<HTMLElement>('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'),
  ).filter((el) => el.offsetParent !== null || el === document.activeElement);
}

function focusModal(container: HTMLElement) {
  const first = modalFocusables(container)[0];
  if (first) first.focus();
}

function activeDialog(): HTMLElement | null {
  for (const id of ['roots-dialog', 'shortcut-help', 'import-dialog', 'organize-dialog', 'archive-preview', 'archive-history']) {
    const el = $(id);
    if (!el.classList.contains('hidden')) return el;
  }
  return null;
}

function trapModalFocus(e: KeyboardEvent, container: HTMLElement) {
  const items = modalFocusables(container);
  if (items.length === 0) {
    e.preventDefault();
    return;
  }
  const active = document.activeElement as HTMLElement | null;
  const idx = active ? items.indexOf(active) : -1;
  if (e.shiftKey) {
    if (idx <= 0) {
      e.preventDefault();
      items[items.length - 1].focus();
    }
  } else if (idx === -1 || idx >= items.length - 1) {
    e.preventDefault();
    items[0].focus();
  }
}

function closeArchiveHistory() {
  const host = $('archive-history');
  if (host.classList.contains('hidden')) return;
  host.classList.add('hidden');
  restoreModalFocus();
}

function closeArchivePreview() {
  const host = $('archive-preview');
  if (host.classList.contains('hidden')) return;
  host.classList.add('hidden');
  const body = host.querySelector<HTMLElement>('#archive-preview-body');
  if (body) body.innerHTML = '';
  archivePreview = null;
  archivePreviewError = '';
  archivePreviewBusy = false;
  restoreModalFocus();
}

function resetRestoreConfirm() {
  archiveConfirmId = null;
  restorePreview = null;
  restorePreviewLoadingId = null;
  restorePreviewError = '';
}

function closeImportDialog() {
  const host = $('import-dialog');
  if (host.classList.contains('hidden')) return;
  host.classList.add('hidden');
  restoreModalFocus();
}

async function openArchiveHistory() {
  const host = $('archive-history');
  archiveDetailId = null;
  resetRestoreConfirm();
  rememberModalFocus('btn-archive-history');
  host.classList.remove('hidden');
  archiveAudit = null;
  host.innerHTML = `<div class="archive-panel" role="dialog" aria-modal="true" aria-label="归档事务历史"><div class="archive-head"><div><h2>归档事务历史</h2><small>显式归档 · 可还原 · 原始文件零改动</small></div><button class="archive-close" data-archive-close>关闭</button></div><div class="archive-tools"><div class="archive-filters" id="archive-filters" role="tablist" aria-label="归档状态筛选"></div><div class="archive-tools-actions"><span class="archive-count" id="archive-count" role="status" aria-live="polite"></span><button class="archive-detail-btn" data-archive-export="json" title="下载归档审计 JSON">导出审计 JSON</button><button class="archive-detail-btn" data-archive-export="markdown" title="复制归档审计 Markdown">复制审计 Markdown</button></div></div><div class="archive-list"><div class="archive-empty">加载归档事务…</div></div></div>`;
  focusModal(host);
  try {
    const [res, audit] = await Promise.all([getArchiveHistory(), getArchiveAudit().catch(() => null)]);
    archiveTransactions = res.transactions;
    archiveAudit = audit;
    renderArchiveList();
  } catch (err) {
    const list = host.querySelector('.archive-list');
    if (list) list.innerHTML = `<div class="archive-empty">加载失败：${escapeHtml((err as Error).message)}</div>`;
  }
}

function renderArchiveList() {
  const host = $('archive-history');
  const list = host.querySelector('.archive-list');
  if (!list) return;
  const filtersEl = host.querySelector<HTMLElement>('#archive-filters');
  const countEl = host.querySelector<HTMLElement>('#archive-count');
  const counts = {
    all: archiveTransactions.length,
    committed: archiveTransactions.filter((t) => t.status === 'committed').length,
    restored: archiveTransactions.filter((t) => t.status === 'restored').length,
  };
  if (filtersEl) {
    filtersEl.innerHTML = (['all', 'committed', 'restored'] as ArchiveFilter[])
      .map((id) => `<button class="archive-filter ${archiveFilter === id ? 'active' : ''}" data-archive-filter="${id}" role="tab" aria-selected="${archiveFilter === id}">${{ all: '全部', committed: '可还原', restored: '已还原' }[id]} <span>${counts[id]}</span></button>`)
      .join('');
  }
  const filtered = archiveTransactions.filter((tx) => archiveFilter === 'all' || tx.status === archiveFilter);
  if (countEl) {
    const auditText = archiveAudit ? (archiveAudit.ok ? '审计正常' : `审计 ${archiveAudit.issues.length} 个问题`) : '审计未知';
    countEl.textContent = `显示 ${filtered.length} / ${archiveTransactions.length} 条事务 · ${auditText}`;
  }
  if (!archiveTransactions.length) {
    list.innerHTML = `<div class="archive-empty">暂无归档事务。选中版本栈后点击“归档旧版本”，事务会记录在这里。</div>`;
    return;
  }
  if (!filtered.length) {
    list.innerHTML = `<div class="archive-empty">当前筛选下没有归档事务。<button class="archive-link" data-archive-filter="all">查看全部</button></div>`;
    return;
  }
  list.innerHTML = filtered
    .map((tx) => {
      const moves = tx.moves
        .slice(0, 3)
        .map(
          (m) =>
            `<div class="archive-move"><span class="path" title="${escapeHtml(m.original_path)}">${escapeHtml(m.original_path.split(/[\\/]/).pop() || m.original_path)}</span><span class="arrow">→</span><span class="path" title="${escapeHtml(m.archived_path)}">${escapeHtml(m.archived_path.split(/[\\/]/).slice(-2).join('/'))}</span></div>`,
        )
        .join('');
      const more = tx.moves.length > 3 ? `<div class="archive-move archive-more">… 另有 ${tx.moves.length - 3} 个文件，点击“详情”查看全部</div>` : '';
      const txIssues = archiveAudit?.issues.filter((i) => i.transaction_id === tx.id) ?? [];
      const issueBadge = txIssues.length ? `<span class="archive-preview-badge" title="${escapeHtml(txIssues.map((i) => i.message).join('; '))}">${txIssues.length} 个审计问题</span>` : '';
      const detail = archiveDetailId === tx.id ? renderArchiveDetail(tx) : '';
      const confirm = archiveConfirmId === tx.id ? renderRestoreConfirm(tx) : '';
      const actions = `<div class="archive-tx-actions"><button class="archive-detail-btn" data-archive-detail="${tx.id}" aria-expanded="${archiveDetailId === tx.id}">${archiveDetailId === tx.id ? '收起详情' : '详情'}</button>${tx.status === 'committed' ? `<button class="archive-restore" data-restore="${tx.id}">还原此事务</button>` : ''}</div>`;
      return `<div class="archive-tx" data-tx-id="${tx.id}">
        <div class="archive-tx-head">
          <span class="archive-tx-id">事务 #${tx.id}</span>
          <span class="archive-tx-status ${escapeHtml(tx.status)}">${escapeHtml(tx.status)}</span>
          ${issueBadge}
          <span class="archive-tx-time">${formatTime(tx.created_at_ms)}${tx.restored_at_ms ? ` · 还原 ${formatTime(tx.restored_at_ms)}` : ''}</span>
        </div>
        <div class="archive-tx-note">${escapeHtml(tx.note || tx.kind)} · ${tx.moves.length} 个文件</div>
        <div class="archive-tx-moves">${moves}${more}</div>
        ${detail}
        ${confirm}
        ${actions}
      </div>`;
    })
    .join('');
}

function renderRestoreConfirm(tx: ArchiveTransaction): string {
  const loading = restorePreviewLoadingId === tx.id;
  const preview = restorePreview && restorePreview.transaction_id === tx.id ? restorePreview : null;
  let detail = '';
  if (restorePreviewError) {
    detail = `<span class="restore-preview-error">无法生成还原预览：${escapeHtml(restorePreviewError)}</span>`;
  } else if (loading || !preview) {
    detail = '<span class="restore-preview-loading">正在计算还原差异…</span>';
  } else {
    const moves = preview.moves
      .map(
        (m) => `<div class="restore-preview-move">
          <span class="path" title="${escapeHtml(m.archived_path)}">${escapeHtml(m.archived_path.split(/[\\/]/).slice(-2).join('/'))}</span>
          <span class="arrow">→</span>
          <span class="path" title="${escapeHtml(m.original_path)}">${escapeHtml(m.original_path.split(/[\\/]/).slice(-2).join('/'))}</span>
          <span class="size">${formatBytes(m.size_bytes)}</span>
          ${m.archived_exists ? '' : '<span class="archive-preview-badge">归档文件缺失</span>'}
          ${m.original_exists ? '<span class="archive-preview-badge">原路径已占用</span>' : ''}
        </div>`,
      )
      .join('');
    detail = `<span>将把 ${preview.total_files} 个文件（${formatBytes(preview.total_bytes)}）从归档目录移回原路径；已归档旧版本会恢复为可见版本，操作不会自动撤销。</span><div class="restore-preview-list">${moves}</div>`;
  }
  const blocked = loading || !!restorePreviewError || !preview || preview.moves.some((m) => !m.archived_exists || m.original_exists);
  return `<div class="archive-confirm" role="alert"><div><strong>确认还原事务 #${tx.id}？</strong>${detail}</div><div class="archive-confirm-actions"><button class="archive-cancel" data-restore-cancel>取消</button><button class="archive-restore" data-restore-confirm="${tx.id}" ${blocked ? 'disabled' : ''}>确认还原 ${tx.moves.length} 个文件</button></div></div>`;
}

async function loadRestorePreview(transactionId: number) {
  restorePreview = null;
  restorePreviewError = '';
  restorePreviewLoadingId = transactionId;
  renderArchiveList();
  try {
    const preview = await getRestorePreview(transactionId);
    if (archiveConfirmId === transactionId) restorePreview = preview;
  } catch (err) {
    if (archiveConfirmId === transactionId) restorePreviewError = (err as Error).message;
  } finally {
    if (restorePreviewLoadingId === transactionId) restorePreviewLoadingId = null;
    if (archiveConfirmId === transactionId) renderArchiveList();
  }
}

function renderArchiveDetail(tx: ArchiveTransaction): string {
  const txIssues = archiveAudit?.issues.filter((i) => i.transaction_id === tx.id) ?? [];
  const issueRows = txIssues
    .map(
      (i) => `<div class="archive-detail-issue"><span class="archive-preview-badge">${escapeHtml(i.kind)}</span><span>${escapeHtml(i.message)}</span><code title="${escapeHtml(i.path)}">${escapeHtml(i.path)}</code></div>`,
    )
    .join('');
  const moves = tx.moves
    .map(
      (m) => `<div class="archive-detail-move">
        <span class="archive-detail-id">#${m.file_id}</span>
        <div class="archive-detail-paths"><span class="orig" title="${escapeHtml(m.original_path)}">${escapeHtml(m.original_path)}</span><span class="arrow">→</span><span class="arch" title="${escapeHtml(m.archived_path)}">${escapeHtml(m.archived_path)}</span></div>
        <span class="archive-detail-time">${formatTime(m.moved_at_ms)}</span>
        <button class="archive-copy" data-copy-path="${escapeHtml(m.archived_path)}" title="复制归档路径">复制</button>
      </div>`,
    )
    .join('');
  return `<div class="archive-detail">
    <div class="archive-detail-grid">
      <div><span>类型</span><strong>${escapeHtml(tx.kind)}</strong></div>
      <div><span>状态</span><strong>${escapeHtml(tx.status)}</strong></div>
      <div><span>创建时间</span><strong>${formatTime(tx.created_at_ms)}</strong></div>
      <div><span>还原时间</span><strong>${tx.restored_at_ms ? formatTime(tx.restored_at_ms) : '未还原'}</strong></div>
      <div><span>文件数</span><strong>${tx.moves.length}</strong></div>
      <div><span>扩展名分布</span><strong>${escapeHtml(archiveExtensionSummary(tx) || '无')}</strong></div>
      <div><span>审计状态</span><strong>${txIssues.length ? `${txIssues.length} 个问题` : '正常'}</strong></div>
    </div>
    ${issueRows ? `<div class="archive-detail-issues">${issueRows}</div>` : ''}
    <div class="archive-detail-list">${moves || '<div class="archive-empty">该事务没有文件移动记录</div>'}</div>
    <div class="archive-detail-actions"><button class="archive-copy-summary" data-copy-summary="${tx.id}">复制事务摘要</button></div>
  </div>`;
}

async function exportArchiveAudit(format: 'json' | 'markdown') {
  try {
    const text = await getArchiveExport(format);
    if (format === 'markdown') {
      await copyText(text, '已复制归档审计 Markdown');
      return;
    }
    const blob = new Blob([text], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `lineagefs-archive-audit-${Date.now()}.json`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    toast('已导出归档审计 JSON', 'ok');
  } catch (err) {
    toast(`导出审计失败：${(err as Error).message}`, 'error');
  }
}

async function restoreArchiveTransaction(transactionId: number) {
  const btn = document.querySelector<HTMLButtonElement>(`[data-restore-confirm="${transactionId}"]`);
  if (btn) btn.disabled = true;
  try {
    await restoreArchive(transactionId);
    toast(`已还原归档事务 #${transactionId}`, 'ok');
    resetRestoreConfirm();
    archiveDetailId = null;
    await reloadAll();
    await openArchiveHistory();
  } catch (err) {
    toast(`还原失败：${(err as Error).message}`, 'error');
    if (btn) btn.disabled = false;
  }
}

function normalizeImportPayload(raw: unknown): { topology: Record<string, unknown> } | { error: string } {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return { error: 'JSON 顶层必须是对象' };
  const obj = raw as Record<string, unknown>;
  const topology = obj.topology && typeof obj.topology === 'object' && !Array.isArray(obj.topology) ? (obj.topology as Record<string, unknown>) : obj;
  if (topology.format !== 'lineagefs-topology/v1') return { error: `不支持的拓扑格式：${String(topology.format ?? '缺失')}` };
  for (const key of ['nodes', 'islands', 'version_stacks', 'edges']) {
    if (!Array.isArray(topology[key])) return { error: `缺少数组字段：${key}` };
  }
  if (!(topology.nodes as unknown[]).length) return { error: '拓扑没有文件节点（nodes 为空）' };
  return { topology };
}

function renderImportDialog() {
  const body = $('import-body');
  if (importError) {
    body.innerHTML = `<div class="import-error">${escapeHtml(importError)}</div><div class="import-actions"><button class="btn ghost" data-import-choose>重新选择文件</button><button class="btn ghost" data-import-close>取消</button></div>`;
    return;
  }
  if (!importPayload) {
    body.innerHTML = `<div class="import-drop"><div class="import-drop-icon">⇪</div><p>选择 LineageFS 拓扑 JSON 文件</p><small>支持 GET /api/export/topology 的导出文件，或 POST /api/export 返回的 topology 字段。</small><button class="btn accent" data-import-choose>选择拓扑 JSON</button></div>`;
    return;
  }
  const nodes = importPayload.nodes as unknown[];
  const islands = importPayload.islands as unknown[];
  const stacks = importPayload.version_stacks as unknown[];
  const edges = importPayload.edges as unknown[];
  body.innerHTML = `<div class="import-file-row"><span class="import-file-name">${escapeHtml(importFileName)}</span><span>${formatBytes(importFileSize)}</span></div>
    <div class="import-grid">
      <div><span>格式</span><strong>${escapeHtml(String(importPayload.format))}</strong></div>
      <div><span>文件节点</span><strong>${nodes.length.toLocaleString()}</strong></div>
      <div><span>岛屿</span><strong>${islands.length.toLocaleString()}</strong></div>
      <div><span>版本栈</span><strong>${stacks.length.toLocaleString()}</strong></div>
      <div><span>血缘边</span><strong>${edges.length.toLocaleString()}</strong></div>
      <div><span>导出时间</span><strong>${typeof importPayload.exported_at_ms === 'number' ? formatTime(importPayload.exported_at_ms) : '未记录'}</strong></div>
    </div>
    <div class="import-warning">导入将替换当前图数据库中的文件、岛屿、版本栈与血缘边；不会移动或修改磁盘上的物理文件。拓扑导出不包含 embedding 与文本特征，导入后 QuickLook 仍按节点原始路径读取文件。</div>
    <div class="import-actions"><button class="btn ghost" data-import-choose>重新选择</button><button class="btn ghost" data-import-close>取消</button><button class="btn accent" id="import-confirm">确认导入</button></div>`;
}

async function openOrganizeDialog() {
  rememberModalFocus('btn-organize');
  organizeReport = null;
  organizeError = '';
  organizeLoading = true;
  $('organize-dialog').classList.remove('hidden');
  renderOrganizeDialog();
  focusModal($('organize-dialog'));
  try {
    organizeReport = await getOrganizeReport();
  } catch (err) {
    organizeError = (err as Error).message;
  }
  organizeLoading = false;
  renderOrganizeDialog();
}

function closeOrganizeDialog() {
  const host = $('organize-dialog');
  if (host.classList.contains('hidden')) return;
  host.classList.add('hidden');
  restoreModalFocus();
}

function renderOrganizeDialog() {
  const body = $('organize-body');
  if (organizeLoading) {
    body.innerHTML = `<div class="organize-empty" role="status">正在分析重复文件、旧版本与命名…</div>`;
    return;
  }
  if (organizeError) {
    body.innerHTML = `<div class="import-error">${escapeHtml(organizeError)}</div><div class="import-actions"><button class="btn ghost" data-organize-retry>重试</button></div>`;
    return;
  }
  const report = organizeReport;
  if (!report) {
    body.innerHTML = `<div class="organize-empty">暂无整理建议</div>`;
    return;
  }
  const dupSection = report.duplicates.length
    ? `<div class="organize-section"><h3>重复内容 · ${report.duplicates.length} 组</h3>${report.duplicates
        .map(
          (g) => `<div class="organize-card"><div class="organize-card-head"><strong>${escapeHtml(g.file_names[0])}</strong><small>${g.file_names.length} 个相同内容 · ${formatBytes(g.size_bytes)}</small></div><div class="organize-files">${g.file_names
            .map((name, i) => `<div class="organize-file"><span title="${escapeHtml(name)}">${escapeHtml(name)}</span><button type="button" data-organize-file="${g.file_ids[i]}">查看</button></div>`)
            .join('')}</div></div>`,
        )
        .join('')}</div>`
    : '';
  const archiveSection = report.archive_candidates.length
    ? `<div class="organize-section"><h3>可归档旧版本 · ${report.archive_candidates.length} 个版本栈</h3>${report.archive_candidates
        .map(
          (c) => `<div class="organize-card"><div class="organize-card-head"><strong>${escapeHtml(c.stem_title)}</strong><small>${c.old_file_ids.length} 个旧版本 · ${formatBytes(c.total_bytes)}</small><button type="button" data-organize-archive="${c.stack_id}">归档旧版本…</button></div><div class="organize-files">${c.old_file_names
            .map((name) => `<div class="organize-file"><span>${escapeHtml(name)}</span></div>`)
            .join('')}</div></div>`,
        )
        .join('')}</div>`
    : '';
  const namingSection = report.naming.length
    ? `<div class="organize-section"><h3>命名建议 · ${report.naming.length} 个文件</h3>${report.naming
        .map(
          (n) => `<div class="organize-card"><div class="organize-card-head"><strong>${escapeHtml(n.file_name)}</strong><small>${escapeHtml(n.issue)} → ${escapeHtml(n.suggested_name)}</small><button type="button" data-organize-file="${n.file_id}">查看</button></div></div>`,
        )
        .join('')}</div>`
    : '';
  const content = dupSection + archiveSection + namingSection;
  body.innerHTML = content
    ? `${content}<div class="organize-note">整理建议仅用于提示：LineageFS 不会自动重命名、移动或删除磁盘文件。归档旧版本会进入“确认归档”预览，只有显式确认后才会移动旧版本到 .lineage_archive。</div>`
    : `<div class="organize-empty">没有发现重复内容、可归档旧版本或明显命名问题。</div>`;
}

async function loadRoots(initial = false) {
  try {
    const info = await getRoots();
    rootsInfo = info;
    if (initial) rootsDraft = [...info.roots];
    if (info.roots.length === 0) {
      openRootsDialog(true);
    }
  } catch (err) {
    console.warn('[roots] load failed', err);
  }
}

function openRootsDialog(onboarding = false) {
  const host = $('roots-dialog');
  if (host.classList.contains('hidden')) rememberModalFocus('btn-roots');
  rootsOnboarding = onboarding || rootsInfo.roots.length === 0;
  if (host.classList.contains('hidden') || onboarding) rootsDraft = [...rootsInfo.roots];
  rootsError = '';
  rootsNotice = '';
  rootsInputValue = '';
  host.classList.remove('hidden');
  renderRootsDialog();
  focusModal(host);
}

function closeRootsDialog() {
  const host = $('roots-dialog');
  if (host.classList.contains('hidden')) return;
  if (rootsInfo.roots.length === 0) {
    toast('请先添加至少一个索引目录，或使用演示数据', 'warn');
    return;
  }
  host.classList.add('hidden');
  rootsOnboarding = false;
  restoreModalFocus();
}

function renderRootsDialog() {
  const host = $('roots-dialog');
  $('roots-title').textContent = rootsOnboarding ? '欢迎使用 LineageFS' : '索引目录';
  $('roots-close-btn').style.display = rootsOnboarding ? 'none' : '';
  const rows = rootsDraft.length
    ? rootsDraft
        .map(
          (r, i) => `<div class="roots-row"><span title="${escapeHtml(r)}">${escapeHtml(r)}</span><button type="button" data-roots-remove="${i}" aria-label="移除目录 ${escapeHtml(r)}">移除</button></div>`,
        )
        .join('')
    : `<div class="roots-empty">尚未选择索引目录</div>`;
  const intro = rootsOnboarding
    ? '<strong>首次使用：</strong>选择一个或多个本地文件夹，LineageFS 只读扫描并建立本地血缘图；数据只保存在本机，不会上传，也不会移动或修改原始文件。'
    : '管理要索引的本地文件夹（支持多根目录）。保存后会重新扫描并重建图谱；移除根目录不会删除磁盘文件。';
  $('roots-body').innerHTML = `
    <div class="roots-intro">${intro}</div>
    ${rootsError ? `<div class="roots-error" role="alert">${escapeHtml(rootsError)}</div>` : ''}
    <div class="roots-list" aria-label="当前索引目录">${rows}</div>
    <div class="roots-add-row">
      <input id="root-path-input" type="text" placeholder="输入文件夹绝对路径，例如 C:\\Users\\你\\Documents" aria-label="文件夹绝对路径" value="${escapeHtml(rootsInputValue)}" />
      <button class="btn ghost" type="button" data-roots-pick ${rootsInfo.can_pick ? '' : 'disabled'}>选择文件夹…</button>
      <button class="btn ghost" type="button" data-roots-add>添加目录</button>
    </div>
    <div class="roots-hint">提示：建议先选择项目目录或资料文件夹，避免直接索引整个系统盘或用户主目录。支持多个根目录；保存后会重建本地索引，原始文件零改动。</div>
    ${rootsInfo.persisted === false ? '<div class="roots-hint roots-warning" role="note">当前 daemon 未启用目录配置持久化（未传入 --roots-config）：目录修改只在本次运行有效，重启后可能恢复默认。桌面版和演示 daemon 会自动持久化。</div>' : ''}
    ${rootsNotice ? `<div class="roots-busy" role="status">${escapeHtml(rootsNotice)}</div>` : ''}
    <div class="roots-actions">
      <div>
        ${rootsInfo.demo_root ? `<button class="btn ghost" type="button" data-roots-demo ${rootsBusy ? 'disabled' : ''}>使用演示数据</button>` : ''}
        ${!rootsOnboarding ? `<button class="btn ghost" type="button" data-roots-close>取消</button>` : ''}
      </div>
      <div>
        <button class="btn accent" type="button" data-roots-save ${rootsBusy || rootsDraft.length === 0 ? 'disabled' : ''}>${rootsBusy ? '正在重建索引…' : '保存并重建索引'}</button>
      </div>
    </div>`;
  const input = $('root-path-input') as HTMLInputElement | null;
  if (input) {
    input.addEventListener('input', () => {
      rootsInputValue = input.value;
    });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        addRootFromInput();
      }
    });
  }
}

function addRootFromInput() {
  const input = $('root-path-input') as HTMLInputElement | null;
  const value = (input?.value ?? rootsInputValue).trim();
  rootsInputValue = value;
  if (!value) {
    rootsError = '请输入文件夹绝对路径';
    renderRootsDialog();
    return;
  }
  const absolute = /^[A-Za-z]:[\\/]/.test(value) || value.startsWith('/') || value.startsWith('\\\\');
  if (!absolute) {
    rootsError = '请输入绝对路径（例如 C:\\文件夹）';
    renderRootsDialog();
    return;
  }
  if (rootsDraft.some((r) => r.toLowerCase() === value.toLowerCase())) {
    rootsError = '该目录已在列表中';
    renderRootsDialog();
    return;
  }
  rootsDraft = [...rootsDraft, value];
  rootsInputValue = '';
  rootsError = '';
  renderRootsDialog();
  const next = $('root-path-input') as HTMLInputElement | null;
  next?.focus();
}

async function saveRootsDraft() {
  if (rootsBusy || rootsDraft.length === 0) return;
  rootsBusy = true;
  rootsNotice = '正在扫描并重建索引…';
  rootsError = '';
  renderRootsDialog();
  try {
    const res = await setRoots(rootsDraft);
    rootsInfo = { ...rootsInfo, roots: res.roots };
    rootsDraft = [...res.roots];
    rootsBusy = false;
    rootsNotice = '';
    rootsOnboarding = false;
    $('roots-dialog').classList.add('hidden');
    restoreModalFocus();
    toast(`索引完成：${res.stats.files} 文件 / ${res.stats.islands} 岛屿 / ${res.stats.stacks} 栈 / ${res.stats.edges} 边${res.persisted ? '' : '（当前 daemon 未持久化目录配置）'}`, res.persisted ? 'ok' : 'warn');
    await reloadAll();
    fitAll();
  } catch (err) {
    rootsBusy = false;
    rootsNotice = '';
    rootsError = (err as Error).message;
    renderRootsDialog();
  }
}

async function useDemoRoot() {
  if (rootsBusy) return;
  rootsBusy = true;
  rootsNotice = '正在加载演示数据…';
  rootsError = '';
  renderRootsDialog();
  try {
    const res = await addDemoRoot();
    rootsInfo = { ...rootsInfo, roots: res.roots };
    rootsDraft = [...res.roots];
    rootsBusy = false;
    rootsNotice = '';
    rootsOnboarding = false;
    $('roots-dialog').classList.add('hidden');
    restoreModalFocus();
    toast(`已加载演示数据：${res.stats.files} 文件 / ${res.stats.islands} 岛屿 / ${res.stats.stacks} 栈 / ${res.stats.edges} 边`, 'ok');
    await reloadAll();
    fitAll();
  } catch (err) {
    rootsBusy = false;
    rootsNotice = '';
    rootsError = (err as Error).message;
    renderRootsDialog();
  }
}

async function pickRootFromDialog() {
  rootsError = '';
  rootsNotice = '请在系统窗口中选择文件夹…';
  renderRootsDialog();
  try {
    const res = await pickRoot();
    rootsNotice = '';
    if (res.path) {
      rootsInputValue = res.path;
      addRootFromInput();
    } else {
      renderRootsDialog();
    }
  } catch (err) {
    rootsNotice = '';
    rootsError = (err as Error).message;
    renderRootsDialog();
  }
}

function openImportDialog() {
  importFileName = '';
  importFileSize = 0;
  importPayload = null;
  importError = '';
  rememberModalFocus();
  renderImportDialog();
  $('import-dialog').classList.remove('hidden');
  focusModal($('import-dialog'));
}

async function confirmImport() {
  if (!importPayload) return;
  const btn = document.querySelector<HTMLButtonElement>('#import-confirm');
  if (btn) {
    btn.disabled = true;
    btn.textContent = '导入中…';
  }
  try {
    const res = await importTopology(importPayload);
    toast(`已导入拓扑：${res.imported.files} 文件 / ${res.imported.islands} 岛屿 / ${res.imported.stacks} 栈 / ${res.imported.edges} 边`, 'ok');
    closeImportDialog();
    importPayload = null;
    selectedId = null;
    selectedIslandId = null;
    hoveredId = null;
    hoveredIslandId = null;
    await reloadAll();
    fitAll();
  } catch (err) {
    toast(`导入失败：${(err as Error).message}`, 'error');
    if (btn) {
      btn.disabled = false;
      btn.textContent = '确认导入';
    }
  }
}

async function exportIsland(islandId: number) {
  try {
    const res = await postJson<{ topology: unknown }>('/api/export', { island_id: islandId });
    const blob = new Blob([JSON.stringify(res.topology, null, 2)], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    const isl = islands.get(islandId);
    a.href = url;
    a.download = `lineagefs-${shortTitle(isl?.inferred_title ?? `island-${islandId}`).replace(/[^a-z0-9_-]+/gi, '_')}.json`;
    a.click();
    URL.revokeObjectURL(url);
    toast('已导出项目拓扑 JSON', 'ok');
  } catch (err) {
    toast(`导出失败：${(err as Error).message}`, 'error');
  }
}

async function pinFile(id: number, pinned: boolean) {
  try {
    await postJson('/api/pin', { file_id: id, pinned });
    const f = files.get(id);
    if (f) f.is_pinned = pinned;
    renderInspector();
    toast(pinned ? '已钉死卡片位置' : '已解除钉死', 'ok');
  } catch (err) {
    toast(`操作失败：${(err as Error).message}`, 'error');
  }
}

async function pinIsland(id: number, pinned: boolean) {
  try {
    await postJson('/api/pin', { island_id: id, pinned });
    const isl = islands.get(id);
    if (isl) isl.is_pinned = pinned;
    renderIslandList();
    renderInspector();
    toast(pinned ? '已钉死岛屿' : '已解除钉死', 'ok');
  } catch (err) {
    toast(`操作失败：${(err as Error).message}`, 'error');
  }
}

async function rescan() {
  try {
    await postJson('/api/rescan', {});
    toast('已触发局部差量校验', 'info');
  } catch (err) {
    toast(`校验失败：${(err as Error).message}`, 'error');
  }
}

function toast(msg: string, kind: 'info' | 'ok' | 'warn' | 'error' = 'info') {
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.textContent = msg;
  $('toasts').appendChild(el);
  window.setTimeout(() => {
    el.classList.add('leaving');
    window.setTimeout(() => el.remove(), 260);
  }, 3600);
}

function setupEvents() {
  window.addEventListener('resize', resize);

  canvas.addEventListener('pointerdown', (e) => {
    if (e.button === 2) return;
    hideContextMenu();
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const [wx, wy] = camera.screenToWorld(sx, sy);
    const rec = store.hitTest(wx, wy);
    const isl = rec ? null : findIslandAt(wx, wy);
    const downTarget: 'card' | 'island' | 'empty' = rec ? 'card' : isl ? 'island' : 'empty';
    const downId = rec?.fileId ?? isl?.id;
    if (e.button === 1 || (!e.shiftKey && !e.altKey)) {
      dragging = {
        mode: 'pan',
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        moved: false,
        downTarget,
        downId,
      };
    } else if (e.shiftKey && rec) {
      dragging = {
        mode: 'card',
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        cardId: rec.fileId,
        moved: false,
        downTarget: 'card',
        downId: rec.fileId,
      };
      void selectFile(rec.fileId);
    } else if (e.altKey && isl) {
      dragging = {
        mode: 'island',
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        islandId: isl.id,
        moved: false,
        downTarget: 'island',
        downId: isl.id,
      };
      selectIsland(isl.id);
    }
    canvas.setPointerCapture(e.pointerId);
    e.preventDefault();
  });

  canvas.addEventListener('pointermove', (e) => {
    const rect = canvas.getBoundingClientRect();
    mouse.x = e.clientX - rect.left;
    mouse.y = e.clientY - rect.top;
    mouse.inside = true;
    if (!dragging) return;
    const dx = e.clientX - dragging.lastX;
    const dy = e.clientY - dragging.lastY;
    if (Math.abs(e.clientX - dragging.startX) + Math.abs(e.clientY - dragging.startY) > 3) dragging.moved = true;
    if (dragging.mode === 'pan') {
      camera.panByScreen(dx, dy);
    } else if (dragging.mode === 'card' && dragging.cardId != null) {
      const f = files.get(dragging.cardId);
      if (f) {
        const wx = f.pos_x + dx / camera.zoom;
        const wy = f.pos_y + dy / camera.zoom;
        f.pos_x = wx;
        f.pos_y = wy;
        store.setPosition(f.id, wx, wy);
        syncInstances();
      }
    } else if (dragging.mode === 'island' && dragging.islandId != null) {
      const isl = islands.get(dragging.islandId);
      if (isl) {
        const wdx = dx / camera.zoom;
        const wdy = dy / camera.zoom;
        isl.centroid_x += wdx;
        isl.centroid_y += wdy;
        isl.boundary_polygon = isl.boundary_polygon.map(([x, y]) => [x + wdx, y + wdy]);
        for (const f of files.values()) {
          if (f.island_id === isl.id) {
            f.pos_x += wdx;
            f.pos_y += wdy;
            store.setPosition(f.id, f.pos_x, f.pos_y);
          }
        }
        syncInstances();
      }
    }
    dragging.lastX = e.clientX;
    dragging.lastY = e.clientY;
  });

  const endDrag = (e: PointerEvent) => {
    if (!dragging) return;
    const d = dragging;
    dragging = null;
    try {
      canvas.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    if (d.mode === 'pan') {
      if (!d.moved) {
        if (d.downTarget === 'card' && d.downId != null) {
          void selectFile(d.downId);
        } else if (d.downTarget === 'island' && d.downId != null) {
          selectIsland(d.downId);
        } else {
          void selectFile(null);
          selectIsland(null);
        }
      }
    } else if (d.mode === 'card' && d.cardId != null && d.moved) {
      const f = files.get(d.cardId);
      if (f) {
        f.is_pinned = true;
        void postJson('/api/move', { file_id: f.id, x: f.pos_x, y: f.pos_y })
          .then(() => toast('已钉死卡片位置', 'ok'))
          .catch((err) => toast(`移动失败：${(err as Error).message}`, 'error'));
        renderInspector();
      }
    } else if (d.mode === 'island' && d.islandId != null && d.moved) {
      const isl = islands.get(d.islandId);
      if (isl) {
        isl.is_pinned = true;
        void postJson('/api/move_island', { island_id: isl.id, x: isl.centroid_x, y: isl.centroid_y })
          .then(() => toast('已钉死岛屿', 'ok'))
          .catch((err) => toast(`移动失败：${(err as Error).message}`, 'error'));
        renderInspector();
      }
    }
  };
  canvas.addEventListener('pointerup', endDrag);
  canvas.addEventListener('pointercancel', endDrag);
  canvas.addEventListener('pointerleave', () => {
    mouse.inside = false;
  });
  canvas.addEventListener('pointerenter', () => {
    mouse.inside = true;
  });

  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    mouse.x = sx;
    mouse.y = sy;
    const factor = Math.exp(-e.deltaY * 0.0012);
    camera.zoomAt(sx, sy, factor);
  }, { passive: false });

  canvas.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const [wx, wy] = camera.screenToWorld(e.clientX - rect.left, e.clientY - rect.top);
    const rec = store.hitTest(wx, wy);
    const isl = rec ? null : findIslandAt(wx, wy);
    showContextMenu(e.clientX, e.clientY, rec, isl);
  });

  canvas.addEventListener('dblclick', (e) => {
    const rect = canvas.getBoundingClientRect();
    const [wx, wy] = camera.screenToWorld(e.clientX - rect.left, e.clientY - rect.top);
    const rec = store.hitTest(wx, wy);
    if (rec) {
      void selectFile(rec.fileId);
      void quicklook.open(rec.fileId);
      return;
    }
    const isl = findIslandAt(wx, wy);
    if (isl) {
      selectIsland(isl.id);
      focusIsland(isl.id);
    }
  });

  window.addEventListener('pointerdown', (e) => {
    const t = e.target as Node;
    if (!contextMenuEl.contains(t)) hideContextMenu();
    if (!searchResultsEl.contains(t) && t !== searchInput) {
      cancelServerSearch();
      searchResultsEl.classList.add('hidden');
    }
  });

  window.addEventListener('keydown', (e) => {
    const openDialog = activeDialog();
    if (openDialog && e.key === 'Tab') {
      trapModalFocus(e, openDialog);
      return;
    }
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) {
      if (e.key === 'Escape') {
        (e.target as HTMLElement).blur();
        searchResultsEl.classList.add('hidden');
      }
      return;
    }
    if (!$('shortcut-help').classList.contains('hidden')) {
      if (e.key === 'Escape' || e.key === '?' || (e.key === '/' && e.shiftKey)) {
        closeShortcutHelp();
        e.preventDefault();
      }
      return;
    }
    if (e.key === '?' || (e.key === '/' && e.shiftKey)) {
      e.preventDefault();
      openShortcutHelp();
      return;
    }
    if (e.key === '/') {
      e.preventDefault();
      searchInput.focus();
      searchInput.select();
      return;
    }
    if (quicklook?.isOpen) {
      if (quicklook.handleKey(e)) {
        e.preventDefault();
        return;
      }
      if (e.key === ' ') {
        e.preventDefault();
        quicklook.close();
        return;
      }
    }
    if (e.key === ' ') {
      const id = hoveredId ?? selectedId;
      if (id != null) {
        e.preventDefault();
        void quicklook.open(id);
      }
      return;
    }
    if (e.key === 'Escape') {
      hideContextMenu();
      cancelServerSearch();
      searchResultsEl.classList.add('hidden');
      if (!$('roots-dialog').classList.contains('hidden')) {
        closeRootsDialog();
        return;
      }
      if (!$('organize-dialog').classList.contains('hidden')) {
        closeOrganizeDialog();
        return;
      }
      if (!$('import-dialog').classList.contains('hidden')) {
        closeImportDialog();
        return;
      }
      if (!$('archive-preview').classList.contains('hidden')) {
        closeArchivePreview();
        return;
      }
      if (!$('archive-history').classList.contains('hidden')) {
        closeArchiveHistory();
        return;
      }
      return;
    }
    if (e.key === 'f' || e.key === 'F') {
      fitAll();
      return;
    }
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      const id = selectedId ?? hoveredId;
      if (id == null) return;
      const f = files.get(id);
      if (!f || f.version_stack_id == null) return;
      const stack = stacks.get(f.version_stack_id);
      if (!stack || stack.member_file_ids.length < 2) return;
      const idx = stack.member_file_ids.indexOf(id);
      const next = (idx + (e.key === 'ArrowRight' ? 1 : -1) + stack.member_file_ids.length) % stack.member_file_ids.length;
      const nextId = stack.member_file_ids[next];
      void selectFile(nextId);
      focusFile(nextId);
      e.preventDefault();
    }
  });

  $('btn-import').addEventListener('click', () => openImportDialog());
  $('import-file').addEventListener('change', async (e) => {
    const input = e.target as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    importFileName = file.name;
    importFileSize = file.size;
    importPayload = null;
    importError = '';
    if (file.size > 64 * 1024 * 1024) {
      importError = '文件超过 64 MB 限制';
      renderImportDialog();
      return;
    }
    try {
      const raw = JSON.parse(await file.text());
      const normalized = normalizeImportPayload(raw);
      if ('error' in normalized) importError = normalized.error;
      else importPayload = normalized.topology;
    } catch (err) {
      importError = `JSON 解析失败：${(err as Error).message}`;
    }
    renderImportDialog();
  });
  $('btn-organize').addEventListener('click', () => void openOrganizeDialog());
  $('organize-dialog').addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.id === 'organize-dialog' || target.closest('[data-organize-close]')) {
      closeOrganizeDialog();
      return;
    }
    if (target.closest('[data-organize-retry]')) {
      void openOrganizeDialog();
      return;
    }
    const archiveBtn = target.closest<HTMLElement>('[data-organize-archive]');
    if (archiveBtn) {
      const stackId = Number(archiveBtn.dataset.organizeArchive);
      closeOrganizeDialog();
      void openArchivePreview(stackId);
      return;
    }
    const fileBtn = target.closest<HTMLElement>('[data-organize-file]');
    if (fileBtn) {
      const id = Number(fileBtn.dataset.organizeFile);
      closeOrganizeDialog();
      void selectFile(id).then(() => focusFile(id));
    }
  });
  $('btn-roots').addEventListener('click', () => openRootsDialog(false));
  $('roots-dialog').addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.id === 'roots-dialog' || target.closest('[data-roots-close]')) {
      closeRootsDialog();
      return;
    }
    const removeBtn = target.closest<HTMLElement>('[data-roots-remove]');
    if (removeBtn) {
      const idx = Number(removeBtn.dataset.rootsRemove);
      rootsDraft = rootsDraft.filter((_, i) => i !== idx);
      rootsError = '';
      renderRootsDialog();
      return;
    }
    if (target.closest('[data-roots-add]')) {
      addRootFromInput();
      return;
    }
    if (target.closest('[data-roots-pick]')) {
      void pickRootFromDialog();
      return;
    }
    if (target.closest('[data-roots-demo]')) {
      void useDemoRoot();
      return;
    }
    if (target.closest('[data-roots-save]')) {
      void saveRootsDraft();
    }
  });
  $('import-dialog').addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.id === 'import-dialog' || target.closest('[data-import-close]')) {
      closeImportDialog();
      return;
    }
    if (target.closest('[data-import-choose]')) {
      $('import-file').click();
      return;
    }
    if (target.id === 'import-confirm') void confirmImport();
  });
  $('btn-archive-history').addEventListener('click', () => void openArchiveHistory());
  $('status-version').addEventListener('click', () => {
    void checkVersion().then((info) => {
      if (info.compatible) toast(`版本一致 · v${info.ui}`, 'ok');
    });
  });
  $('btn-help').addEventListener('click', () => {
    if ($('shortcut-help').classList.contains('hidden')) openShortcutHelp();
    else closeShortcutHelp();
  });
  $('shortcut-help').addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.id === 'shortcut-help' || target.closest('[data-help-close]')) closeShortcutHelp();
  });
  $('archive-preview').addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.id === 'archive-preview' || target.closest('[data-archive-preview-close]')) {
      closeArchivePreview();
      return;
    }
    const confirm = target.closest<HTMLElement>('[data-archive-preview-confirm]');
    if (confirm) void confirmArchivePreview(Number(confirm.dataset.archivePreviewConfirm));
  });
  $('archive-history').addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    if (target.id === 'archive-history' || target.closest('[data-archive-close]')) {
      closeArchiveHistory();
      return;
    }
    const filterBtn = target.closest<HTMLElement>('[data-archive-filter]');
    if (filterBtn) {
      archiveFilter = (filterBtn.dataset.archiveFilter as ArchiveFilter) || 'all';
      resetRestoreConfirm();
      renderArchiveList();
      return;
    }
    const detailBtn = target.closest<HTMLElement>('[data-archive-detail]');
    if (detailBtn) {
      const id = Number(detailBtn.dataset.archiveDetail);
      archiveDetailId = archiveDetailId === id ? null : id;
      resetRestoreConfirm();
      renderArchiveList();
      return;
    }
    const restoreBtn = target.closest<HTMLElement>('[data-restore]');
    if (restoreBtn) {
      const id = Number(restoreBtn.dataset.restore);
      archiveConfirmId = id;
      archiveDetailId = null;
      restorePreview = null;
      restorePreviewError = '';
      restorePreviewLoadingId = null;
      renderArchiveList();
      void loadRestorePreview(id);
      return;
    }
    const cancelBtn = target.closest<HTMLElement>('[data-restore-cancel]');
    if (cancelBtn) {
      resetRestoreConfirm();
      renderArchiveList();
      return;
    }
    const confirmBtn = target.closest<HTMLElement>('[data-restore-confirm]');
    if (confirmBtn) {
      void restoreArchiveTransaction(Number(confirmBtn.dataset.restoreConfirm));
      return;
    }
    const copyPath = target.closest<HTMLElement>('[data-copy-path]');
    if (copyPath) {
      void copyText(copyPath.dataset.copyPath || '', '已复制归档路径');
      return;
    }
    const copySummary = target.closest<HTMLElement>('[data-copy-summary]');
    if (copySummary) {
      const tx = archiveTransactions.find((t) => t.id === Number(copySummary.dataset.copySummary));
      if (tx) void copyText(archiveSummaryText(tx), `已复制事务 #${tx.id} 摘要`);
    }
    const exportBtn = target.closest<HTMLElement>('[data-archive-export]');
    if (exportBtn) {
      void exportArchiveAudit(exportBtn.dataset.archiveExport === 'markdown' ? 'markdown' : 'json');
    }
  });
  $('btn-fit').addEventListener('click', fitAll);
  $('btn-rescan').addEventListener('click', () => void rescan());
  $('btn-export').addEventListener('click', () => {
    const id = selectedIslandId ?? (selectedId != null ? files.get(selectedId)?.island_id : undefined) ?? [...islands.keys()][0];
    if (id != null) void exportIsland(id);
    else toast('暂无可导出的岛屿', 'warn');
  });

  $('island-list').addEventListener('click', (e) => {
    const item = (e.target as HTMLElement).closest<HTMLElement>('[data-island-id]');
    if (!item) return;
    const id = Number(item.dataset.islandId);
    selectIsland(id);
    focusIsland(id);
  });

  islandLabelsEl.addEventListener('pointerdown', (e) => {
    const el = (e.target as HTMLElement).closest<HTMLElement>('[data-island-id]');
    if (!el) return;
    const id = Number(el.dataset.islandId);
    if (e.altKey) {
      e.preventDefault();
      e.stopPropagation();
      dragging = {
        mode: 'island',
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        islandId: id,
        moved: false,
        downTarget: 'island',
        downId: id,
      };
      selectIsland(id);
    }
  });
  islandLabelsEl.addEventListener('click', (e) => {
    const el = (e.target as HTMLElement).closest<HTMLElement>('[data-island-id]');
    if (!el) return;
    const id = Number(el.dataset.islandId);
    selectIsland(id);
    focusIsland(id);
  });

  cardLabelsEl.addEventListener('click', (e) => {
    const el = (e.target as HTMLElement).closest<HTMLElement>('[data-file-id]');
    if (!el) return;
    const id = Number(el.dataset.fileId);
    void selectFile(id);
  });

  inspectorBody.addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    const actionEl = target.closest<HTMLElement>('[data-action]');
    if (actionEl) {
      const action = actionEl.dataset.action!;
      void handleInspectorAction(action);
      return;
    }
    const islandEl = target.closest<HTMLElement>('[data-island-id]');
    if (islandEl) {
      const id = Number(islandEl.dataset.islandId);
      selectIsland(id);
      focusIsland(id);
      return;
    }
    const fileEl = target.closest<HTMLElement>('[data-file-id]');
    if (fileEl) {
      const id = Number(fileEl.dataset.fileId);
      void selectFile(id);
      focusFile(id);
    }
  });

  versionStripEl.addEventListener('click', (e) => {
    const diffEl = (e.target as HTMLElement).closest<HTMLElement>('[data-diff-stack]');
    if (diffEl) {
      const stackId = Number(diffEl.dataset.diffStack);
      const stack = stacks.get(stackId);
      if (stack) {
        const members = stack.member_file_ids.map((id) => files.get(id)).filter(Boolean) as FileMeta[];
        void quicklook.open(stack.head_file_id, { stack, members }).then(() => quicklook.triggerDiff());
      }
      return;
    }
    const chip = (e.target as HTMLElement).closest<HTMLElement>('[data-file-id]');
    if (!chip) return;
    const id = Number(chip.dataset.fileId);
    void selectFile(id);
    void quicklook.open(id);
  });

  contextMenuEl.addEventListener('click', (e) => {
    const item = (e.target as HTMLElement).closest<HTMLElement>('[data-ctx]');
    if (!item) return;
    void handleContextAction(item.dataset.ctx!);
  });

  searchInput.addEventListener('input', () => {
    searchActiveIndex = -1;
    renderSearchResults(searchInput.value);
  });
  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const items = [...searchResultsEl.querySelectorAll<HTMLElement>('.search-item')];
      if (!items.length) return;
      e.preventDefault();
      const delta = e.key === 'ArrowDown' ? 1 : -1;
      searchActiveIndex = (searchActiveIndex + delta + items.length) % items.length;
      items.forEach((el, i) => el.classList.toggle('active', i === searchActiveIndex));
      items[searchActiveIndex].scrollIntoView({ block: 'nearest' });
      return;
    }
    if (e.key === 'Enter') {
      const items = [...searchResultsEl.querySelectorAll<HTMLElement>('.search-item')];
      const item = items[searchActiveIndex >= 0 ? searchActiveIndex : 0];
      if (item) {
        const id = Number(item.dataset.fileId);
        cancelServerSearch();
        searchResultsEl.classList.add('hidden');
        searchActiveIndex = -1;
        searchInput.blur();
        void selectFile(id);
        focusFile(id);
      }
      e.preventDefault();
      return;
    }
    if (e.key === 'Escape') {
      cancelServerSearch();
      searchResultsEl.classList.add('hidden');
      searchInput.blur();
    }
  });
  searchResultsEl.addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    const filterBtn = target.closest<HTMLElement>('[data-search-filter]');
    if (filterBtn) {
      searchFilter = (filterBtn.dataset.searchFilter as SearchGroup) || 'all';
      searchActiveIndex = -1;
      renderSearchResults(searchInput.value);
      searchInput.focus();
      return;
    }
    const item = target.closest<HTMLElement>('[data-file-id]');
    if (!item) return;
    const id = Number(item.dataset.fileId);
    cancelServerSearch();
    searchResultsEl.classList.add('hidden');
    searchActiveIndex = -1;
    void selectFile(id);
    focusFile(id);
  });

  minimap.addEventListener('pointerdown', (e) => {
    const rect = minimap.getBoundingClientRect();
    const mx = ((e.clientX - rect.left) / rect.width) * minimap.width;
    const my = ((e.clientY - rect.top) / rect.height) * minimap.height;
    const b = store.bounds();
    const pad = 80;
    const minX = b.minX - pad;
    const minY = b.minY - pad;
    const maxX = b.maxX + pad;
    const maxY = b.maxY + pad;
    const s = Math.min(minimap.width / Math.max(1, maxX - minX), minimap.height / Math.max(1, maxY - minY));
    const ox = (minimap.width - (maxX - minX) * s) / 2;
    const oy = (minimap.height - (maxY - minY) * s) / 2;
    const wx = (mx - ox) / s + minX;
    const wy = (my - oy) / s + minY;
    camera.animateTo(wx, wy, camera.zoom, 300);
  });
}

async function handleInspectorAction(action: string) {
  if (action === 'quicklook') {
    const id = selectedId ?? hoveredId;
    if (id != null) await quicklook.open(id);
    return;
  }
  if (action === 'focus-file' && selectedId != null) {
    focusFile(selectedId);
    return;
  }
  if (action === 'detach-from-stack' && selectedId != null) {
    const id = selectedId;
    try {
      await detachFromStack(id);
      toast('已从版本栈分离并重建血缘', 'ok');
      await reloadAll();
      await selectFile(id);
    } catch (err) {
      toast(`分离失败：${(err as Error).message}`, 'error');
    }
    return;
  }
  if (action === 'open' && selectedId != null) {
    await openExternal(selectedId);
    return;
  }
  if (action === 'pdfdecomp' && selectedId != null) {
    await openPdfDecomp(selectedId);
    return;
  }
  if (action === 'pin-file' && selectedId != null) {
    await pinFile(selectedId, true);
    return;
  }
  if (action === 'unpin-file' && selectedId != null) {
    await pinFile(selectedId, false);
    return;
  }
  if (action === 'copy-uri' && selectedId != null) {
    const f = files.get(selectedId);
    if (f) {
      await navigator.clipboard.writeText(f.uri).catch(() => undefined);
      toast('已复制 URI', 'ok');
    }
    return;
  }
  if (action === 'archive' && selectedId != null) {
    await archiveFileStack(selectedId);
    return;
  }
  if (action === 'focus-island' && selectedIslandId != null) {
    focusIsland(selectedIslandId);
    return;
  }
  if (action === 'export-island' && selectedIslandId != null) {
    await exportIsland(selectedIslandId);
    return;
  }
  if (action === 'pin-island' && selectedIslandId != null) {
    await pinIsland(selectedIslandId, true);
    return;
  }
  if (action === 'unpin-island' && selectedIslandId != null) {
    await pinIsland(selectedIslandId, false);
  }
}

function findIslandAt(wx: number, wy: number): ClusterIsland | null {
  let found: ClusterIsland | null = null;
  for (const isl of islands.values()) {
    if (pointInPolygon(wx, wy, isl.boundary_polygon)) return isl;
    if (Math.hypot(wx - isl.centroid_x, wy - isl.centroid_y) < isl.bounding_radius * 0.9) found = isl;
  }
  return found;
}

function openShortcutHelp() {
  rememberModalFocus('btn-help');
  const host = $('shortcut-help');
  host.classList.remove('hidden');
  focusModal(host);
}

function closeShortcutHelp() {
  const host = $('shortcut-help');
  if (host.classList.contains('hidden')) return;
  host.classList.add('hidden');
  restoreModalFocus();
}

function searchGroupOf(kind: string): SearchGroup {
  if (kind === 'document' || kind === 'ebook') return 'document';
  if (kind === 'pdf') return 'pdf';
  if (kind === 'spreadsheet' || kind === 'data') return 'table';
  if (kind === 'code') return 'code';
  if (kind === 'image' || kind === 'audio' || kind === 'video') return 'media';
  return 'other';
}

function highlightSearchMatch(text: string, q: string): string {
  const idx = text.toLowerCase().indexOf(q);
  if (idx < 0) return escapeHtml(text);
  return `${escapeHtml(text.slice(0, idx))}<mark>${escapeHtml(text.slice(idx, idx + q.length))}</mark>${escapeHtml(text.slice(idx + q.length))}`;
}

function updateVersionInfo(daemonVersion: string, desktopVersion = '') {
  const ui = __APP_VERSION__;
  const compatible = Boolean(daemonVersion) && daemonVersion === ui && (!desktopVersion || desktopVersion === ui);
  versionInfo = { ui, daemon: daemonVersion, desktop: desktopVersion, compatible, checkedAtMs: Date.now() };
  const el = $('status-version');
  el.textContent = `v${ui}`;
  el.classList.toggle('version-mismatch', !compatible);
  const desktopPart = desktopVersion ? ` / desktop v${desktopVersion}` : '';
  el.title = compatible
    ? `版本一致 · UI v${ui} / daemon v${daemonVersion}${desktopPart}`
    : `版本不一致 · UI v${ui} / daemon v${daemonVersion || '未知'}${desktopPart}`;
  if (!compatible && !versionMismatchWarned) {
    versionMismatchWarned = true;
    toast(`版本不一致：UI v${ui} / daemon v${daemonVersion || '未知'}${desktopPart}，请同步 release`, 'warn');
  }
}

async function checkVersion() {
  try {
    const h = await getHealth();
    wsToken = h.ws_token || wsToken;
    updateVersionInfo(h.version || '', h.desktop_version || '');
  } catch (err) {
    toast(`版本检查失败：${(err as Error).message}`, 'error');
  }
  return versionInfo;
}

function localSearchMatches(qLower: string): FileMeta[] {
  const matches: FileMeta[] = [];
  for (const f of files.values()) {
    if (searchFilter !== 'all' && searchGroupOf(f.kind) !== searchFilter) continue;
    const isl = islands.get(f.island_id);
    const hay = [f.file_name, f.uri, f.extension, isl?.inferred_title || '', (isl?.keywords || []).join(' ')].join('\n').toLowerCase();
    if (hay.includes(qLower)) matches.push(f);
  }
  matches.sort((a, b) => {
    const an = a.file_name.toLowerCase();
    const bn = b.file_name.toLowerCase();
    const ap = an.startsWith(qLower) ? 0 : an.includes(qLower) ? 1 : 2;
    const bp = bn.startsWith(qLower) ? 0 : bn.includes(qLower) ? 1 : 2;
    return ap - bp || an.localeCompare(bn) || a.id - b.id;
  });
  return matches;
}

function searchFieldLabel(field: string): string {
  const labels: Record<string, string> = {
    file_name: '文件名',
    uri: 'URI',
    extension: '扩展名',
    keywords: '关键词',
    content: '内容',
  };
  return labels[field] || field;
}

function renderSearchPanel(
  q: string,
  rows: { file: FileMeta; snippet?: string; matched?: string[] }[],
  total: number,
  engine: string,
) {
  searchEngineLabel = engine;
  const qLower = q.toLowerCase();
  let head = searchResultsEl.querySelector<HTMLElement>('.search-head');
  if (!head) {
    const chips = SEARCH_GROUPS.map(
      (g) => `<button class="search-filter" data-search-filter="${g.id}" role="tab" aria-selected="false">${g.label}</button>`,
    ).join('');
    searchResultsEl.innerHTML = `<div class="search-head"><div class="search-filters" role="tablist" aria-label="搜索类型筛选">${chips}</div><span class="search-count"></span></div><div class="search-list"></div>`;
    head = searchResultsEl.querySelector<HTMLElement>('.search-head')!;
  }
  head.querySelectorAll<HTMLElement>('.search-filter').forEach((btn) => {
    const active = btn.dataset.searchFilter === searchFilter;
    btn.classList.toggle('active', active);
    btn.setAttribute('aria-selected', String(active));
  });
  const engineLabel = engine === 'fts5-unicode61' ? ' · FTS5' : engine === 'fts5-trigram' ? ' · FTS5 子串' : engine === 'like-fallback' ? ' · 子串' : '';
  const count = head.querySelector<HTMLElement>('.search-count');
  if (count) count.textContent = `${total} 个匹配${engineLabel}${total > rows.length ? ` · 显示前 ${rows.length}` : ''}`;
  const list = searchResultsEl.querySelector<HTMLElement>('.search-list')!;
  if (!rows.length) {
    list.innerHTML = `<div class="search-empty">没有匹配的文件${searchFilter !== 'all' ? '，可切换到“全部”试试' : ''}</div>`;
  } else {
    list.innerHTML = rows
      .map(({ file: f, snippet, matched }, idx) => {
        const isl = islands.get(f.island_id);
        const snippetHtml = snippet ? `<span class="search-snippet">${highlightSearchMatch(snippet, qLower)}</span>` : '';
        const fieldText = matched?.length ? ` · ${matched.map(searchFieldLabel).join('/')}` : '';
        return `<button class="search-item ${idx === searchActiveIndex ? 'active' : ''}" data-file-id="${f.id}" aria-selected="${idx === searchActiveIndex}">
        <span class="tt-dot kind-${f.kind}"></span>
        <span class="search-main"><span class="search-name">${highlightSearchMatch(f.file_name, qLower)}</span>${snippetHtml}</span>
        <span class="search-meta">${isl ? escapeHtml(isl.inferred_title) : kindLabel(f.kind)} · ${escapeHtml(f.extension || kindLabel(f.kind))}${escapeHtml(fieldText)}</span>
      </button>`;
      })
      .join('');
  }
  searchResultsEl.classList.remove('hidden');
  searchInput.setAttribute('aria-expanded', 'true');
}
function cancelServerSearch() {
  searchServerSeq += 1;
  if (searchServerTimer != null) {
    window.clearTimeout(searchServerTimer);
    searchServerTimer = null;
  }
}

function scheduleServerSearch(q: string) {
  const seq = ++searchServerSeq;
  const group = searchFilter;
  if (searchServerTimer != null) window.clearTimeout(searchServerTimer);
  searchServerTimer = window.setTimeout(() => {
    searchServerTimer = null;
    void searchFiles(q, group, 20)
      .then((res: SearchResponse) => {
        if (seq !== searchServerSeq || searchInput.value.trim() !== q || searchResultsEl.classList.contains('hidden')) return;
        const rows = res.hits
          .map((h: SearchHit) => ({ file: files.get(h.file_id), snippet: h.snippet, matched: h.matched_fields }))
          .filter((row): row is { file: FileMeta; snippet: string; matched: string[] } => !!row.file);
        renderSearchPanel(q, rows, res.total, res.engine);
      })
      .catch(() => undefined);
  }, 60);
}

function renderSearchResults(query: string) {
  const raw = query.trim();
  if (!raw) {
    cancelServerSearch();
    searchResultsEl.classList.add('hidden');
    searchResultsEl.innerHTML = '';
    searchInput.setAttribute('aria-expanded', 'false');
    searchActiveIndex = -1;
    return;
  }
  const qLower = raw.toLowerCase();
  const local = localSearchMatches(qLower);
  renderSearchPanel(raw, local.slice(0, 12).map((f) => ({ file: f })), local.length, 'local');
  scheduleServerSearch(raw);
}

void init();
