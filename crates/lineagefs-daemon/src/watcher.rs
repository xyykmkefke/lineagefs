use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use lineagefs_core::filter::{is_ignored_dir_name, is_ignored_file_name};
use lineagefs_core::util::normalize_path_key;
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

pub const DEBOUNCE_WINDOW: Duration = Duration::from_millis(200);

#[derive(Debug, Clone)]
pub enum WatchBatch {
    Paths(Vec<PathBuf>),
    Rescan,
}

enum WatchMessage {
    Event { kind: EventKind, paths: Vec<PathBuf> },
    SetRoots(Vec<PathBuf>),
    Shutdown,
}

/// Pruned recursive watcher. It registers each non-ignored directory
/// individually (NonRecursive) and never descends into blacklisted subtrees,
/// avoiding inotify handle exhaustion and noisy build artifacts.
pub struct PrunedWatcher {
    tx: Sender<WatchMessage>,
    join: Option<JoinHandle<()>>,
    stopped: Arc<AtomicBool>,
}

impl PrunedWatcher {
    pub fn start(roots: &[PathBuf], out_tx: Sender<WatchBatch>) -> Result<Self> {
        let (raw_tx, raw_rx) = unbounded::<WatchMessage>();
        let cb_tx = raw_tx.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                let _ = cb_tx.send(WatchMessage::Event {
                    kind: event.kind,
                    paths: event.paths,
                });
            }
        })
        .map_err(|e| anyhow::anyhow!("failed to create watcher: {e}"))?;
        watcher
            .configure(Config::default())
            .map_err(|e| anyhow::anyhow!("failed to configure watcher: {e}"))?;

        let mut watched_dirs: HashSet<String> = HashSet::new();
        for root in roots {
            if root.exists() {
                register_dir_tree(&mut watcher, &mut watched_dirs, root);
            }
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_thread = stopped.clone();
        let join = thread::Builder::new()
            .name("lineagefs-watch-debounce".to_string())
            .spawn(move || {
                manager_loop(watcher, watched_dirs, raw_rx, out_tx, stopped_thread);
            })?;
        Ok(Self {
            tx: raw_tx,
            join: Some(join),
            stopped,
        })
    }

    pub fn set_roots(&self, roots: &[PathBuf]) {
        let _ = self.tx.send(WatchMessage::SetRoots(roots.to_vec()));
    }

    pub fn stop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = self.tx.send(WatchMessage::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for PrunedWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn manager_loop(
    mut watcher: RecommendedWatcher,
    mut watched_dirs: HashSet<String>,
    raw_rx: Receiver<WatchMessage>,
    out_tx: Sender<WatchBatch>,
    stopped: Arc<AtomicBool>,
) {
    let mut pending: HashMap<String, PathBuf> = HashMap::new();
    let mut coalescing = false;
    let mut last_event = Instant::now();
    let mut window_start = Instant::now();

    loop {
        if stopped.load(Ordering::SeqCst) {
            break;
        }
        let timeout = if pending.is_empty() {
            Duration::from_millis(250)
        } else {
            let quiet_left = DEBOUNCE_WINDOW.saturating_sub(last_event.elapsed());
            let max_left = Duration::from_millis(600).saturating_sub(window_start.elapsed());
            quiet_left.min(max_left).max(Duration::from_millis(5))
        };
        match raw_rx.recv_timeout(timeout) {
            Ok(WatchMessage::Shutdown) => break,
            Ok(WatchMessage::SetRoots(new_roots)) => {
                let keys: Vec<String> = watched_dirs.iter().cloned().collect();
                for key in keys {
                    let _ = watcher.unwatch(Path::new(&key));
                    watched_dirs.remove(&key);
                }
                pending.clear();
                coalescing = false;
                for root in &new_roots {
                    if root.exists() {
                        register_dir_tree(&mut watcher, &mut watched_dirs, root);
                    }
                }
                continue;
            }
            Ok(WatchMessage::Event { kind, paths }) => {
                if matches!(kind, EventKind::Access(_)) {
                    continue;
                }
                if matches!(kind, EventKind::Other) {
                    let _ = out_tx.send(WatchBatch::Rescan);
                    continue;
                }
                let mut immediate: Vec<PathBuf> = Vec::new();
                for path in paths {
                    if path.exists() && path.is_dir() {
                        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                        if !is_ignored_dir_name(name) {
                            register_dir_tree(&mut watcher, &mut watched_dirs, &path);
                        }
                        continue;
                    }
                    let key = normalize_path_key(&path.to_string_lossy());
                    if watched_dirs.contains(&key) && !path.exists() {
                        unwatch_dir_tree(&mut watcher, &mut watched_dirs, &path);
                        continue;
                    }
                    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                        if is_ignored_file_name(name) {
                            continue;
                        }
                    }
                    if lineagefs_core::should_ignore_path(&path) {
                        continue;
                    }
                    if !coalescing && pending.is_empty() {
                        immediate.push(path.clone());
                        coalescing = true;
                        window_start = Instant::now();
                        last_event = Instant::now();
                    } else {
                        pending.insert(key, path);
                        last_event = Instant::now();
                    }
                }
                if !immediate.is_empty() {
                    let _ = out_tx.send(WatchBatch::Paths(immediate));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !pending.is_empty() {
            let quiet = last_event.elapsed() >= DEBOUNCE_WINDOW;
            let max_wait = window_start.elapsed() >= Duration::from_millis(600);
            if quiet || max_wait {
                let mut paths: Vec<PathBuf> = pending.drain().map(|(_, p)| p).collect();
                paths.sort();
                paths.dedup();
                let _ = out_tx.send(WatchBatch::Paths(paths));
                coalescing = false;
            }
        } else if coalescing && last_event.elapsed() >= DEBOUNCE_WINDOW {
            coalescing = false;
        }
    }
}

fn register_dir_tree(watcher: &mut RecommendedWatcher, watched: &mut HashSet<String>, root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let key = normalize_path_key(&dir.to_string_lossy());
        if watched.contains(&key) {
            continue;
        }
        if let Some(name) = dir.file_name().and_then(|s| s.to_str()) {
            if is_ignored_dir_name(name) {
                continue;
            }
        }
        match watcher.watch(&dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                watched.insert(key);
            }
            Err(e) => {
                eprintln!("[watch] failed to watch {}: {e}", dir.display());
            }
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if !is_ignored_dir_name(name) {
                        stack.push(path);
                    }
                }
            }
        }
    }
}

fn unwatch_dir_tree(watcher: &mut RecommendedWatcher, watched: &mut HashSet<String>, root: &Path) {
    let key = normalize_path_key(&root.to_string_lossy());
    let prefix = format!("{key}/");
    let to_remove: Vec<String> = watched
        .iter()
        .filter(|k| **k == key || k.starts_with(&prefix))
        .cloned()
        .collect();
    for k in to_remove {
        let _ = watcher.unwatch(Path::new(&k));
        watched.remove(&k);
    }
}

/// Simple channel helper used by the daemon indexer thread.
pub fn watch_channel() -> (Sender<WatchBatch>, Receiver<WatchBatch>) {
    bounded(1024)
}
