use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use thiserror::Error;

use crate::chunking::{chunk_hashes, minhash_signature, MINHASH_HASHES};
use crate::container::unpack_bytes;
use crate::embedding::{embed_text, extract_keywords, semantic_text};
use crate::model::{FileAnalysis, FileKind};
use crate::util::{
    blake3_file, blake3_hex, extension_lower, file_name, read_file_capped, system_time_ms,
    truncate_chars,
};

pub const ANALYSIS_READ_CAP: usize = 64 * 1024 * 1024;

static T_META: AtomicU64 = AtomicU64::new(0);
static T_READ: AtomicU64 = AtomicU64::new(0);
static T_HASH: AtomicU64 = AtomicU64::new(0);
static T_UNPACK: AtomicU64 = AtomicU64::new(0);
static T_CHUNK: AtomicU64 = AtomicU64::new(0);
static T_SEM: AtomicU64 = AtomicU64::new(0);
static T_EMBED: AtomicU64 = AtomicU64::new(0);
static T_MINHASH: AtomicU64 = AtomicU64::new(0);
static T_KW: AtomicU64 = AtomicU64::new(0);

fn add_ns(counter: &AtomicU64, started: Instant) {
    counter.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
}

pub fn analyzer_timings() -> String {
    let ms = |c: &AtomicU64| c.load(Ordering::Relaxed) as f64 / 1_000_000.0;
    format!(
        "meta={:.0}ms read={:.0}ms hash={:.0}ms unpack={:.0}ms chunk={:.0}ms semantic={:.0}ms embed={:.0}ms minhash={:.0}ms keywords={:.0}ms",
        ms(&T_META), ms(&T_READ), ms(&T_HASH), ms(&T_UNPACK), ms(&T_CHUNK), ms(&T_SEM), ms(&T_EMBED), ms(&T_MINHASH), ms(&T_KW)
    )
}
pub const TEXT_EXCERPT_CHARS: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum AnalyzeError {
    #[error("io error for {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("metadata error for {path}: {source}")]
    Metadata {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// Read-only analysis of one physical file. The original path and bytes are
/// never modified.
pub fn analyze_file(path: &Path) -> Result<FileAnalysis, AnalyzeError> {
    let t = Instant::now();
    let mut file = std::fs::File::open(path).map_err(|source| AnalyzeError::Io {
        path: path.to_string_lossy().to_string(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| AnalyzeError::Metadata {
        path: path.to_string_lossy().to_string(),
        source,
    })?;
    let size_bytes = meta.len();
    let created_at_ms = meta.created().map(system_time_ms).unwrap_or(0);
    let modified_at_ms = meta.modified().map(system_time_ms).unwrap_or(0);
    let ext = extension_lower(path);
    let name = file_name(path);
    let absolute_path = canonical_display_path(path);
    add_ns(&T_META, t);

    let t = Instant::now();
    let mut bytes = Vec::with_capacity(size_bytes.min(ANALYSIS_READ_CAP as u64) as usize);
    if size_bytes <= ANALYSIS_READ_CAP as u64 {
        file.read_to_end(&mut bytes).map_err(|source| AnalyzeError::Io {
            path: absolute_path.clone(),
            source,
        })?;
    } else {
        file.take(ANALYSIS_READ_CAP as u64)
            .read_to_end(&mut bytes)
            .map_err(|source| AnalyzeError::Io {
                path: absolute_path.clone(),
                source,
            })?;
    }
    add_ns(&T_READ, t);
    let t = Instant::now();
    let blake3_hash = if bytes.len() as u64 == size_bytes {
        blake3_hex(&bytes)
    } else {
        blake3_file(path).map_err(|source| AnalyzeError::Io {
            path: absolute_path.clone(),
            source,
        })?
    };
    add_ns(&T_HASH, t);

    let t = Instant::now();
    let unpacked = unpack_bytes(&ext, &bytes);
    add_ns(&T_UNPACK, t);
    let t = Instant::now();
    let cdc_chunk_hashes = chunk_hashes(&unpacked.payload);
    add_ns(&T_CHUNK, t);
    let t = Instant::now();
    let text_excerpt = truncate_chars(&unpacked.text, TEXT_EXCERPT_CHARS);
    let semantic = semantic_text(&text_excerpt);
    add_ns(&T_SEM, t);
    let t = Instant::now();
    let embedding = embed_text(semantic);
    add_ns(&T_EMBED, t);
    let t = Instant::now();
    let minhash = minhash_signature(semantic, MINHASH_HASHES);
    add_ns(&T_MINHASH, t);
    let t = Instant::now();
    let keywords = extract_keywords(&text_excerpt, 12);
    add_ns(&T_KW, t);
    let kind = FileKind::from_extension(&ext);

    Ok(FileAnalysis {
        absolute_path,
        file_name: name,
        extension: ext,
        size_bytes,
        created_at_ms,
        modified_at_ms,
        blake3_hash,
        cdc_chunk_hashes,
        text_excerpt,
        embedding,
        minhash,
        page_count: unpacked.page_count,
        sheet_count: unpacked.sheet_count,
        kind,
        payload_kind: unpacked.payload_kind,
        payload_bytes: unpacked.payload.len() as u64,
        keywords,
    })
}

pub fn canonical_display_path(path: &Path) -> String {
    if path.is_absolute() {
        let raw = path.to_string_lossy();
        let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        let sep = if stripped.contains('\\') { '\\' } else { '/' };
        let replaced = stripped.replace('\\', "/");
        let mut parts: Vec<&str> = Vec::new();
        for part in replaced.split('/') {
            if part.is_empty() || part == "." {
                continue;
            }
            if part == ".." {
                if !parts.is_empty() && parts.last() != Some(&"..") {
                    parts.pop();
                } else if !replaced.starts_with('/') {
                    parts.push("..");
                }
            } else {
                parts.push(part);
            }
        }
        let joined = parts.join("/");
        let unc = replaced.starts_with("//");
        let out = if sep == '\\' {
            joined.replace('/', "\\")
        } else if replaced.starts_with('/') && !unc {
            format!("/{joined}")
        } else {
            joined
        };
        return if unc && !out.starts_with("//") {
            format!("//{out}")
        } else {
            out
        };
    }
    match std::fs::canonicalize(path) {
        Ok(p) => {
            let s = p.to_string_lossy().to_string();
            s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
        }
        Err(_) => path.to_string_lossy().to_string(),
    }
}

/// Collect files under a root, pruning ignored directories before descent.
pub fn collect_files_pruned(root: &Path) -> Vec<PathBuf> {
    use std::sync::Mutex;

    fn walk(dir: &Path, out: &Mutex<Vec<PathBuf>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut local = Vec::new();
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if ft.is_dir() {
                if !crate::filter::is_ignored_dir_name(&name) {
                    subdirs.push(entry.path());
                }
            } else if ft.is_file() && !crate::filter::is_ignored_file_name(&name) {
                local.push(entry.path());
            }
        }
        if !local.is_empty() {
            out.lock().unwrap().extend(local);
        }
        if !subdirs.is_empty() {
            rayon::scope(|scope| {
                for sub in subdirs {
                    scope.spawn(move |_| walk(&sub, out));
                }
            });
        }
    }

    let out = Mutex::new(Vec::new());
    walk(root, &out);
    let mut out = out.into_inner().unwrap();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container::{build_minimal_docx, build_minimal_pdf, build_minimal_xlsx};

    #[test]
    fn canonical_display_path_preserves_unix_root() {
        #[cfg(unix)]
        {
            assert_eq!(canonical_display_path(Path::new("/tmp/demo/note.txt")), "/tmp/demo/note.txt");
            assert_eq!(canonical_display_path(Path::new("//server/share/note.txt")), "//server/share/note.txt");
        }
    }

    #[test]
    fn analyze_docx_extracts_text_and_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report_v1.docx");
        std::fs::write(&path, build_minimal_docx("LineageFS optical light table report")).unwrap();
        let a = analyze_file(&path).unwrap();
        assert_eq!(a.kind, FileKind::Document);
        assert!(a.text_excerpt.contains("LineageFS optical light table report"));
        assert!(!a.cdc_chunk_hashes.is_empty());
        assert_eq!(a.uri_hash_prefix(), "lineagefs://file/".to_string() + &a.blake3_hash);
    }

    #[test]
    fn analyze_pdf_and_xlsx() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        std::fs::write(&pdf, build_minimal_pdf("Optical light table PDF")).unwrap();
        let a = analyze_file(&pdf).unwrap();
        assert_eq!(a.kind, FileKind::Pdf);
        assert!(a.text_excerpt.contains("Optical light table PDF"));
        let xlsx = dir.path().join("budget.xlsx");
        std::fs::write(&xlsx, build_minimal_xlsx(&[vec!["item".into(), "cost".into()], vec!["gpu".into(), "384".into()]])).unwrap();
        let b = analyze_file(&xlsx).unwrap();
        assert_eq!(b.kind, FileKind::Spreadsheet);
        assert!(b.text_excerpt.contains("gpu\t384"));
    }

    trait UriHashPrefix {
        fn uri_hash_prefix(&self) -> String;
    }
    impl UriHashPrefix for FileAnalysis {
        fn uri_hash_prefix(&self) -> String {
            format!("lineagefs://file/{}", self.blake3_hash)
        }
    }
}
