import type {
  AtlasMeta,
  Health,
  InstanceRecord,
  LineageView,
  MetaResponse,
  OrganizeReport,
  QuickLookData,
  RootsInfo,
  RootsUpdateResponse,
  SearchResponse,
  StackDetail,
  VersionStack,
} from './types';

let apiToken = '';

export async function getHealth(): Promise<Health> {
  const r = await fetch('/api/health');
  if (!r.ok) throw new Error(`health ${r.status}`);
  const health = (await r.json()) as Health;
  apiToken = health.ws_token || '';
  return health;
}

export async function getMeta(): Promise<MetaResponse> {
  const r = await fetch('/api/meta?compact=1');
  if (!r.ok) throw new Error(`meta ${r.status}`);
  return r.json();
}

export async function getInstances(bbox?: { min_x: number; min_y: number; max_x: number; max_y: number }): Promise<InstanceRecord[]> {
  let url = '/api/instances.bin';
  if (bbox) {
    const q = new URLSearchParams({
      min_x: String(bbox.min_x),
      min_y: String(bbox.min_y),
      max_x: String(bbox.max_x),
      max_y: String(bbox.max_y),
    });
    url += `?${q.toString()}`;
  }
  const r = await fetch(url);
  if (!r.ok) throw new Error(`instances ${r.status}`);
  const buf = await r.arrayBuffer();
  return parseInstances(buf);
}

export function parseInstances(buf: ArrayBuffer): InstanceRecord[] {
  const count = Math.floor(buf.byteLength / 48);
  const f32 = new Float32Array(buf);
  const u32 = new Uint32Array(buf);
  const out: InstanceRecord[] = new Array(count);
  for (let i = 0; i < count; i++) {
    const f = i * 12;
    const u = i * 12;
    const lo = u32[u + 10];
    const hi = u32[u + 11];
    out[i] = {
      fileId: hi * 4294967296 + lo,
      x: f32[f],
      y: f32[f + 1],
      w: f32[f + 2],
      h: f32[f + 3],
      uv: [f32[f + 4], f32[f + 5], f32[f + 6], f32[f + 7]],
      stackDepth: u32[u + 8],
      highlight: u32[u + 9],
    };
  }
  return out;
}

export async function getAtlas(): Promise<AtlasMeta | null> {
  try {
    const r = await fetch('/api/atlas.bin');
    if (!r.ok) return null;
    const buf = await r.arrayBuffer();
    return parseAtlas(buf);
  } catch {
    return null;
  }
}

export function parseAtlas(buf: ArrayBuffer): AtlasMeta | null {
  const bytes = new Uint8Array(buf);
  if (bytes.byteLength < 32) return null;
  const magic = new TextDecoder().decode(bytes.subarray(0, 8));
  if (magic !== 'LFSATLAS') return null;
  const dv = new DataView(buf);
  const version = dv.getUint32(8, true);
  if (version !== 1) return null;
  const width = dv.getUint32(12, true);
  const height = dv.getUint32(16, true);
  const tileSize = dv.getUint32(20, true);
  const tileCount = dv.getUint32(24, true);
  const headerLen = 32 + tileCount * 16;
  if (bytes.byteLength < headerLen) return null;
  const tiles = new Map<number, [number, number, number, number]>();
  const perRow = Math.max(1, Math.floor(width / tileSize));
  let off = 32;
  for (let i = 0; i < tileCount; i++) {
    const lo = dv.getUint32(off, true);
    const hi = dv.getUint32(off + 4, true);
    const fileId = hi * 4294967296 + lo;
    const tileIndex = dv.getUint32(off + 8, true);
    const col = tileIndex % perRow;
    const row = Math.floor(tileIndex / perRow);
    const s = 1 / perRow;
    tiles.set(fileId, [col * s, row * s, (col + 1) * s, (row + 1) * s]);
    off += 16;
  }
  return {
    width,
    height,
    tileSize,
    tiles,
    data: bytes.subarray(headerLen),
    bc7: true,
  };
}

export async function getLineage(id: number): Promise<LineageView> {
  const r = await fetch(`/api/lineage/${id}`);
  if (!r.ok) throw new Error(`lineage ${r.status}`);
  return r.json();
}

export async function getStack(id: number): Promise<StackDetail> {
  const r = await fetch(`/api/stack/${id}`);
  if (!r.ok) throw new Error(`stack ${r.status}`);
  return r.json();
}

export async function getQuickLook(id: number): Promise<QuickLookData> {
  const r = await fetch(`/api/quicklook/${id}`);
  if (!r.ok) throw new Error(`quicklook ${r.status}`);
  return r.json();
}

export async function postJson<T = unknown>(url: string, body: unknown): Promise<T> {
  const r = await fetch(url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-LineageFS-Token': apiToken },
    body: JSON.stringify(body),
  });
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error((data as { error?: string }).error || `request failed ${r.status}`);
  return data as T;
}

export interface ArchiveMove {
  id: number;
  transaction_id: number;
  file_id: number;
  original_path: string;
  archived_path: string;
  moved_at_ms: number;
}

export interface ArchiveTransaction {
  id: number;
  kind: string;
  status: string;
  created_at_ms: number;
  restored_at_ms: number | null;
  note: string;
  moves: ArchiveMove[];
}

export async function getArchiveHistory(): Promise<{ transactions: ArchiveTransaction[] }> {
  const r = await fetch('/api/archive/history');
  if (!r.ok) throw new Error(`archive history ${r.status}`);
  return r.json();
}

export interface ArchivePreviewMove {
  file_id: number;
  file_name: string;
  original_path: string;
  target_path: string;
  size_bytes: number;
  exists: boolean;
}

export interface ArchivePreview {
  stack_id: number;
  stem_title: string;
  head_file_id: number;
  head_path: string;
  total_files: number;
  total_bytes: number;
  moves: ArchivePreviewMove[];
}

export interface RestorePreviewMove {
  file_id: number;
  original_path: string;
  archived_path: string;
  size_bytes: number;
  archived_exists: boolean;
  original_exists: boolean;
}

export interface RestorePreview {
  transaction_id: number;
  status: string;
  note: string;
  total_files: number;
  total_bytes: number;
  moves: RestorePreviewMove[];
}

async function getJsonWithError<T>(url: string, label: string): Promise<T> {
  const r = await fetch(url);
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error((data as { error?: string }).error || `${label} ${r.status}`);
  return data as T;
}

export async function getArchivePreview(stackId: number): Promise<ArchivePreview> {
  return getJsonWithError<ArchivePreview>(`/api/archive/preview?stack_id=${stackId}`, 'archive preview');
}

export async function getRestorePreview(transactionId: number): Promise<RestorePreview> {
  return getJsonWithError<RestorePreview>(`/api/restore/preview?transaction_id=${transactionId}`, 'restore preview');
}

export interface ArchiveAuditIssue {
  transaction_id: number;
  file_id: number;
  kind: string;
  path: string;
  message: string;
}

export interface ArchiveAudit {
  total_transactions: number;
  committed: number;
  restored: number;
  total_moves: number;
  ok: boolean;
  issues: ArchiveAuditIssue[];
}

export async function getArchiveAudit(): Promise<ArchiveAudit> {
  return getJsonWithError<ArchiveAudit>('/api/archive/audit', 'archive audit');
}

export async function getArchiveExport(format: 'json' | 'markdown'): Promise<string> {
  const r = await fetch(`/api/archive/export?format=${format}`);
  if (!r.ok) throw new Error(`archive export ${r.status}`);
  return r.text();
}

export async function restoreArchive(transactionId: number): Promise<{ transaction: ArchiveTransaction }> {
  return postJson('/api/restore', { transaction_id: transactionId });
}

export interface TopologyImportSummary {
  ok: boolean;
  imported: { files: number; islands: number; stacks: number; edges: number };
}

export async function importTopology(topology: unknown): Promise<TopologyImportSummary> {
  return postJson<TopologyImportSummary>('/api/import/topology', topology);
}

export async function getPdfDecompUrl(id: number): Promise<{ url: string; ws_url: string; token: string; uri: string }> {
  const r = await fetch(`/api/pdfdecomp/${id}`);
  if (!r.ok) throw new Error(`pdfdecomp ${r.status}`);
  return r.json();
}

export function thumbnailUrl(id: number, size = 512): string {
  return `/api/thumbnail/${id}?size=${size}`;
}

export function rawUrl(id: number): string {
  return `/api/raw/${id}`;
}

export async function getOrganizeReport(): Promise<OrganizeReport> {
  const r = await fetch('/api/organize/suggestions');
  if (!r.ok) throw new Error(`organize ${r.status}`);
  return r.json();
}

export async function detachFromStack(fileId: number): Promise<{ ok: boolean; stack: VersionStack }> {
  return postJson<{ ok: boolean; stack: VersionStack }>('/api/stack/detach', { file_id: fileId });
}

export async function getRoots(): Promise<RootsInfo> {
  const r = await fetch('/api/roots');
  if (!r.ok) throw new Error(`roots ${r.status}`);
  return r.json();
}

export async function setRoots(roots: string[]): Promise<RootsUpdateResponse> {
  return postJson<RootsUpdateResponse>('/api/roots', { roots });
}

export async function pickRoot(): Promise<{ path?: string; cancelled?: boolean }> {
  return postJson<{ path?: string; cancelled?: boolean }>('/api/roots/pick', {});
}

export async function addDemoRoot(): Promise<RootsUpdateResponse> {
  return postJson<RootsUpdateResponse>('/api/roots/demo', {});
}

export async function searchFiles(q: string, group = 'all', limit = 20): Promise<SearchResponse> {
  const params = new URLSearchParams({ q, group, limit: String(limit) });
  const r = await fetch(`/api/search?${params.toString()}`);
  if (!r.ok) throw new Error(`search ${r.status}`);
  return r.json();
}
