use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lineagefs_core::embedding::{embedding_from_bytes, embedding_to_bytes, minhash_from_bytes, minhash_to_bytes};
use lineagefs_core::model::{
    ArchiveAudit, ArchiveAuditIssue, ArchiveMove, ArchivePreview, ArchivePreviewMove,
    ArchiveTransaction, ClusterIsland, FileFeatures, FileId, FileKind, FileNode, IslandId,
    LineageEdge, RelationType, RestorePreview, RestorePreviewMove, StackId, TopologyExport,
    VersionStack,
};
use lineagefs_core::util::now_ms;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid operation: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CompactReport {
    pub db_bytes_before: u64,
    pub db_bytes_after: u64,
    pub saved_bytes: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct StoreStats {
    pub files: u64,
    pub islands: u64,
    pub stacks: u64,
    pub edges: u64,
    pub archived: u64,
    pub db_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ImportSummary {
    pub files: usize,
    pub islands: usize,
    pub stacks: usize,
    pub edges: usize,
}

pub struct Store {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&path)?;
        configure(&conn)?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        configure(&conn)?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: PathBuf::from(":memory:"),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn journal_mode(&self) -> Result<String> {
        let conn = self.conn.lock();
        Ok(conn.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?)
    }

    pub fn checkpoint(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);")?;
        Ok(())
    }

    pub fn integrity_check(&self) -> Result<Vec<String>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("PRAGMA integrity_check")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn compact(&self) -> Result<CompactReport> {
        let db_bytes_before = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        {
            let conn = self.conn.lock();
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        }
        let db_bytes_after = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        Ok(CompactReport {
            db_bytes_before,
            db_bytes_after,
            saved_bytes: db_bytes_before as i64 - db_bytes_after as i64,
        })
    }

    pub fn audit_archive(&self) -> Result<ArchiveAudit> {
        let transactions = self.list_archive_transactions()?;
        let mut committed = 0usize;
        let mut restored = 0usize;
        let mut total_moves = 0usize;
        let mut issues = Vec::new();
        let committed_archived: HashSet<&str> = transactions
            .iter()
            .filter(|tx| tx.status == "committed")
            .flat_map(|tx| tx.moves.iter().map(|m| m.archived_path.as_str()))
            .collect();
        let committed_original: HashSet<&str> = transactions
            .iter()
            .filter(|tx| tx.status == "committed")
            .flat_map(|tx| tx.moves.iter().map(|m| m.original_path.as_str()))
            .collect();
        for tx in &transactions {
            match tx.status.as_str() {
                "committed" => committed += 1,
                "restored" => restored += 1,
                _ => {}
            }
            for m in &tx.moves {
                total_moves += 1;
                let archived = Path::new(&m.archived_path);
                let original = Path::new(&m.original_path);
                match tx.status.as_str() {
                    "committed" => {
                        if !archived.exists() {
                            issues.push(ArchiveAuditIssue {
                                transaction_id: tx.id,
                                file_id: m.file_id,
                                kind: "archived_missing".into(),
                                path: m.archived_path.clone(),
                                message: "committed transaction is missing its archived file".into(),
                            });
                        }
                        if original.exists() {
                            issues.push(ArchiveAuditIssue {
                                transaction_id: tx.id,
                                file_id: m.file_id,
                                kind: "original_occupied".into(),
                                path: m.original_path.clone(),
                                message: "original path is occupied while transaction is still committed".into(),
                            });
                        }
                    }
                    "restored" => {
                        if archived.exists() && !committed_archived.contains(m.archived_path.as_str()) {
                            issues.push(ArchiveAuditIssue {
                                transaction_id: tx.id,
                                file_id: m.file_id,
                                kind: "restored_archived_residual".into(),
                                path: m.archived_path.clone(),
                                message: "restored transaction still has a file in .lineage_archive".into(),
                            });
                        }
                        if !original.exists() && !committed_original.contains(m.original_path.as_str()) {
                            issues.push(ArchiveAuditIssue {
                                transaction_id: tx.id,
                                file_id: m.file_id,
                                kind: "restored_original_missing".into(),
                                path: m.original_path.clone(),
                                message: "restored transaction original file is missing".into(),
                            });
                        }
                    }
                    other => issues.push(ArchiveAuditIssue {
                        transaction_id: tx.id,
                        file_id: m.file_id,
                        kind: "unexpected_status".into(),
                        path: m.original_path.clone(),
                        message: format!("transaction has unexpected status: {other}"),
                    }),
                }
            }
        }
        Ok(ArchiveAudit {
            total_transactions: transactions.len(),
            committed,
            restored,
            total_moves,
            ok: issues.is_empty(),
            issues,
        })
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| r.get(0))
            .optional()?)
    }

    pub fn max_file_id(&self) -> Result<FileId> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT COALESCE(MAX(id), 0) FROM files", [], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn max_stack_id(&self) -> Result<StackId> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT COALESCE(MAX(id), 0) FROM version_stacks", [], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn max_island_id(&self) -> Result<IslandId> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT COALESCE(MAX(id), 0) FROM islands", [], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn max_edge_id(&self) -> Result<u64> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT COALESCE(MAX(edge_id), 0) FROM lineage_edges", [], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn stats(&self) -> Result<StoreStats> {
        let conn = self.conn.lock();
        let files = conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))? as u64;
        let islands = conn.query_row("SELECT COUNT(*) FROM islands", [], |r| r.get::<_, i64>(0))? as u64;
        let stacks = conn.query_row("SELECT COUNT(*) FROM version_stacks", [], |r| r.get::<_, i64>(0))? as u64;
        let edges = conn.query_row("SELECT COUNT(*) FROM lineage_edges", [], |r| r.get::<_, i64>(0))? as u64;
        let archived = conn.query_row("SELECT COUNT(*) FROM files WHERE archived=1", [], |r| r.get::<_, i64>(0))? as u64;
        let db_bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        Ok(StoreStats {
            files,
            islands,
            stacks,
            edges,
            archived,
            db_bytes,
        })
    }

    pub fn upsert_file(&self, node: &FileNode, features: &FileFeatures) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        upsert_file_tx(&tx, node, features)?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_files_batch(&self, items: &[(FileNode, FileFeatures)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut fstmt = tx.prepare(FILE_UPSERT_SQL)?;
            let mut featstmt = tx.prepare(FEATURE_UPSERT_SQL)?;
            for (node, features) in items {
                bind_file(&mut fstmt, node)?;
                bind_feature(&mut featstmt, features)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_file(&self, id: FileId) -> Result<Option<FileNode>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row("SELECT * FROM files WHERE id=?1", params![id as i64], row_to_file)
            .optional()?)
    }

    pub fn get_file_by_path(&self, path: &str) -> Result<Option<FileNode>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row("SELECT * FROM files WHERE absolute_path=?1", params![path], row_to_file)
            .optional()?)
    }

    pub fn get_file_by_hash(&self, hash: &str) -> Result<Option<FileNode>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row(
                "SELECT * FROM files WHERE blake3_hash=?1 ORDER BY id LIMIT 1",
                params![hash],
                row_to_file,
            )
            .optional()?)
    }

    pub fn get_features(&self, file_id: FileId) -> Result<Option<FileFeatures>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row(
                "SELECT file_id, text_excerpt, embedding, minhash, page_count, sheet_count, payload_kind, payload_bytes, chunk_count, keywords FROM file_features WHERE file_id=?1",
                params![file_id as i64],
                row_to_features,
            )
            .optional()?)
    }

    pub fn list_files(&self) -> Result<Vec<FileNode>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT * FROM files ORDER BY id")?;
        let rows = stmt.query_map([], row_to_file)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_features_map(&self) -> Result<HashMap<FileId, FileFeatures>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT file_id, text_excerpt, embedding, minhash, page_count, sheet_count, payload_kind, payload_bytes, chunk_count, keywords FROM file_features",
        )?;
        let rows = stmt.query_map([], row_to_features)?;
        let mut out = HashMap::new();
        for r in rows {
            let f = r?;
            out.insert(f.file_id, f);
        }
        Ok(out)
    }

    pub fn list_files_with_features(&self) -> Result<Vec<(FileNode, FileFeatures)>> {
        let files = self.list_files()?;
        let mut feats = self.list_features_map()?;
        let mut out = Vec::with_capacity(files.len());
        for f in files {
            let feat = feats.remove(&f.id).unwrap_or_default();
            out.push((f, feat));
        }
        Ok(out)
    }

    pub fn delete_file(&self, id: FileId) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM file_features WHERE file_id=?1", params![id as i64])?;
        tx.execute("DELETE FROM version_stack_members WHERE file_id=?1", params![id as i64])?;
        tx.execute(
            "DELETE FROM lineage_edges WHERE source_file_id=?1 OR target_file_id=?1",
            params![id as i64],
        )?;
        tx.execute("DELETE FROM files WHERE id=?1", params![id as i64])?;
        tx.commit()?;
        Ok(())
    }

    pub fn update_file_position(&self, id: FileId, x: f64, y: f64, pinned: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE files SET pos_x=?2, pos_y=?3, is_pinned=?4 WHERE id=?1",
            params![id as i64, x, y, pinned as i64],
        )?;
        Ok(())
    }

    pub fn set_file_pinned(&self, id: FileId, pinned: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE files SET is_pinned=?2 WHERE id=?1", params![id as i64, pinned as i64])?;
        Ok(())
    }

    pub fn update_file_island(&self, id: FileId, island_id: IslandId) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE files SET island_id=?2 WHERE id=?1", params![id as i64, island_id as i64])?;
        Ok(())
    }

    pub fn update_file_stack(&self, id: FileId, stack_id: Option<StackId>) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE files SET version_stack_id=?2 WHERE id=?1", params![id as i64, stack_id.map(|v| v as i64)])?;
        Ok(())
    }

    pub fn update_file_path(&self, id: FileId, new_path: &str, archived: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE files SET absolute_path=?2, archived=?3 WHERE id=?1",
            params![id as i64, new_path, archived as i64],
        )?;
        Ok(())
    }

    pub fn insert_edge(&self, edge: &LineageEdge) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO lineage_edges(edge_id, source_file_id, target_file_id, relation_type, confidence, evidence_detail) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                edge.edge_id as i64,
                edge.source_file_id as i64,
                edge.target_file_id as i64,
                edge.relation_type.as_str(),
                edge.confidence,
                edge.evidence_detail
            ],
        )?;
        Ok(())
    }

    pub fn delete_edge(&self, edge_id: u64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM lineage_edges WHERE edge_id=?1", params![edge_id as i64])?;
        Ok(())
    }

    pub fn delete_edges_for_file(&self, file_id: FileId) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM lineage_edges WHERE source_file_id=?1 OR target_file_id=?1",
            params![file_id as i64],
        )?;
        Ok(())
    }

    pub fn replace_edges(&self, edges: &[LineageEdge]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM lineage_edges", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO lineage_edges(edge_id, source_file_id, target_file_id, relation_type, confidence, evidence_detail) VALUES(?1,?2,?3,?4,?5,?6)",
            )?;
            for e in edges {
                stmt.execute(params![
                    e.edge_id as i64,
                    e.source_file_id as i64,
                    e.target_file_id as i64,
                    e.relation_type.as_str(),
                    e.confidence,
                    e.evidence_detail
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_edges(&self) -> Result<Vec<LineageEdge>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT edge_id, source_file_id, target_file_id, relation_type, confidence, evidence_detail FROM lineage_edges ORDER BY edge_id")?;
        let rows = stmt.query_map([], |r| {
            let rt: String = r.get(3)?;
            Ok(LineageEdge {
                edge_id: r.get::<_, i64>(0)? as u64,
                source_file_id: r.get::<_, i64>(1)? as u64,
                target_file_id: r.get::<_, i64>(2)? as u64,
                relation_type: RelationType::from_str(&rt).unwrap_or(RelationType::SemanticAffinity),
                confidence: r.get(4)?,
                evidence_detail: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn edges_for_file(&self, file_id: FileId) -> Result<Vec<LineageEdge>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT edge_id, source_file_id, target_file_id, relation_type, confidence, evidence_detail FROM lineage_edges WHERE source_file_id=?1 OR target_file_id=?1 ORDER BY edge_id")?;
        let rows = stmt.query_map(params![file_id as i64], |r| {
            let rt: String = r.get(3)?;
            Ok(LineageEdge {
                edge_id: r.get::<_, i64>(0)? as u64,
                source_file_id: r.get::<_, i64>(1)? as u64,
                target_file_id: r.get::<_, i64>(2)? as u64,
                relation_type: RelationType::from_str(&rt).unwrap_or(RelationType::SemanticAffinity),
                confidence: r.get(4)?,
                evidence_detail: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn replace_stacks(&self, stacks: &[VersionStack]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        replace_stacks_tx(&tx, stacks)?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_stack(&self, stack: &VersionStack) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        upsert_stack_tx(&tx, stack)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_stack(&self, id: StackId) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("UPDATE files SET version_stack_id=NULL WHERE version_stack_id=?1", params![id as i64])?;
        tx.execute("DELETE FROM version_stack_members WHERE stack_id=?1", params![id as i64])?;
        tx.execute("DELETE FROM version_stacks WHERE id=?1", params![id as i64])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_stacks(&self) -> Result<Vec<VersionStack>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id, head_file_id, stem_title FROM version_stacks ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)? as StackId,
                r.get::<_, i64>(1)? as FileId,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id, head, title) = r?;
            let mut mstmt = conn.prepare("SELECT file_id FROM version_stack_members WHERE stack_id=?1 ORDER BY ordinal")?;
            let members: Vec<FileId> = mstmt
                .query_map(params![id as i64], |m| Ok(m.get::<_, i64>(0)? as FileId))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            out.push(VersionStack {
                id,
                member_file_ids: members,
                head_file_id: head,
                stem_title: title,
            });
        }
        Ok(out)
    }

    pub fn get_stack(&self, id: StackId) -> Result<Option<VersionStack>> {
        Ok(self.list_stacks()?.into_iter().find(|s| s.id == id))
    }

    pub fn replace_islands(&self, islands: &[ClusterIsland]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM islands", [])?;
        {
            let mut stmt = tx.prepare(ISLAND_UPSERT_SQL)?;
            for isl in islands {
                bind_island(&mut stmt, isl)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_island(&self, island: &ClusterIsland) -> Result<()> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(ISLAND_UPSERT_SQL)?;
        bind_island(&mut stmt, island)?;
        Ok(())
    }

    pub fn delete_island(&self, id: IslandId) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM islands WHERE id=?1", params![id as i64])?;
        Ok(())
    }

    pub fn list_islands(&self) -> Result<Vec<ClusterIsland>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id, inferred_title, centroid_x, centroid_y, bounding_radius, is_pinned, boundary_polygon, member_count, keywords FROM islands ORDER BY id")?;
        let rows = stmt.query_map([], row_to_island)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_island(&self, id: IslandId) -> Result<Option<ClusterIsland>> {
        Ok(self.list_islands()?.into_iter().find(|i| i.id == id))
    }

    pub fn set_island_pinned(&self, id: IslandId, pinned: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE islands SET is_pinned=?2 WHERE id=?1", params![id as i64, pinned as i64])?;
        Ok(())
    }

    pub fn update_island_position(&self, id: IslandId, x: f64, y: f64, pinned: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE islands SET centroid_x=?2, centroid_y=?3, is_pinned=?4 WHERE id=?1",
            params![id as i64, x, y, pinned as i64],
        )?;
        Ok(())
    }

    /// Replace the whole graph in one transaction. Used by the initial cold scan.
    pub fn replace_graph(
        &self,
        files: &[FileNode],
        features: &[FileFeatures],
        stacks: &[VersionStack],
        edges: &[LineageEdge],
        islands: &[ClusterIsland],
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        conn.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA cache_size=-262144; PRAGMA locking_mode=EXCLUSIVE;")?;
        let result = (|| -> Result<()> {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "DROP INDEX IF EXISTS idx_files_island;
             DROP INDEX IF EXISTS idx_files_stack;
             DROP INDEX IF EXISTS idx_files_hash;
             DROP INDEX IF EXISTS idx_edges_source;
             DROP INDEX IF EXISTS idx_edges_target;",
        )?;
        tx.execute("DELETE FROM lineage_edges", [])?;
        tx.execute("DELETE FROM version_stack_members", [])?;
        tx.execute("DELETE FROM version_stacks", [])?;
        tx.execute("DELETE FROM file_features", [])?;
        tx.execute("DELETE FROM files", [])?;
        tx.execute("DELETE FROM islands", [])?;
        let t = std::time::Instant::now();
        {
            let mut fstmt = tx.prepare(FILE_INSERT_SQL)?;
            for node in files {
                bind_file(&mut fstmt, node)?;
            }
        }
        eprintln!("[store] files {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        {
            let mut featstmt = tx.prepare(FEATURE_INSERT_SQL)?;
            for feat in features {
                bind_feature(&mut featstmt, feat)?;
            }
        }
        eprintln!("[store] features {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        replace_stacks_tx_fast(&tx, stacks)?;
        eprintln!("[store] stacks {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        {
            let mut estmt = tx.prepare(
                "INSERT INTO lineage_edges(edge_id, source_file_id, target_file_id, relation_type, confidence, evidence_detail) VALUES(?1,?2,?3,?4,?5,?6)",
            )?;
            for e in edges {
                estmt.execute(params![
                    e.edge_id as i64,
                    e.source_file_id as i64,
                    e.target_file_id as i64,
                    e.relation_type.as_str(),
                    e.confidence,
                    e.evidence_detail
                ])?;
            }
        }
        eprintln!("[store] edges {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        {
            let mut istmt = tx.prepare(ISLAND_INSERT_SQL)?;
            for isl in islands {
                bind_island(&mut istmt, isl)?;
            }
        }
        eprintln!("[store] islands {} ms", t.elapsed().as_millis());
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_files_island ON files(island_id);
             CREATE INDEX IF NOT EXISTS idx_files_stack ON files(version_stack_id);
             CREATE INDEX IF NOT EXISTS idx_files_hash ON files(blake3_hash);
             CREATE INDEX IF NOT EXISTS idx_edges_source ON lineage_edges(source_file_id);
             CREATE INDEX IF NOT EXISTS idx_edges_target ON lineage_edges(target_file_id);",
        )?;
        let t = std::time::Instant::now();
        tx.commit()?;
        eprintln!("[store] commit {} ms", t.elapsed().as_millis());
        Ok(())
        })();
        let _ = conn.execute_batch("PRAGMA locking_mode=NORMAL; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;");
        result
    }

    pub fn export_topology(&self, island_id: Option<IslandId>) -> Result<TopologyExport> {
        let all_islands = self.list_islands()?;
        let all_files = self.list_files()?;
        let all_stacks = self.list_stacks()?;
        let all_edges = self.list_edges()?;
        let (islands, files): (Vec<_>, Vec<_>) = if let Some(iid) = island_id {
            (
                all_islands.into_iter().filter(|i| i.id == iid).collect(),
                all_files.into_iter().filter(|f| f.island_id == iid).collect(),
            )
        } else {
            (all_islands, all_files)
        };
        let file_ids: HashSet<FileId> = files.iter().map(|f| f.id).collect();
        let stacks: Vec<VersionStack> = all_stacks
            .into_iter()
            .filter(|s| s.member_file_ids.iter().any(|id| file_ids.contains(id)))
            .collect();
        let edges: Vec<LineageEdge> = all_edges
            .into_iter()
            .filter(|e| file_ids.contains(&e.source_file_id) && file_ids.contains(&e.target_file_id))
            .collect();
        Ok(TopologyExport {
            format: "lineagefs-topology/v1".to_string(),
            exported_at_ms: now_ms(),
            islands,
            version_stacks: stacks,
            nodes: files,
            edges,
        })
    }

    /// Validate a topology export before importing it. The import only
    /// replaces graph rows; physical files are never moved or modified.
    pub fn validate_topology(topo: &TopologyExport) -> Result<()> {
        if topo.format != "lineagefs-topology/v1" {
            return Err(StoreError::Invalid(format!(
                "unsupported topology format: {}",
                topo.format
            )));
        }
        if topo.nodes.is_empty() {
            return Err(StoreError::Invalid("topology has no nodes".into()));
        }
        if topo.nodes.len() > 200_000 {
            return Err(StoreError::Invalid("topology has too many nodes (max 200000)".into()));
        }
        if topo.edges.len() > 2_000_000 {
            return Err(StoreError::Invalid("topology has too many edges (max 2000000)".into()));
        }
        let mut node_ids: HashSet<FileId> = HashSet::with_capacity(topo.nodes.len());
        for node in &topo.nodes {
            if node.id == 0 {
                return Err(StoreError::Invalid("node id must be non-zero".into()));
            }
            if !node_ids.insert(node.id) {
                return Err(StoreError::Invalid(format!("duplicate node id {}", node.id)));
            }
            if node.file_name.trim().is_empty() {
                return Err(StoreError::Invalid(format!("node {} has empty file_name", node.id)));
            }
        }
        let mut island_ids: HashSet<IslandId> = HashSet::with_capacity(topo.islands.len());
        for island in &topo.islands {
            if island.id == 0 || !island_ids.insert(island.id) {
                return Err(StoreError::Invalid(format!("invalid or duplicate island id {}", island.id)));
            }
        }
        let mut stack_ids: HashSet<StackId> = HashSet::with_capacity(topo.version_stacks.len());
        for stack in &topo.version_stacks {
            if stack.id == 0 || !stack_ids.insert(stack.id) {
                return Err(StoreError::Invalid(format!("invalid or duplicate stack id {}", stack.id)));
            }
            if stack.member_file_ids.is_empty() {
                return Err(StoreError::Invalid(format!("stack {} has no members", stack.id)));
            }
            for member in &stack.member_file_ids {
                if !node_ids.contains(member) {
                    return Err(StoreError::Invalid(format!("stack {} references missing file {}", stack.id, member)));
                }
            }
            if !node_ids.contains(&stack.head_file_id) {
                return Err(StoreError::Invalid(format!("stack {} head file {} is missing", stack.id, stack.head_file_id)));
            }
        }
        for node in &topo.nodes {
            if node.island_id != 0 && !island_ids.contains(&node.island_id) {
                return Err(StoreError::Invalid(format!(
                    "node {} references missing island {}",
                    node.id, node.island_id
                )));
            }
            if let Some(sid) = node.version_stack_id {
                if !stack_ids.contains(&sid) {
                    return Err(StoreError::Invalid(format!(
                        "node {} references missing stack {}",
                        node.id, sid
                    )));
                }
            }
        }
        let mut edge_ids: HashSet<u64> = HashSet::with_capacity(topo.edges.len());
        for edge in &topo.edges {
            if edge.edge_id == 0 || !edge_ids.insert(edge.edge_id) {
                return Err(StoreError::Invalid(format!("invalid or duplicate edge id {}", edge.edge_id)));
            }
            if !node_ids.contains(&edge.source_file_id) || !node_ids.contains(&edge.target_file_id) {
                return Err(StoreError::Invalid(format!(
                    "edge {} references missing file ({} -> {})",
                    edge.edge_id, edge.source_file_id, edge.target_file_id
                )));
            }
        }
        Ok(())
    }

    /// Import a validated topology JSON into the graph store. Features are
    /// intentionally empty (the export format is topology-only); QuickLook
    /// still reads raw files from the imported node paths.
    pub fn import_topology(&self, topo: &TopologyExport) -> Result<ImportSummary> {
        Self::validate_topology(topo)?;
        self.replace_graph(
            &topo.nodes,
            &[],
            &topo.version_stacks,
            &topo.edges,
            &topo.islands,
        )?;
        Ok(ImportSummary {
            files: topo.nodes.len(),
            islands: topo.islands.len(),
            stacks: topo.version_stacks.len(),
            edges: topo.edges.len(),
        })
    }

    /// Read-only preview of the physical moves `archive_old_versions` would perform.
    pub fn preview_archive_old_versions(&self, stack_id: StackId) -> Result<ArchivePreview> {
        let stack = self
            .get_stack(stack_id)?
            .ok_or_else(|| StoreError::NotFound(format!("version stack {stack_id}")))?;
        if stack.member_file_ids.len() < 2 {
            return Err(StoreError::Invalid("stack has no old versions".into()));
        }
        let head = self
            .get_file(stack.head_file_id)?
            .ok_or_else(|| StoreError::NotFound(format!("head file {}", stack.head_file_id)))?;
        let old_files: Vec<FileNode> = stack
            .member_file_ids
            .iter()
            .filter(|id| **id != stack.head_file_id)
            .map(|fid| {
                self.get_file(*fid)?
                    .ok_or_else(|| StoreError::NotFound(format!("file {fid}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let head_dir = Path::new(&head.absolute_path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let archive_root = head_dir.join(".lineage_archive").join(sanitize_component(&stack.stem_title));
        let mut moves = Vec::with_capacity(old_files.len());
        let mut total_bytes = 0u64;
        for file in &old_files {
            let original = PathBuf::from(&file.absolute_path);
            let target = archive_target_path(&archive_root, &original, file.id);
            let meta = std::fs::metadata(&original).ok();
            let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(file.size_bytes);
            total_bytes += size_bytes;
            let file_name = original
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| file.file_name.clone());
            moves.push(ArchivePreviewMove {
                file_id: file.id,
                file_name,
                original_path: file.absolute_path.clone(),
                target_path: target.to_string_lossy().to_string(),
                size_bytes,
                exists: original.exists(),
            });
        }
        Ok(ArchivePreview {
            stack_id,
            stem_title: stack.stem_title,
            head_file_id: stack.head_file_id,
            head_path: head.absolute_path,
            total_files: moves.len(),
            total_bytes,
            moves,
        })
    }

    /// Read-only preview of the physical moves `restore_archive` would perform.
    pub fn preview_restore_archive(&self, transaction_id: u64) -> Result<RestorePreview> {
        let conn = self.conn.lock();
        let (status, note): (String, String) = conn
            .query_row(
                "SELECT status, note FROM archive_transactions WHERE id=?1",
                params![transaction_id as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("archive transaction {transaction_id}")))?;
        let mut stmt = conn.prepare(
            "SELECT m.file_id, m.original_path, m.archived_path, COALESCE(f.size_bytes, 0) FROM archive_moves m LEFT JOIN files f ON f.id = m.file_id WHERE m.transaction_id=?1 ORDER BY m.id",
        )?;
        let rows = stmt.query_map(params![transaction_id as i64], |r| {
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)? as u64,
            ))
        })?;
        let mut moves = Vec::new();
        let mut total_bytes = 0u64;
        for r in rows {
            let (file_id, original_path, archived_path, db_size) = r?;
            let archived = PathBuf::from(&archived_path);
            let original = PathBuf::from(&original_path);
            let archived_exists = archived.exists();
            let original_exists = original.exists();
            let size_bytes = std::fs::metadata(&archived).map(|m| m.len()).unwrap_or(db_size);
            total_bytes += size_bytes;
            moves.push(RestorePreviewMove {
                file_id,
                original_path,
                archived_path,
                size_bytes,
                archived_exists,
                original_exists,
            });
        }
        Ok(RestorePreview {
            transaction_id,
            status,
            note,
            total_files: moves.len(),
            total_bytes,
            moves,
        })
    }

    /// Explicit physical archive: move v1..v(N-1) into `.lineage_archive/`
    /// with a rollback transaction log.
    pub fn archive_old_versions(&self, stack_id: StackId) -> Result<ArchiveTransaction> {
        let stack = self
            .get_stack(stack_id)?
            .ok_or_else(|| StoreError::NotFound(format!("version stack {stack_id}")))?;
        if stack.member_file_ids.len() < 2 {
            return Err(StoreError::Invalid("stack has no old versions".into()));
        }
        let head = self
            .get_file(stack.head_file_id)?
            .ok_or_else(|| StoreError::NotFound(format!("head file {}", stack.head_file_id)))?;
        let old_files: Vec<FileNode> = stack
            .member_file_ids
            .iter()
            .filter(|id| **id != stack.head_file_id)
            .map(|fid| {
                self.get_file(*fid)?
                    .ok_or_else(|| StoreError::NotFound(format!("file {fid}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let head_dir = Path::new(&head.absolute_path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let archive_root = head_dir.join(".lineage_archive").join(sanitize_component(&stack.stem_title));
        std::fs::create_dir_all(&archive_root).map_err(|e| {
            StoreError::Invalid(format!("failed to create archive directory {}: {e}", archive_root.display()))
        })?;

        let created_at = now_ms();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO archive_transactions(kind, status, created_at_ms, note) VALUES('archive_old_versions', 'pending', ?1, ?2)",
            params![created_at, format!("stack {} ({})", stack.id, stack.stem_title)],
        )?;
        let tx_id = tx.last_insert_rowid() as u64;

        let mut moves: Vec<ArchiveMove> = Vec::new();
        let mut moved_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut result: Result<()> = Ok(());
        for file in &old_files {
            let fid = &file.id;
            let original = PathBuf::from(&file.absolute_path);
            if !original.exists() {
                result = Err(StoreError::NotFound(format!("physical file {}", original.display())));
                break;
            }
            let target = archive_target_path(&archive_root, &original, *fid);
            match std::fs::rename(&original, &target) {
                Ok(()) => {
                    moved_pairs.push((original.clone(), target.clone()));
                    let moved_at = now_ms();
                    tx.execute(
                        "INSERT INTO archive_moves(transaction_id, file_id, original_path, archived_path, moved_at_ms) VALUES(?1,?2,?3,?4,?5)",
                        params![tx_id as i64, *fid as i64, original.to_string_lossy(), target.to_string_lossy(), moved_at],
                    )?;
                    let move_id = tx.last_insert_rowid() as u64;
                    tx.execute(
                        "UPDATE files SET absolute_path=?2, archived=1 WHERE id=?1",
                        params![*fid as i64, target.to_string_lossy()],
                    )?;
                    moves.push(ArchiveMove {
                        id: move_id,
                        transaction_id: tx_id,
                        file_id: *fid,
                        original_path: original.to_string_lossy().to_string(),
                        archived_path: target.to_string_lossy().to_string(),
                        moved_at_ms: moved_at,
                    });
                }
                Err(e) => {
                    result = Err(StoreError::Invalid(format!(
                        "failed to move {} to {}: {e}",
                        original.display(),
                        target.display()
                    )));
                    break;
                }
            }
        }
        if let Err(e) = result {
            // Roll back physical moves already performed.
            for (orig, arch) in moved_pairs.iter().rev() {
                let _ = std::fs::rename(arch, orig);
            }
            let _ = tx.execute(
                "UPDATE archive_transactions SET status='failed' WHERE id=?1",
                params![tx_id as i64],
            );
            let _ = tx.commit();
            return Err(e);
        }
        tx.execute(
            "UPDATE archive_transactions SET status='committed' WHERE id=?1",
            params![tx_id as i64],
        )?;
        tx.commit()?;
        Ok(ArchiveTransaction {
            id: tx_id,
            kind: "archive_old_versions".to_string(),
            status: "committed".to_string(),
            created_at_ms: created_at,
            restored_at_ms: None,
            note: format!("stack {} ({})", stack.id, stack.stem_title),
            moves,
        })
    }

    pub fn restore_archive(&self, transaction_id: u64) -> Result<ArchiveTransaction> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let (kind, status, created_at, _restored_at, note): (String, String, i64, Option<i64>, String) = tx
            .query_row(
                "SELECT kind, status, created_at_ms, restored_at_ms, note FROM archive_transactions WHERE id=?1",
                params![transaction_id as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("archive transaction {transaction_id}")))?;
        if status != "committed" {
            return Err(StoreError::Invalid(format!(
                "transaction {transaction_id} is {status}, not committed"
            )));
        }
        let mut moves: Vec<ArchiveMove> = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT id, transaction_id, file_id, original_path, archived_path, moved_at_ms FROM archive_moves WHERE transaction_id=?1 ORDER BY id DESC")?;
            let rows = stmt.query_map(params![transaction_id as i64], |r| {
                Ok(ArchiveMove {
                    id: r.get::<_, i64>(0)? as u64,
                    transaction_id: r.get::<_, i64>(1)? as u64,
                    file_id: r.get::<_, i64>(2)? as u64,
                    original_path: r.get(3)?,
                    archived_path: r.get(4)?,
                    moved_at_ms: r.get(5)?,
                })
            })?;
            for r in rows {
                moves.push(r?);
            }
        }
        let mut restored: Vec<(PathBuf, PathBuf)> = Vec::new();
        for m in &moves {
            let archived = PathBuf::from(&m.archived_path);
            let original = PathBuf::from(&m.original_path);
            if !archived.exists() {
                for (orig, arch) in restored.iter().rev() {
                    let _ = std::fs::rename(orig, arch);
                }
                return Err(StoreError::NotFound(format!("archived file {}", archived.display())));
            }
            if original.exists() {
                for (orig, arch) in restored.iter().rev() {
                    let _ = std::fs::rename(orig, arch);
                }
                return Err(StoreError::Invalid(format!(
                    "original path already exists: {}",
                    original.display()
                )));
            }
            if let Some(parent) = original.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    StoreError::Invalid(format!("failed to create restore directory {}: {e}", parent.display()))
                })?;
            }
            std::fs::rename(&archived, &original).map_err(|e| {
                StoreError::Invalid(format!(
                    "failed to restore {} to {}: {e}",
                    archived.display(),
                    original.display()
                ))
            })?;
            restored.push((original.clone(), archived.clone()));
            tx.execute(
                "UPDATE files SET absolute_path=?2, archived=0 WHERE id=?1",
                params![m.file_id as i64, m.original_path],
            )?;
        }
        let restored_at_ms = now_ms();
        tx.execute(
            "UPDATE archive_transactions SET status='restored', restored_at_ms=?2 WHERE id=?1",
            params![transaction_id as i64, restored_at_ms],
        )?;
        tx.commit()?;
        moves.reverse();
        Ok(ArchiveTransaction {
            id: transaction_id,
            kind,
            status: "restored".to_string(),
            created_at_ms: created_at,
            restored_at_ms: Some(restored_at_ms),
            note,
            moves,
        })
    }

    pub fn list_archive_transactions(&self) -> Result<Vec<ArchiveTransaction>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id, kind, status, created_at_ms, restored_at_ms, note FROM archive_transactions ORDER BY id DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id, kind, status, created_at_ms, restored_at_ms, note) = r?;
            let mut mstmt = conn.prepare("SELECT id, transaction_id, file_id, original_path, archived_path, moved_at_ms FROM archive_moves WHERE transaction_id=?1 ORDER BY id")?;
            let moves: Vec<ArchiveMove> = mstmt
                .query_map(params![id as i64], |m| {
                    Ok(ArchiveMove {
                        id: m.get::<_, i64>(0)? as u64,
                        transaction_id: m.get::<_, i64>(1)? as u64,
                        file_id: m.get::<_, i64>(2)? as u64,
                        original_path: m.get(3)?,
                        archived_path: m.get(4)?,
                        moved_at_ms: m.get(5)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            out.push(ArchiveTransaction {
                id,
                kind,
                status,
                created_at_ms,
                restored_at_ms,
                note,
                moves,
            });
        }
        Ok(out)
    }

    pub fn save_thumbnail(&self, file_id: FileId, width: u32, height: u32, format: &str, data: &[u8]) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO thumbnails(file_id, width, height, format, data, updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(file_id) DO UPDATE SET width=excluded.width, height=excluded.height, format=excluded.format, data=excluded.data, updated_at_ms=excluded.updated_at_ms",
            params![file_id as i64, width, height, format, data, now_ms()],
        )?;
        Ok(())
    }

    pub fn get_thumbnail(&self, file_id: FileId) -> Result<Option<(u32, u32, String, Vec<u8>)>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row(
                "SELECT width, height, format, data FROM thumbnails WHERE file_id=?1",
                params![file_id as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
    }
}

const FILE_UPSERT_SQL: &str = "INSERT INTO files(id, uri, blake3_hash, absolute_path, file_name, extension, size_bytes, created_at_ms, modified_at_ms, cdc_chunk_hashes, version_stack_id, island_id, pos_x, pos_y, is_pinned, kind, archived) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17) ON CONFLICT(id) DO UPDATE SET uri=excluded.uri, blake3_hash=excluded.blake3_hash, absolute_path=excluded.absolute_path, file_name=excluded.file_name, extension=excluded.extension, size_bytes=excluded.size_bytes, created_at_ms=excluded.created_at_ms, modified_at_ms=excluded.modified_at_ms, cdc_chunk_hashes=excluded.cdc_chunk_hashes, version_stack_id=excluded.version_stack_id, island_id=excluded.island_id, pos_x=excluded.pos_x, pos_y=excluded.pos_y, is_pinned=excluded.is_pinned, kind=excluded.kind, archived=excluded.archived";

const FEATURE_UPSERT_SQL: &str = "INSERT INTO file_features(file_id, text_excerpt, embedding, minhash, page_count, sheet_count, payload_kind, payload_bytes, chunk_count, keywords) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(file_id) DO UPDATE SET text_excerpt=excluded.text_excerpt, embedding=excluded.embedding, minhash=excluded.minhash, page_count=excluded.page_count, sheet_count=excluded.sheet_count, payload_kind=excluded.payload_kind, payload_bytes=excluded.payload_bytes, chunk_count=excluded.chunk_count, keywords=excluded.keywords";

const FILE_INSERT_SQL: &str = "INSERT INTO files(id, uri, blake3_hash, absolute_path, file_name, extension, size_bytes, created_at_ms, modified_at_ms, cdc_chunk_hashes, version_stack_id, island_id, pos_x, pos_y, is_pinned, kind, archived) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)";

const FEATURE_INSERT_SQL: &str = "INSERT INTO file_features(file_id, text_excerpt, embedding, minhash, page_count, sheet_count, payload_kind, payload_bytes, chunk_count, keywords) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)";

const ISLAND_INSERT_SQL: &str = "INSERT INTO islands(id, inferred_title, centroid_x, centroid_y, bounding_radius, is_pinned, boundary_polygon, member_count, keywords) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)";

const ISLAND_UPSERT_SQL: &str = "INSERT INTO islands(id, inferred_title, centroid_x, centroid_y, bounding_radius, is_pinned, boundary_polygon, member_count, keywords) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(id) DO UPDATE SET inferred_title=excluded.inferred_title, centroid_x=excluded.centroid_x, centroid_y=excluded.centroid_y, bounding_radius=excluded.bounding_radius, is_pinned=excluded.is_pinned, boundary_polygon=excluded.boundary_polygon, member_count=excluded.member_count, keywords=excluded.keywords";

fn configure(conn: &Connection) -> Result<()> {
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    conn.execute_batch(
        "PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;
         PRAGMA temp_store=MEMORY;
         PRAGMA mmap_size=268435456;
         PRAGMA busy_timeout=5000;
         PRAGMA wal_autocheckpoint=1000;",
    )?;
    Ok(())
}

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    uri TEXT NOT NULL,
    blake3_hash TEXT NOT NULL,
    absolute_path TEXT NOT NULL UNIQUE,
    file_name TEXT NOT NULL,
    extension TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    modified_at_ms INTEGER NOT NULL,
    cdc_chunk_hashes BLOB NOT NULL,
    version_stack_id INTEGER,
    island_id INTEGER NOT NULL DEFAULT 0,
    pos_x REAL NOT NULL DEFAULT 0,
    pos_y REAL NOT NULL DEFAULT 0,
    is_pinned INTEGER NOT NULL DEFAULT 0,
    kind TEXT NOT NULL DEFAULT 'other',
    archived INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_files_island ON files(island_id);
CREATE INDEX IF NOT EXISTS idx_files_stack ON files(version_stack_id);
CREATE INDEX IF NOT EXISTS idx_files_hash ON files(blake3_hash);
CREATE TABLE IF NOT EXISTS file_features (
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    text_excerpt TEXT NOT NULL,
    embedding BLOB NOT NULL,
    minhash BLOB NOT NULL,
    page_count INTEGER NOT NULL DEFAULT 0,
    sheet_count INTEGER NOT NULL DEFAULT 0,
    payload_kind TEXT NOT NULL DEFAULT '',
    payload_bytes INTEGER NOT NULL DEFAULT 0,
    chunk_count INTEGER NOT NULL DEFAULT 0,
    keywords TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS version_stacks (
    id INTEGER PRIMARY KEY,
    head_file_id INTEGER NOT NULL,
    stem_title TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS version_stack_members (
    stack_id INTEGER NOT NULL,
    file_id INTEGER NOT NULL,
    ordinal INTEGER NOT NULL,
    PRIMARY KEY (stack_id, file_id)
);
CREATE TABLE IF NOT EXISTS lineage_edges (
    edge_id INTEGER PRIMARY KEY,
    source_file_id INTEGER NOT NULL,
    target_file_id INTEGER NOT NULL,
    relation_type TEXT NOT NULL,
    confidence REAL NOT NULL,
    evidence_detail TEXT NOT NULL,
    UNIQUE(source_file_id, target_file_id, relation_type)
);
CREATE INDEX IF NOT EXISTS idx_edges_source ON lineage_edges(source_file_id);
CREATE INDEX IF NOT EXISTS idx_edges_target ON lineage_edges(target_file_id);
CREATE TABLE IF NOT EXISTS islands (
    id INTEGER PRIMARY KEY,
    inferred_title TEXT NOT NULL,
    centroid_x REAL NOT NULL,
    centroid_y REAL NOT NULL,
    bounding_radius REAL NOT NULL,
    is_pinned INTEGER NOT NULL DEFAULT 0,
    boundary_polygon TEXT NOT NULL DEFAULT '[]',
    member_count INTEGER NOT NULL DEFAULT 0,
    keywords TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS archive_transactions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    restored_at_ms INTEGER,
    note TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS archive_moves (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    transaction_id INTEGER NOT NULL,
    file_id INTEGER NOT NULL,
    original_path TEXT NOT NULL,
    archived_path TEXT NOT NULL,
    moved_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS thumbnails (
    file_id INTEGER PRIMARY KEY,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    format TEXT NOT NULL,
    data BLOB NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
"#,
    )?;
    Ok(())
}

fn upsert_file_tx(tx: &Transaction<'_>, node: &FileNode, features: &FileFeatures) -> Result<()> {
    let mut fstmt = tx.prepare(FILE_UPSERT_SQL)?;
    bind_file(&mut fstmt, node)?;
    let mut featstmt = tx.prepare(FEATURE_UPSERT_SQL)?;
    bind_feature(&mut featstmt, features)?;
    Ok(())
}

fn bind_file(stmt: &mut rusqlite::Statement<'_>, node: &FileNode) -> Result<()> {
    let chunks = u64s_to_bytes(&node.cdc_chunk_hashes);
    stmt.execute(params![
        node.id as i64,
        node.uri,
        node.blake3_hash,
        node.absolute_path,
        node.file_name,
        node.extension,
        node.size_bytes as i64,
        node.created_at_ms,
        node.modified_at_ms,
        chunks,
        node.version_stack_id.map(|v| v as i64),
        node.island_id as i64,
        node.pos_x,
        node.pos_y,
        node.is_pinned as i64,
        kind_to_str(node.kind),
        node.archived as i64
    ])?;
    Ok(())
}

fn bind_feature(stmt: &mut rusqlite::Statement<'_>, f: &FileFeatures) -> Result<()> {
    let emb = embedding_to_bytes(&f.embedding);
    let mh = minhash_to_bytes(&f.minhash);
    let kws = serde_json::to_string(&f.keywords)?;
    stmt.execute(params![
        f.file_id as i64,
        f.text_excerpt,
        emb,
        mh,
        f.page_count as i64,
        f.sheet_count as i64,
        f.payload_kind,
        f.payload_bytes as i64,
        f.chunk_count as i64,
        kws
    ])?;
    Ok(())
}

fn bind_island(stmt: &mut rusqlite::Statement<'_>, isl: &ClusterIsland) -> Result<()> {
    let poly = serde_json::to_string(&isl.boundary_polygon)?;
    let kws = serde_json::to_string(&isl.keywords)?;
    stmt.execute(params![
        isl.id as i64,
        isl.inferred_title,
        isl.centroid_x,
        isl.centroid_y,
        isl.bounding_radius,
        isl.is_pinned as i64,
        poly,
        isl.member_count as i64,
        kws
    ])?;
    Ok(())
}

fn replace_stacks_tx_fast(tx: &Transaction<'_>, stacks: &[VersionStack]) -> Result<()> {
    tx.execute("DELETE FROM version_stack_members", [])?;
    tx.execute("DELETE FROM version_stacks", [])?;
    let mut sstmt = tx.prepare(
        "INSERT INTO version_stacks(id, head_file_id, stem_title) VALUES(?1,?2,?3)",
    )?;
    let mut mstmt = tx.prepare(
        "INSERT INTO version_stack_members(stack_id, file_id, ordinal) VALUES(?1,?2,?3)",
    )?;
    for s in stacks {
        sstmt.execute(params![s.id as i64, s.head_file_id as i64, s.stem_title])?;
        for (ord, fid) in s.member_file_ids.iter().enumerate() {
            mstmt.execute(params![s.id as i64, *fid as i64, ord as i64])?;
        }
    }
    Ok(())
}

fn replace_stacks_tx(tx: &Transaction<'_>, stacks: &[VersionStack]) -> Result<()> {
    tx.execute("UPDATE files SET version_stack_id=NULL", [])?;
    tx.execute("DELETE FROM version_stack_members", [])?;
    tx.execute("DELETE FROM version_stacks", [])?;
    for s in stacks {
        upsert_stack_tx(tx, s)?;
    }
    Ok(())
}

fn upsert_stack_tx(tx: &Transaction<'_>, stack: &VersionStack) -> Result<()> {
    tx.execute(
        "INSERT INTO version_stacks(id, head_file_id, stem_title) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET head_file_id=excluded.head_file_id, stem_title=excluded.stem_title",
        params![stack.id as i64, stack.head_file_id as i64, stack.stem_title],
    )?;
    tx.execute("DELETE FROM version_stack_members WHERE stack_id=?1", params![stack.id as i64])?;
    for (ord, fid) in stack.member_file_ids.iter().enumerate() {
        tx.execute(
            "INSERT OR REPLACE INTO version_stack_members(stack_id, file_id, ordinal) VALUES(?1,?2,?3)",
            params![stack.id as i64, *fid as i64, ord as i64],
        )?;
        tx.execute(
            "UPDATE files SET version_stack_id=?2 WHERE id=?1",
            params![*fid as i64, stack.id as i64],
        )?;
    }
    Ok(())
}

fn row_to_file(r: &rusqlite::Row<'_>) -> rusqlite::Result<FileNode> {
    let chunks: Vec<u8> = r.get("cdc_chunk_hashes")?;
    let kind: String = r.get("kind")?;
    Ok(FileNode {
        id: r.get::<_, i64>("id")? as FileId,
        uri: r.get("uri")?,
        blake3_hash: r.get("blake3_hash")?,
        absolute_path: r.get("absolute_path")?,
        file_name: r.get("file_name")?,
        extension: r.get("extension")?,
        size_bytes: r.get::<_, i64>("size_bytes")? as u64,
        created_at_ms: r.get("created_at_ms")?,
        modified_at_ms: r.get("modified_at_ms")?,
        cdc_chunk_hashes: u64s_from_bytes(&chunks),
        version_stack_id: r.get::<_, Option<i64>>("version_stack_id")?.map(|v| v as StackId),
        island_id: r.get::<_, i64>("island_id")? as IslandId,
        pos_x: r.get("pos_x")?,
        pos_y: r.get("pos_y")?,
        is_pinned: r.get::<_, i64>("is_pinned")? != 0,
        kind: kind_from_str(&kind),
        archived: r.get::<_, i64>("archived")? != 0,
    })
}

fn row_to_features(r: &rusqlite::Row<'_>) -> rusqlite::Result<FileFeatures> {
    let emb: Vec<u8> = r.get(2)?;
    let mh: Vec<u8> = r.get(3)?;
    let kws: String = r.get(9)?;
    Ok(FileFeatures {
        file_id: r.get::<_, i64>(0)? as FileId,
        text_excerpt: r.get(1)?,
        embedding: embedding_from_bytes(&emb),
        minhash: minhash_from_bytes(&mh),
        page_count: r.get::<_, i64>(4)? as u32,
        sheet_count: r.get::<_, i64>(5)? as u32,
        payload_kind: r.get(6)?,
        payload_bytes: r.get::<_, i64>(7)? as u64,
        chunk_count: r.get::<_, i64>(8)? as u32,
        keywords: serde_json::from_str(&kws).unwrap_or_default(),
    })
}

fn row_to_island(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClusterIsland> {
    let poly: String = r.get(6)?;
    let kws: String = r.get(8)?;
    Ok(ClusterIsland {
        id: r.get::<_, i64>(0)? as IslandId,
        inferred_title: r.get(1)?,
        centroid_x: r.get(2)?,
        centroid_y: r.get(3)?,
        bounding_radius: r.get(4)?,
        is_pinned: r.get::<_, i64>(5)? != 0,
        boundary_polygon: serde_json::from_str(&poly).unwrap_or_default(),
        member_count: r.get::<_, i64>(7)? as u32,
        keywords: serde_json::from_str(&kws).unwrap_or_default(),
    })
}

fn u64s_to_bytes(v: &[u64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 8);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn u64s_from_bytes(b: &[u8]) -> Vec<u64> {
    b.chunks_exact(8)
        .map(|c| u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]))
        .collect()
}

fn kind_to_str(k: FileKind) -> &'static str {
    match k {
        FileKind::Document => "document",
        FileKind::Spreadsheet => "spreadsheet",
        FileKind::Presentation => "presentation",
        FileKind::Pdf => "pdf",
        FileKind::Code => "code",
        FileKind::Text => "text",
        FileKind::Image => "image",
        FileKind::Audio => "audio",
        FileKind::Video => "video",
        FileKind::Data => "data",
        FileKind::Archive => "archive",
        FileKind::Ebook => "ebook",
        FileKind::Other => "other",
    }
}

fn kind_from_str(s: &str) -> FileKind {
    match s {
        "document" => FileKind::Document,
        "spreadsheet" => FileKind::Spreadsheet,
        "presentation" => FileKind::Presentation,
        "pdf" => FileKind::Pdf,
        "code" => FileKind::Code,
        "text" => FileKind::Text,
        "image" => FileKind::Image,
        "audio" => FileKind::Audio,
        "video" => FileKind::Video,
        "data" => FileKind::Data,
        "archive" => FileKind::Archive,
        "ebook" => FileKind::Ebook,
        _ => FileKind::Other,
    }
}

fn archive_target_path(archive_root: &Path, original: &Path, fid: FileId) -> PathBuf {
    let file_name = original
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| format!("file_{fid}").into());
    let base = archive_root.join(&file_name);
    if !base.exists() {
        return base;
    }
    let stem = original.file_stem().and_then(|s| s.to_str()).unwrap_or("file").to_string();
    let ext = original.extension().and_then(|s| s.to_str()).unwrap_or("").to_string();
    for n in 1..10_000u32 {
        let candidate = archive_root.join(if ext.is_empty() {
            format!("{stem}__{n}")
        } else {
            format!("{stem}__{n}.{ext}")
        });
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

fn sanitize_component(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "stack".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lineagefs_core::lineage::make_test_node;

    fn sample_graph() -> (Vec<FileNode>, Vec<FileFeatures>, Vec<VersionStack>, Vec<LineageEdge>, Vec<ClusterIsland>) {
        let mut f1 = make_test_node(1, "report_v1.docx", 1000, vec![1, 2, 3]);
        let mut f2 = make_test_node(2, "report_v2.docx", 2000, vec![1, 2, 4]);
        f1.island_id = 1;
        f2.island_id = 1;
        f1.version_stack_id = Some(1);
        f2.version_stack_id = Some(1);
        f1.pos_x = 10.0;
        f2.pos_x = 120.0;
        let files = vec![f1, f2];
        let features = vec![
            FileFeatures { file_id: 1, text_excerpt: "hello".into(), embedding: vec![0.1, 0.2], ..Default::default() },
            FileFeatures { file_id: 2, text_excerpt: "hello!".into(), embedding: vec![0.1, 0.2], ..Default::default() },
        ];
        let stacks = vec![VersionStack { id: 1, member_file_ids: vec![1, 2], head_file_id: 2, stem_title: "report".into() }];
        let edges = vec![LineageEdge { edge_id: 1, source_file_id: 1, target_file_id: 2, relation_type: RelationType::VersionEvolution, confidence: 0.99, evidence_detail: "stem".into() }];
        let islands = vec![ClusterIsland { id: 1, inferred_title: "report".into(), centroid_x: 0.0, centroid_y: 0.0, bounding_radius: 200.0, is_pinned: false, boundary_polygon: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], member_count: 2, keywords: vec!["report".into()] }];
        (files, features, stacks, edges, islands)
    }

    #[test]
    fn wal_and_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("lineagefs.db")).unwrap();
        assert_eq!(store.journal_mode().unwrap().to_lowercase(), "wal");
        let (files, features, stacks, edges, islands) = sample_graph();
        store.replace_graph(&files, &features, &stacks, &edges, &islands).unwrap();
        assert_eq!(store.list_files().unwrap().len(), 2);
        assert_eq!(store.list_edges().unwrap().len(), 1);
        assert_eq!(store.list_stacks().unwrap()[0].member_file_ids, vec![1, 2]);
        assert_eq!(store.list_islands().unwrap()[0].boundary_polygon.len(), 3);
        let f = store.get_file(2).unwrap().unwrap();
        assert_eq!(f.cdc_chunk_hashes, vec![1, 2, 4]);
        let feat = store.get_features(2).unwrap().unwrap();
        assert_eq!(feat.text_excerpt, "hello!");
        let export = store.export_topology(Some(1)).unwrap();
        assert_eq!(export.nodes.len(), 2);
        assert_eq!(export.edges.len(), 1);
    }

    #[test]
    fn topology_import_roundtrip_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("a.db")).unwrap();
        let (files, features, stacks, edges, islands) = sample_graph();
        store.replace_graph(&files, &features, &stacks, &edges, &islands).unwrap();
        let export = store.export_topology(None).unwrap();
        assert_eq!(export.format, "lineagefs-topology/v1");

        let target = Store::open_in_memory().unwrap();
        let summary = target.import_topology(&export).unwrap();
        assert_eq!(summary.files, 2);
        assert_eq!(summary.islands, 1);
        assert_eq!(summary.stacks, 1);
        assert_eq!(summary.edges, 1);
        let roundtrip = target.export_topology(None).unwrap();
        assert_eq!(roundtrip.nodes.len(), 2);
        assert_eq!(roundtrip.version_stacks.len(), 1);
        assert_eq!(roundtrip.edges.len(), 1);
        assert_eq!(roundtrip.islands.len(), 1);

        let mut bad_format = export.clone();
        bad_format.format = "lineagefs-topology/v0".into();
        assert!(matches!(Store::validate_topology(&bad_format), Err(StoreError::Invalid(_))));

        let mut dangling_edge = export.clone();
        dangling_edge.edges[0].target_file_id = 999;
        assert!(matches!(Store::validate_topology(&dangling_edge), Err(StoreError::Invalid(_))));

        let mut duplicate_node = export.clone();
        duplicate_node.nodes[1].id = duplicate_node.nodes[0].id;
        assert!(matches!(Store::validate_topology(&duplicate_node), Err(StoreError::Invalid(_))));

        let mut missing_stack_member = export.clone();
        missing_stack_member.version_stacks[0].member_file_ids.push(999);
        assert!(matches!(Store::validate_topology(&missing_stack_member), Err(StoreError::Invalid(_))));

        let mut empty = export.clone();
        empty.nodes.clear();
        assert!(matches!(Store::validate_topology(&empty), Err(StoreError::Invalid(_))));
    }

    #[test]
    fn archive_and_restore_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let p1 = root.join("report_v1.docx");
        let p2 = root.join("report_v2.docx");
        std::fs::write(&p1, b"v1").unwrap();
        std::fs::write(&p2, b"v2").unwrap();
        let mut f1 = make_test_node(1, "report_v1.docx", 1000, vec![1]);
        let mut f2 = make_test_node(2, "report_v2.docx", 2000, vec![2]);
        f1.absolute_path = p1.to_string_lossy().to_string();
        f2.absolute_path = p2.to_string_lossy().to_string();
        f1.island_id = 1;
        f2.island_id = 1;
        f1.version_stack_id = Some(1);
        f2.version_stack_id = Some(1);
        let store = Store::open(dir.path().join("lineagefs.db")).unwrap();
        store
            .replace_graph(
                &[f1, f2],
                &[FileFeatures { file_id: 1, ..Default::default() }, FileFeatures { file_id: 2, ..Default::default() }],
                &[VersionStack { id: 1, member_file_ids: vec![1, 2], head_file_id: 2, stem_title: "report".into() }],
                &[],
                &[],
            )
            .unwrap();
        let preview = store.preview_archive_old_versions(1).unwrap();
        assert_eq!(preview.stack_id, 1);
        assert_eq!(preview.total_files, 1);
        assert_eq!(preview.total_bytes, 2);
        assert_eq!(preview.moves[0].file_id, 1);
        assert_eq!(preview.moves[0].file_name, "report_v1.docx");
        assert!(preview.moves[0].exists);
        assert!(preview.moves[0].target_path.contains(".lineage_archive"));
        let tx = store.archive_old_versions(1).unwrap();
        assert_eq!(tx.status, "committed");
        assert_eq!(tx.moves.len(), 1);
        assert_eq!(tx.moves[0].archived_path, preview.moves[0].target_path);
        let restore_preview = store.preview_restore_archive(tx.id).unwrap();
        assert_eq!(restore_preview.transaction_id, tx.id);
        assert_eq!(restore_preview.status, "committed");
        assert_eq!(restore_preview.total_files, 1);
        assert_eq!(restore_preview.total_bytes, 2);
        assert!(restore_preview.moves[0].archived_exists);
        assert!(!restore_preview.moves[0].original_exists);
        let history = store.list_archive_transactions().unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, tx.id);
        assert_eq!(history[0].status, "committed");
        assert_eq!(history[0].moves.len(), 1);
        assert!(!p1.exists());
        assert!(Path::new(&tx.moves[0].archived_path).exists());
        assert!(p2.exists());
        let audit_committed = store.audit_archive().unwrap();
        assert!(audit_committed.ok, "{:?}", audit_committed.issues);
        assert_eq!(audit_committed.committed, 1);
        assert_eq!(audit_committed.total_moves, 1);
        let restored = store.restore_archive(tx.id).unwrap();
        assert_eq!(restored.status, "restored");
        let history = store.list_archive_transactions().unwrap();
        assert_eq!(history[0].status, "restored");
        assert!(history[0].restored_at_ms.is_some());
        assert!(p1.exists());
        assert_eq!(std::fs::read(&p1).unwrap(), b"v1");
        assert!(!Path::new(&tx.moves[0].archived_path).exists());
        let audit_restored = store.audit_archive().unwrap();
        assert!(audit_restored.ok, "{:?}", audit_restored.issues);
        assert_eq!(audit_restored.restored, 1);
        let rearchived = store.archive_old_versions(1).unwrap();
        assert_eq!(rearchived.status, "committed");
        let audit_rearchived = store.audit_archive().unwrap();
        assert!(audit_rearchived.ok, "{:?}", audit_rearchived.issues);
        assert_eq!(audit_rearchived.restored, 1);
        assert_eq!(audit_rearchived.committed, 1);
        assert_eq!(store.integrity_check().unwrap(), vec!["ok".to_string()]);
        let report = store.compact().unwrap();
        assert!(report.db_bytes_after > 0);
        assert_eq!(report.saved_bytes, report.db_bytes_before as i64 - report.db_bytes_after as i64);
    }

    #[test]
    fn archive_audit_reports_missing_and_occupied_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let p1 = root.join("report_v1.docx");
        let p2 = root.join("report_v2.docx");
        std::fs::write(&p1, b"v1").unwrap();
        std::fs::write(&p2, b"v2").unwrap();
        let mut f1 = make_test_node(1, "report_v1.docx", 1000, vec![1]);
        let mut f2 = make_test_node(2, "report_v2.docx", 2000, vec![2]);
        f1.absolute_path = p1.to_string_lossy().to_string();
        f2.absolute_path = p2.to_string_lossy().to_string();
        f1.version_stack_id = Some(1);
        f2.version_stack_id = Some(1);
        let store = Store::open(dir.path().join("lineagefs.db")).unwrap();
        store
            .replace_graph(
                &[f1, f2],
                &[FileFeatures { file_id: 1, ..Default::default() }, FileFeatures { file_id: 2, ..Default::default() }],
                &[VersionStack { id: 1, member_file_ids: vec![1, 2], head_file_id: 2, stem_title: "report".into() }],
                &[],
                &[],
            )
            .unwrap();
        let tx = store.archive_old_versions(1).unwrap();
        std::fs::write(&p1, b"occupied").unwrap();
        let audit = store.audit_archive().unwrap();
        assert!(!audit.ok);
        assert!(audit.issues.iter().any(|i| i.kind == "original_occupied" && i.transaction_id == tx.id));
    }
}
