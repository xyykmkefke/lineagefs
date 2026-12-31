use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use lineagefs_core::model::{ArchiveAudit, ArchiveBackup};
use lineagefs_store::Store;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const BUNDLE_FORMAT: &str = "lineagefs-archive-bundle/v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleManifest {
    pub format: String,
    pub generated_at_ms: i64,
    pub version: String,
    pub audit: ArchiveAudit,
    pub backup: ArchiveBackup,
    pub files: Vec<BundleFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleVerifyReport {
    pub format: String,
    pub ok: bool,
    pub files: usize,
    pub transactions: usize,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleRestoreReport {
    pub format: String,
    pub dry_run: bool,
    pub ok: bool,
    pub files_total: usize,
    pub restored_files: usize,
    pub skipped_existing: usize,
    pub conflicts: Vec<String>,
    pub metadata: Option<lineagefs_core::model::ArchiveBackupReport>,
    pub issues: Vec<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn normalized_root(root: &Path) -> PathBuf {
    PathBuf::from(lineagefs_core::canonical_display_path(root))
}

fn relative_archive_path(root: &Path, archived: &str) -> Option<PathBuf> {
    let path = PathBuf::from(archived);
    let rel = path.strip_prefix(root).ok()?.to_path_buf();
    if rel.as_os_str().is_empty() {
        return None;
    }
    if rel.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return None;
    }
    Some(rel)
}

fn safe_relative(path: &str) -> Result<PathBuf> {
    let rel = PathBuf::from(path.replace('\\', "/"));
    if rel.is_absolute() {
        bail!("absolute path in bundle: {path}");
    }
    if rel.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        bail!("unsafe path in bundle: {path}");
    }
    Ok(rel)
}

pub fn export_archive_bundle(store: &Store, root: &Path, out: &Path) -> Result<BundleManifest> {
    let root_norm = normalized_root(root);
    let transactions = store.list_archive_transactions()?;
    let audit = store.audit_archive()?;
    let version = env!("CARGO_PKG_VERSION").to_string();
    let generated_at_ms = lineagefs_core::now_ms();
    let backup = ArchiveBackup {
        format: "lineagefs-archive-audit/v1".into(),
        generated_at_ms: Some(generated_at_ms),
        version: Some(version.clone()),
        transactions: transactions.clone(),
    };
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = out.with_extension("zip.tmp");
    let mut files: Vec<BundleFile> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    {
        let file = std::fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for tx in &transactions {
            for mv in &tx.moves {
                let path = PathBuf::from(&mv.archived_path);
                if !path.is_file() {
                    continue;
                }
                let Some(rel) = relative_archive_path(&root_norm, &mv.archived_path) else {
                    continue;
                };
                let rel_posix = rel.to_string_lossy().replace('\\', "/");
                if !seen.insert(rel_posix.clone()) {
                    continue;
                }
                let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
                let entry = format!("archive/{rel_posix}");
                zip.start_file(&entry, opts)?;
                zip.write_all(&bytes)?;
                files.push(BundleFile {
                    path: rel_posix,
                    size: bytes.len() as u64,
                    sha256: sha256_hex(&bytes),
                });
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let manifest = BundleManifest {
            format: BUNDLE_FORMAT.into(),
            generated_at_ms,
            version,
            audit,
            backup,
            files,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
        zip.start_file("manifest.json", opts)?;
        zip.write_all(&manifest_bytes)?;
        zip.finish()?;
        std::fs::rename(&tmp, out)?;
        Ok(manifest)
    }
}

fn read_manifest(zip: &mut ZipArchive<std::fs::File>) -> Result<BundleManifest> {
    let mut entry = zip.by_name("manifest.json").map_err(|_| anyhow!("manifest.json missing from bundle"))?;
    let mut raw = String::new();
    entry.read_to_string(&mut raw)?;
    let manifest: BundleManifest = serde_json::from_str(&raw).context("invalid bundle manifest.json")?;
    if manifest.format != BUNDLE_FORMAT {
        bail!("unsupported bundle format: {}", manifest.format);
    }
    Ok(manifest)
}

pub fn verify_archive_bundle(bundle: &Path) -> Result<BundleVerifyReport> {
    let file = std::fs::File::open(bundle).with_context(|| format!("open {}", bundle.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid zip bundle")?;
    let manifest = read_manifest(&mut zip)?;
    let mut issues = Vec::new();
    let manifest_paths: HashSet<String> = manifest.files.iter().map(|f| f.path.clone()).collect();
    for item in &manifest.files {
        let entry_name = format!("archive/{}", item.path);
        match zip.by_name(&entry_name) {
            Ok(mut entry) => {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                if bytes.len() as u64 != item.size {
                    issues.push(format!("{}: size mismatch (expected {}, got {})", item.path, item.size, bytes.len()));
                }
                let actual = sha256_hex(&bytes);
                if actual != item.sha256 {
                    issues.push(format!("{}: sha256 mismatch", item.path));
                }
            }
            Err(_) => issues.push(format!("{}: missing from bundle", item.path)),
        }
    }
    for i in 0..zip.len() {
        let name = zip.by_index(i)?.name().to_string();
        if let Some(rel) = name.strip_prefix("archive/") {
            if !manifest_paths.contains(rel) {
                issues.push(format!("unexpected bundle entry: {name}"));
            }
        }
    }
    Ok(BundleVerifyReport {
        format: "lineagefs-archive-bundle-verify/v1".into(),
        ok: issues.is_empty(),
        files: manifest.files.len(),
        transactions: manifest.backup.transactions.len(),
        issues,
    })
}

pub fn restore_archive_bundle(store: &Store, root: &Path, bundle: &Path, apply: bool) -> Result<BundleRestoreReport> {
    let verify = verify_archive_bundle(bundle)?;
    if !verify.ok {
        bail!("bundle verification failed: {}", verify.issues.join("; "));
    }
    let root_norm = normalized_root(root);
    std::fs::create_dir_all(&root_norm).with_context(|| format!("create root {}", root_norm.display()))?;
    let file = std::fs::File::open(bundle)?;
    let mut zip = ZipArchive::new(file)?;
    let manifest = read_manifest(&mut zip)?;
    let mut issues = Vec::new();
    let mut conflicts = Vec::new();
    let mut restored_files = 0usize;
    let mut skipped_existing = 0usize;
    for item in &manifest.files {
        let rel = safe_relative(&item.path)?;
        let target = root_norm.join(&rel);
        if target.exists() {
            let existing = std::fs::read(&target).unwrap_or_default();
            if sha256_hex(&existing) == item.sha256 {
                skipped_existing += 1;
            } else {
                conflicts.push(item.path.clone());
            }
            continue;
        }
        if !apply {
            restored_files += 1;
            continue;
        }
        let entry_name = format!("archive/{}", item.path);
        let mut entry = zip.by_name(&entry_name).map_err(|_| anyhow!("{entry_name} missing from bundle"))?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = target.with_extension("lineagefs-restore.tmp");
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, &target)?;
        restored_files += 1;
    }
    if !conflicts.is_empty() {
        issues.push(format!("{} existing archived file(s) differ from bundle; not overwritten", conflicts.len()));
    }
    let metadata = if apply && conflicts.is_empty() && issues.is_empty() {
        let report = store.sync_archive_backup(&manifest.backup, true)?;
        if !report.ok {
            issues.extend(report.issues.iter().cloned());
        }
        Some(report)
    } else if !apply {
        Some(store.sync_archive_backup(&manifest.backup, false).unwrap_or_else(|e| {
            lineagefs_core::model::ArchiveBackupReport {
                format: "lineagefs-archive-audit/v1".into(),
                dry_run: true,
                total_transactions: manifest.backup.transactions.len(),
                existing_transactions: 0,
                missing_transactions: 0,
                conflicting_transactions: 0,
                imported_transactions: 0,
                total_moves: 0,
                missing_files: 0,
                issues: vec![e.to_string()],
                ok: false,
            }
        }))
    } else {
        None
    };
    let ok = issues.is_empty() && conflicts.is_empty() && metadata.as_ref().map(|m| m.ok || !apply).unwrap_or(true);
    Ok(BundleRestoreReport {
        format: "lineagefs-archive-bundle-restore/v1".into(),
        dry_run: !apply,
        ok,
        files_total: manifest.files.len(),
        restored_files,
        skipped_existing,
        conflicts,
        metadata,
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lineagefs_core::model::{
        ClusterIsland, FileFeatures, FileNode, LineageEdge, RelationType, VersionStack,
    };

    fn node(id: u64, name: &str, root: &Path) -> FileNode {
        let path = root.join(name);
        FileNode {
            id,
            uri: format!("lineagefs://file/test{id}"),
            absolute_path: lineagefs_core::canonical_display_path(&path),
            file_name: name.into(),
            extension: "txt".into(),
            size_bytes: 10,
            created_at_ms: 1000 + id as i64,
            modified_at_ms: 1000 + id as i64,
            cdc_chunk_hashes: vec![id],
            version_stack_id: Some(1),
            island_id: 1,
            pos_x: 0.0,
            pos_y: 0.0,
            is_pinned: false,
            blake3_hash: format!("hash{id}"),
            kind: lineagefs_core::model::FileKind::Text,
            archived: false,
        }
    }

    #[test]
    fn archive_bundle_roundtrip_restores_files_and_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("report_v1.txt"), "old version").unwrap();
        std::fs::write(root.join("report_v2.txt"), "new version").unwrap();
        let f1 = node(1, "report_v1.txt", &root);
        let f2 = node(2, "report_v2.txt", &root);
        let features = vec![
            FileFeatures { file_id: 1, text_excerpt: "old".into(), ..Default::default() },
            FileFeatures { file_id: 2, text_excerpt: "new".into(), ..Default::default() },
        ];
        let stacks = vec![VersionStack { id: 1, member_file_ids: vec![1, 2], head_file_id: 2, stem_title: "report".into() }];
        let edges = vec![LineageEdge { edge_id: 1, source_file_id: 1, target_file_id: 2, relation_type: RelationType::VersionEvolution, confidence: 1.0, evidence_detail: "test".into() }];
        let islands = vec![ClusterIsland { id: 1, inferred_title: "root".into(), centroid_x: 0.0, centroid_y: 0.0, bounding_radius: 100.0, is_pinned: false, boundary_polygon: vec![], member_count: 2, keywords: vec![] }];
        let store = Store::open(dir.path().join("a.db")).unwrap();
        store.replace_graph(&[f1, f2], &features, &stacks, &edges, &islands).unwrap();
        let tx = store.archive_old_versions(1).unwrap();
        assert_eq!(tx.status, "committed");
        let archived_path = PathBuf::from(&tx.moves[0].archived_path);
        assert!(archived_path.is_file());
        let bundle = dir.path().join("bundle.zip");
        let manifest = export_archive_bundle(&store, &root, &bundle).unwrap();
        assert_eq!(manifest.files.len(), 1);
        let verify = verify_archive_bundle(&bundle).unwrap();
        assert!(verify.ok, "{:?}", verify.issues);
        std::fs::remove_file(&archived_path).unwrap();
        let dry = restore_archive_bundle(&store, &root, &bundle, false).unwrap();
        assert!(dry.dry_run && dry.ok);
        assert!(!archived_path.exists());
        let applied = restore_archive_bundle(&store, &root, &bundle, true).unwrap();
        assert!(applied.ok, "{:?} {:?}", applied.issues, applied.conflicts);
        assert!(archived_path.is_file());
        assert_eq!(std::fs::read_to_string(&archived_path).unwrap(), "old version");
        let again = restore_archive_bundle(&store, &root, &bundle, true).unwrap();
        assert!(again.ok && again.skipped_existing == 1 && again.restored_files == 0);
    }
}
