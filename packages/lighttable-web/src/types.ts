export type FileKind =
  | 'document'
  | 'spreadsheet'
  | 'presentation'
  | 'pdf'
  | 'code'
  | 'text'
  | 'image'
  | 'audio'
  | 'video'
  | 'data'
  | 'archive'
  | 'ebook'
  | 'other';

export interface FileMeta {
  id: number;
  uri: string;
  file_name: string;
  extension: string;
  kind: FileKind;
  size_bytes: number;
  modified_at_ms: number;
  island_id: number;
  version_stack_id: number | null;
  is_pinned: boolean;
  pos_x: number;
  pos_y: number;
  archived: boolean;
}

export interface ClusterIsland {
  id: number;
  inferred_title: string;
  centroid_x: number;
  centroid_y: number;
  bounding_radius: number;
  is_pinned: boolean;
  boundary_polygon: [number, number][];
  member_count: number;
  keywords: string[];
}

export interface VersionStack {
  id: number;
  member_file_ids: number[];
  head_file_id: number;
  stem_title: string;
}

export type RelationType =
  | 'version_evolution'
  | 'explicit_reference'
  | 'temporal_derivation'
  | 'semantic_affinity';

export interface LineageEdge {
  edge_id: number;
  source_file_id: number;
  target_file_id: number;
  relation_type: RelationType;
  confidence: number;
  evidence_detail: string;
}

export interface LineageNeighbor {
  edge: LineageEdge;
  file: FileMeta;
}

export interface LineageView {
  file: FileMeta;
  upstream: LineageNeighbor[];
  downstream: LineageNeighbor[];
}

export interface StackDetail {
  stack: VersionStack;
  members: FileMeta[];
}

export interface QuickLookData {
  file: FileMeta;
  kind: string;
  language: string | null;
  text: string | null;
  pages: string[] | null;
  rows: string[][] | null;
  url: string | null;
  thumbnail_url: string | null;
  mime: string | null;
  page_count: number;
  sheet_count: number;
  keywords: string[];
  payload_kind: string;
  chunk_count: number;
  size_bytes: number;
  message: string | null;
}

export interface BridgeInfo {
  ws_url: string;
  token: string;
}

export interface SearchHit {
  file_id: number;
  file_name: string;
  uri: string;
  extension: string;
  kind: string;
  score: number;
  snippet: string;
  matched_fields: string[];
}

export interface SearchResponse {
  query: string;
  group: string;
  total: number;
  engine: string;
  hits: SearchHit[];
}

export interface Health {
  status: string;
  version: string;
  desktop_version?: string | null;
  roots: string[];
  roots_persisted?: boolean;
  watching?: boolean;
  files: number;
  islands: number;
  stacks: number;
  edges: number;
  store: { files: number; islands: number; stacks: number; edges: number; archived: number; db_bytes: number };
  ws_token: string;
  bridge: BridgeInfo | null;
  scan_stats: ScanStats | null;
  vram_cap_bytes: number;
  started_at_ms: number;
  now_ms: number;
}

export interface ScanStats {
  files: number;
  islands: number;
  stacks: number;
  edges: number;
  duration_ms: number;
  bytes_read: number;
  unpacked_files: number;
  errors: number;
}

export interface MetaResponse {
  files: FileMeta[];
  islands: ClusterIsland[];
  stacks: VersionStack[];
  edges: LineageEdge[];
  edge_count?: number;
  stats: { files: number; islands: number; stacks: number; edges: number; archived: number; db_bytes: number };
}

export interface GraphDelta {
  type: 'graph_delta';
  upserted_files: FileMeta[];
  removed_file_ids: number[];
  upserted_islands: ClusterIsland[];
  removed_island_ids: number[];
  upserted_stacks: VersionStack[];
  removed_stack_ids: number[];
  added_edges: LineageEdge[];
  removed_edge_ids: number[];
  duration_ms: number;
  now_ms: number;
  rescan?: boolean;
}

export interface InstanceRecord {
  fileId: number;
  x: number;
  y: number;
  w: number;
  h: number;
  uv: [number, number, number, number];
  stackDepth: number;
  highlight: number;
}

export interface CameraState {
  x: number;
  y: number;
  zoom: number;
}

export interface AtlasMeta {
  width: number;
  height: number;
  tileSize: number;
  tiles: Map<number, [number, number, number, number]>;
  data: Uint8Array;
  bc7: boolean;
}

export const HIGHLIGHT_NONE = 0;
export const HIGHLIGHT_HOVER = 1;
export const HIGHLIGHT_ANCESTOR = 2;
export const HIGHLIGHT_DESCENDANT = 3;
export const HIGHLIGHT_DIFF = 4;

export const CARD_W = 96;
export const CARD_H = 72;

export const KIND_COLORS: Record<string, [number, number, number]> = {
  document: [64, 132, 255],
  spreadsheet: [52, 211, 153],
  presentation: [251, 146, 60],
  pdf: [248, 113, 113],
  code: [167, 139, 250],
  text: [148, 163, 184],
  image: [244, 114, 182],
  audio: [45, 212, 191],
  video: [129, 140, 248],
  data: [34, 211, 238],
  archive: [245, 158, 11],
  ebook: [217, 119, 6],
  other: [148, 163, 184],
};

export const RELATION_LABELS: Record<RelationType, string> = {
  version_evolution: '版本演化',
  explicit_reference: '显式引用',
  temporal_derivation: '时间衍生',
  semantic_affinity: '语义引力',
};

export const RELATION_COLORS: Record<RelationType, string> = {
  version_evolution: '#f59e0b',
  explicit_reference: '#fbbf24',
  temporal_derivation: '#f59e0b',
  semantic_affinity: '#06b6d4',
};


export interface RootsInfo {
  roots: string[];
  demo_root: string | null;
  home: string | null;
  platform: string;
  can_pick: boolean;
  persisted?: boolean;
  watching?: boolean;
}

export interface RootsUpdateResponse {
  ok: boolean;
  roots: string[];
  persisted: boolean;
  stats: {
    files: number;
    islands: number;
    stacks: number;
    edges: number;
    duration_ms: number;
    bytes_read: number;
    unpacked_files: number;
    errors: number;
  };
}


export interface OrganizeDuplicateGroup {
  blake3_hash: string;
  size_bytes: number;
  file_ids: number[];
  file_names: string[];
}

export interface OrganizeArchiveCandidate {
  stack_id: number;
  stem_title: string;
  old_file_ids: number[];
  old_file_names: string[];
  total_bytes: number;
}

export interface OrganizeNamingSuggestion {
  file_id: number;
  file_name: string;
  issue: string;
  suggested_name: string;
}

export interface OrganizeReport {
  duplicates: OrganizeDuplicateGroup[];
  archive_candidates: OrganizeArchiveCandidate[];
  naming: OrganizeNamingSuggestion[];
}
