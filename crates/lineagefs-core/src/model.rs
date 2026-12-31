use serde::{Deserialize, Serialize};

pub type FileId = u64;
pub type StackId = u64;
pub type IslandId = u64;

pub const URI_PREFIX: &str = "lineagefs://file/";

/// Physical file node. It maps 1:1 to a real path on disk and never mutates it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileNode {
    pub id: FileId,
    /// Global address: lineagefs://file/<blake3_hash>
    pub uri: String,
    pub absolute_path: String,
    pub file_name: String,
    pub extension: String,
    pub size_bytes: u64,
    pub created_at_ms: i64,
    pub modified_at_ms: i64,
    /// FastCDC content-defined chunk hashes after container unpacking.
    pub cdc_chunk_hashes: Vec<u64>,
    pub version_stack_id: Option<StackId>,
    pub island_id: IslandId,
    pub pos_x: f64,
    pub pos_y: f64,
    pub is_pinned: bool,
    #[serde(default)]
    pub blake3_hash: String,
    #[serde(default)]
    pub kind: FileKind,
    #[serde(default)]
    pub archived: bool,
}

impl FileNode {
    pub fn uri_for_hash(hash: &str) -> String {
        format!("{URI_PREFIX}{hash}")
    }

    pub fn hash_from_uri(uri: &str) -> Option<&str> {
        uri.strip_prefix(URI_PREFIX)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Document,
    Spreadsheet,
    Presentation,
    Pdf,
    Code,
    Text,
    Image,
    Audio,
    Video,
    Data,
    Archive,
    Ebook,
    #[default]
    Other,
}

impl FileKind {
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "doc" | "docx" | "odt" | "rtf" | "pages" => FileKind::Document,
            "xls" | "xlsx" | "ods" | "numbers" => FileKind::Spreadsheet,
            "ppt" | "pptx" | "odp" | "key" => FileKind::Presentation,
            "pdf" => FileKind::Pdf,
            "py" | "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "c" | "h" | "cpp"
            | "hpp" | "java" | "go" | "rb" | "php" | "swift" | "kt" | "scala" | "sh" | "ps1"
            | "bat" | "sql" | "r" | "m" | "lua" | "vue" | "svelte" | "css" | "scss" | "less" => {
                FileKind::Code
            }
            "md" | "markdown" | "txt" | "rst" | "tex" | "bib" | "log" | "org" => FileKind::Text,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "ico"
            | "psd" | "ai" | "fig" | "heic" => FileKind::Image,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" => FileKind::Audio,
            "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "flv" => FileKind::Video,
            "csv" | "tsv" | "json" | "jsonl" | "xml" | "yaml" | "yml" | "toml" | "ini"
            | "ipynb" | "parquet" | "arrow" | "feather" => FileKind::Data,
            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" => FileKind::Archive,
            "epub" | "mobi" | "azw3" => FileKind::Ebook,
            _ => FileKind::Other,
        }
    }

    pub fn is_text_like(self) -> bool {
        matches!(
            self,
            FileKind::Code | FileKind::Text | FileKind::Data | FileKind::Document
        )
    }
}

/// Version filmstrip: v1..vN folded into one visual card slot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionStack {
    pub id: StackId,
    /// Ordered by evolution time; the last member is the current default head.
    pub member_file_ids: Vec<FileId>,
    pub head_file_id: FileId,
    pub stem_title: String,
}

/// Directed lineage edge: source ancestor -> target descendant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LineageEdge {
    pub edge_id: u64,
    pub source_file_id: FileId,
    pub target_file_id: FileId,
    pub relation_type: RelationType,
    pub confidence: f32,
    pub evidence_detail: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum RelationType {
    VersionEvolution,
    ExplicitReference,
    TemporalDerivation,
    SemanticAffinity,
}

impl RelationType {
    pub fn as_str(self) -> &'static str {
        match self {
            RelationType::VersionEvolution => "version_evolution",
            RelationType::ExplicitReference => "explicit_reference",
            RelationType::TemporalDerivation => "temporal_derivation",
            RelationType::SemanticAffinity => "semantic_affinity",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "version_evolution" => Some(RelationType::VersionEvolution),
            "explicit_reference" => Some(RelationType::ExplicitReference),
            "temporal_derivation" => Some(RelationType::TemporalDerivation),
            "semantic_affinity" => Some(RelationType::SemanticAffinity),
            _ => None,
        }
    }

    /// Gravity weight used by the four-dimensional clustering matrix.
    pub fn gravity_weight(self) -> f32 {
        match self {
            RelationType::VersionEvolution => 1.0,
            RelationType::ExplicitReference => 0.95,
            RelationType::TemporalDerivation => 0.75,
            RelationType::SemanticAffinity => 0.55,
        }
    }
}

/// Project island: macro cartographic cluster.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterIsland {
    pub id: IslandId,
    pub inferred_title: String,
    pub centroid_x: f64,
    pub centroid_y: f64,
    pub bounding_radius: f64,
    pub is_pinned: bool,
    /// Weighted Voronoi (Laguerre power diagram) cell vertices.
    pub boundary_polygon: Vec<(f64, f64)>,
    pub member_count: u32,
    #[serde(default)]
    pub keywords: Vec<String>,
}

/// Single card instance submitted to the WebGPU instanced pipeline (16-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuCardInstance {
    pub world_pos: [f32; 2],
    pub card_size: [f32; 2],
    pub atlas_uv_rect: [f32; 4],
    pub stack_depth: u32,
    pub highlight_state: u32,
    pub _padding: [u32; 2],
}

pub const HIGHLIGHT_NONE: u32 = 0;
pub const HIGHLIGHT_HOVER: u32 = 1;
pub const HIGHLIGHT_ANCESTOR: u32 = 2;
pub const HIGHLIGHT_DESCENDANT: u32 = 3;
pub const HIGHLIGHT_DIFF: u32 = 4;

/// Extracted per-file features kept in the metadata layer.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileFeatures {
    pub file_id: FileId,
    /// Text excerpt used by QuickLook and semantic extraction (up to ~64 KiB).
    pub text_excerpt: String,
    /// Local hashed semantic embedding (64 dimensions).
    pub embedding: Vec<f32>,
    /// MinHash signature (32 x u64) for near-duplicate detection.
    pub minhash: Vec<u64>,
    pub page_count: u32,
    pub sheet_count: u32,
    pub payload_kind: String,
    pub payload_bytes: u64,
    pub chunk_count: u32,
    pub keywords: Vec<String>,
}

/// Result of container unpacking before chunking.
#[derive(Debug, Clone)]
pub struct UnpackedContent {
    pub payload: Vec<u8>,
    pub text: String,
    pub kind: ContainerKind,
    pub page_count: u32,
    pub sheet_count: u32,
    pub payload_kind: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContainerKind {
    Plain,
    Docx,
    Xlsx,
    Pptx,
    Epub,
    Pdf,
}

/// Fully analyzed file before it receives a graph id and spatial coordinates.
#[derive(Debug, Clone)]
pub struct FileAnalysis {
    pub absolute_path: String,
    pub file_name: String,
    pub extension: String,
    pub size_bytes: u64,
    pub created_at_ms: i64,
    pub modified_at_ms: i64,
    pub blake3_hash: String,
    pub cdc_chunk_hashes: Vec<u64>,
    pub text_excerpt: String,
    pub embedding: Vec<f32>,
    pub minhash: Vec<u64>,
    pub page_count: u32,
    pub sheet_count: u32,
    pub kind: FileKind,
    pub payload_kind: String,
    pub payload_bytes: u64,
    pub keywords: Vec<String>,
}

impl FileAnalysis {
    pub fn into_node(self, id: FileId, island_id: IslandId, pos_x: f64, pos_y: f64) -> FileNode {
        FileNode {
            id,
            uri: FileNode::uri_for_hash(&self.blake3_hash),
            absolute_path: self.absolute_path,
            file_name: self.file_name,
            extension: self.extension,
            size_bytes: self.size_bytes,
            created_at_ms: self.created_at_ms,
            modified_at_ms: self.modified_at_ms,
            cdc_chunk_hashes: self.cdc_chunk_hashes,
            version_stack_id: None,
            island_id,
            pos_x,
            pos_y,
            is_pinned: false,
            blake3_hash: self.blake3_hash,
            kind: self.kind,
            archived: false,
        }
    }

    pub fn into_features(self, file_id: FileId) -> FileFeatures {
        FileFeatures {
            file_id,
            text_excerpt: self.text_excerpt,
            embedding: self.embedding,
            minhash: self.minhash,
            page_count: self.page_count,
            sheet_count: self.sheet_count,
            payload_kind: self.payload_kind,
            payload_bytes: self.payload_bytes,
            chunk_count: self.cdc_chunk_hashes.len() as u32,
            keywords: self.keywords,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveMove {
    pub id: u64,
    pub transaction_id: u64,
    pub file_id: FileId,
    pub original_path: String,
    pub archived_path: String,
    pub moved_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveTransaction {
    pub id: u64,
    pub kind: String,
    pub status: String,
    pub created_at_ms: i64,
    pub restored_at_ms: Option<i64>,
    pub note: String,
    pub moves: Vec<ArchiveMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivePreviewMove {
    pub file_id: FileId,
    pub file_name: String,
    pub original_path: String,
    pub target_path: String,
    pub size_bytes: u64,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivePreview {
    pub stack_id: StackId,
    pub stem_title: String,
    pub head_file_id: FileId,
    pub head_path: String,
    pub total_files: usize,
    pub total_bytes: u64,
    pub moves: Vec<ArchivePreviewMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestorePreviewMove {
    pub file_id: FileId,
    pub original_path: String,
    pub archived_path: String,
    pub size_bytes: u64,
    pub archived_exists: bool,
    pub original_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestorePreview {
    pub transaction_id: u64,
    pub status: String,
    pub note: String,
    pub total_files: usize,
    pub total_bytes: u64,
    pub moves: Vec<RestorePreviewMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveAuditIssue {
    pub transaction_id: u64,
    pub file_id: FileId,
    pub kind: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveAudit {
    pub total_transactions: usize,
    pub committed: usize,
    pub restored: usize,
    pub total_moves: usize,
    pub ok: bool,
    pub issues: Vec<ArchiveAuditIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRepairAction {
    pub transaction_id: u64,
    pub file_id: Option<FileId>,
    pub kind: String,
    pub path: String,
    pub target_path: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRepairReport {
    pub dry_run: bool,
    pub applied: usize,
    pub actions: Vec<ArchiveRepairAction>,
    pub unfixable: Vec<ArchiveAuditIssue>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveBackup {
    pub format: String,
    #[serde(default)]
    pub generated_at_ms: Option<i64>,
    #[serde(default)]
    pub version: Option<String>,
    pub transactions: Vec<ArchiveTransaction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveBackupReport {
    pub format: String,
    pub dry_run: bool,
    pub total_transactions: usize,
    pub existing_transactions: usize,
    pub missing_transactions: usize,
    pub conflicting_transactions: usize,
    pub imported_transactions: usize,
    pub total_moves: usize,
    pub missing_files: usize,
    pub issues: Vec<String>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub file_id: FileId,
    pub file_name: String,
    pub uri: String,
    pub extension: String,
    pub kind: String,
    pub score: f64,
    pub snippet: String,
    pub matched_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub query: String,
    pub group: String,
    pub total: usize,
    pub engine: String,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopologyExport {
    pub format: String,
    pub exported_at_ms: i64,
    pub islands: Vec<ClusterIsland>,
    pub version_stacks: Vec<VersionStack>,
    pub nodes: Vec<FileNode>,
    pub edges: Vec<LineageEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanStats {
    pub files: usize,
    pub islands: usize,
    pub stacks: usize,
    pub edges: usize,
    pub duration_ms: u64,
    pub bytes_read: u64,
    pub unpacked_files: usize,
    pub errors: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMeta {
    pub id: FileId,
    pub uri: String,
    pub file_name: String,
    pub extension: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_at_ms: i64,
    pub island_id: IslandId,
    pub version_stack_id: Option<StackId>,
    pub is_pinned: bool,
    pub pos_x: f64,
    pub pos_y: f64,
    pub archived: bool,
}

impl From<&FileNode> for FileMeta {
    fn from(n: &FileNode) -> Self {
        Self {
            id: n.id,
            uri: n.uri.clone(),
            file_name: n.file_name.clone(),
            extension: n.extension.clone(),
            kind: n.kind,
            size_bytes: n.size_bytes,
            modified_at_ms: n.modified_at_ms,
            island_id: n.island_id,
            version_stack_id: n.version_stack_id,
            is_pinned: n.is_pinned,
            pos_x: n.pos_x,
            pos_y: n.pos_y,
            archived: n.archived,
        }
    }
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizeDuplicateGroup {
    pub blake3_hash: String,
    pub size_bytes: u64,
    pub file_ids: Vec<FileId>,
    pub file_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizeArchiveCandidate {
    pub stack_id: StackId,
    pub stem_title: String,
    pub old_file_ids: Vec<FileId>,
    pub old_file_names: Vec<String>,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizeNamingSuggestion {
    pub file_id: FileId,
    pub file_name: String,
    pub issue: String,
    pub suggested_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrganizeReport {
    pub duplicates: Vec<OrganizeDuplicateGroup>,
    pub archive_candidates: Vec<OrganizeArchiveCandidate>,
    pub naming: Vec<OrganizeNamingSuggestion>,
}
