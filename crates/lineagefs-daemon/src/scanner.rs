use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::Result;
use lineagefs_core::layout::LayoutConfig;
use lineagefs_core::model::{FileAnalysis, ScanStats};
use lineagefs_core::util::normalize_path_key;
use lineagefs_core::{analyze_file, collect_files_pruned};
use lineagefs_store::Store;
use rayon::prelude::*;

use crate::engine::{GraphEngine, ScanOutcome};

pub fn collect_scan_paths(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut paths = Vec::new();
    for root in roots {
        if !root.exists() {
            continue;
        }
        for path in collect_files_pruned(root) {
            let path = PathBuf::from(lineagefs_core::canonical_display_path(&path));
            let key = normalize_path_key(&path.to_string_lossy());
            if seen.insert(key) {
                paths.push(path);
            }
        }
    }
    paths
}

pub fn scan_roots(
    roots: &[PathBuf],
    store: &Store,
    cfg: LayoutConfig,
    progress: Option<&(dyn Fn(usize, usize) + Sync)>,
) -> Result<ScanOutcome> {
    let started = Instant::now();
    let paths = collect_scan_paths(roots);
    let total = paths.len();
    eprintln!("[scan] collect {} paths in {} ms", total, started.elapsed().as_millis());
    let done = AtomicUsize::new(0);
    let results: Vec<std::result::Result<FileAnalysis, _>> = paths
        .par_iter()
        .map(|path| {
            let r = analyze_file(path);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(cb) = progress {
                if n == total || n % 256 == 0 {
                    cb(n, total);
                }
            }
            r
        })
        .collect();
    eprintln!("[scan] analyze {} files in {} ms ({})", total, started.elapsed().as_millis(), lineagefs_core::analyzer_timings());
    let mut analyses = Vec::with_capacity(results.len());
    let mut errors = 0usize;
    let mut bytes_read = 0u64;
    for r in results {
        match r {
            Ok(a) => {
                bytes_read += a.size_bytes;
                analyses.push(a);
            }
            Err(_) => errors += 1,
        }
    }
    let build_started = Instant::now();
    let mut outcome = GraphEngine::build_from_analyses(analyses, store, cfg, 0, bytes_read, errors)?;
    eprintln!("[scan] build graph in {} ms", build_started.elapsed().as_millis());
    outcome.stats.duration_ms = started.elapsed().as_millis() as u64;
    outcome.stats.files = outcome.files.len();
    outcome.stats.islands = outcome.islands.len();
    outcome.stats.stacks = outcome.stacks.len();
    outcome.stats.edges = outcome.edges.len();
    outcome.stats.bytes_read = bytes_read;
    outcome.stats.errors = errors;
    match store.maybe_compact() {
        Ok(Some(report)) => eprintln!(
            "[store] auto compact {} -> {} bytes (saved {} bytes)",
            report.db_bytes_before, report.db_bytes_after, report.saved_bytes
        ),
        Ok(None) => {}
        Err(e) => eprintln!("[store] auto compact skipped: {e}"),
    }
    Ok(outcome)
}

pub fn empty_stats() -> ScanStats {
    ScanStats {
        files: 0,
        islands: 0,
        stacks: 0,
        edges: 0,
        duration_ms: 0,
        bytes_read: 0,
        unpacked_files: 0,
        errors: 0,
    }
}
