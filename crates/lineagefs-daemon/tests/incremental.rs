use std::time::Duration;

use lineagefs_core::layout::LayoutConfig;
use lineagefs_daemon::engine::GraphEngine;
use lineagefs_daemon::watcher::{watch_channel, PrunedWatcher, WatchBatch};
use lineagefs_store::Store;

#[test]
fn apply_changes_create_modify_delete_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("note.txt");
    let store = Store::open_in_memory().unwrap();
    let mut engine = GraphEngine::empty(LayoutConfig::default());

    std::fs::write(&file, b"first version of the lineage note").unwrap();
    let created = engine.apply_changes(&store, std::slice::from_ref(&file)).unwrap();
    assert_eq!(created.upserted_files.len(), 1);
    let id = created.upserted_files[0].id;
    assert!(engine.files.contains_key(&id));
    assert_eq!(store.list_files().unwrap().len(), 1);

    std::fs::write(&file, b"second version of the lineage note with more text").unwrap();
    let modified = engine.apply_changes(&store, std::slice::from_ref(&file)).unwrap();
    assert_eq!(modified.upserted_files.len(), 1);
    assert_eq!(modified.upserted_files[0].id, id);
    assert!(modified.removed_file_ids.is_empty());
    assert_eq!(store.list_files().unwrap().len(), 1);
    assert_ne!(
        store.get_file(id).unwrap().unwrap().size_bytes,
        0
    );

    std::fs::remove_file(&file).unwrap();
    let deleted = engine.apply_changes(&store, std::slice::from_ref(&file)).unwrap();
    assert_eq!(deleted.removed_file_ids, vec![id]);
    assert!(engine.files.is_empty());
    assert!(store.list_files().unwrap().is_empty());
}

#[test]
fn watcher_delivers_leading_edge_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let (tx, rx) = watch_channel();
    let mut watcher = PrunedWatcher::start(&[root.clone()], tx).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    let file = root.join("watch_probe.txt");
    std::fs::write(&file, b"watch probe").unwrap();
    let mut matched = false;
    for _ in 0..4 {
        match rx.recv_timeout(Duration::from_millis(1500)) {
            Ok(WatchBatch::Paths(paths)) => {
                if paths.iter().any(|p| p.file_name().map(|n| n == "watch_probe.txt").unwrap_or(false)) {
                    matched = true;
                    break;
                }
            }
            Ok(WatchBatch::Rescan) => {}
            Err(_) => break,
        }
    }
    watcher.stop();
    assert!(matched, "watcher did not deliver leading-edge path");
}
