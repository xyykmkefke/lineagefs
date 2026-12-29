use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use lineagefs_bridge::{bridge_request, start_bridge, BridgeConfig, BridgeEvent};
use lineagefs_core::model::{FileFeatures, FileKind, FileNode, VersionStack};
use lineagefs_core::util::{blake3_file, blake3_hex};
use lineagefs_store::Store;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::Message;

fn make_node(id: u64, path: &PathBuf, name: &str, ext: &str, hash: &str, stack: Option<u64>) -> FileNode {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    FileNode {
        id,
        uri: FileNode::uri_for_hash(hash),
        absolute_path: path.to_string_lossy().to_string(),
        file_name: name.to_string(),
        extension: ext.to_string(),
        size_bytes: size,
        created_at_ms: 1_700_000_000_000,
        modified_at_ms: 1_700_000_000_000,
        cdc_chunk_hashes: vec![1, 2, 3],
        version_stack_id: stack,
        island_id: 1,
        pos_x: 0.0,
        pos_y: 0.0,
        is_pinned: false,
        blake3_hash: hash.to_string(),
        kind: FileKind::Text,
        archived: false,
    }
}

async fn setup() -> (TempDir, lineagefs_bridge::BridgeHandle, String, PathBuf) {
    let dir = TempDir::new().unwrap();
    let root = dir.path().to_path_buf();
    let notes = root.join("notes.txt");
    std::fs::write(&notes, b"hello world\n").unwrap();
    let hash = blake3_file(&notes).unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let node = make_node(1, &notes, "notes.txt", "txt", &hash, Some(1));
    store.upsert_file(&node, &FileFeatures { file_id: 1, ..Default::default() }).unwrap();
    let stack = VersionStack {
        id: 1,
        member_file_ids: vec![1],
        head_file_id: 1,
        stem_title: "notes".to_string(),
    };
    store.upsert_stack(&stack).unwrap();
    let handle = start_bridge(BridgeConfig::loopback(store, vec![root.clone()])).await.unwrap();
    let uri = node.uri.clone();
    (dir, handle, uri, notes)
}

#[tokio::test]
async fn bridge_rejects_bad_token() {
    let (_dir, handle, _uri, _notes) = setup().await;
    let (mut ws, _) = tokio_tungstenite::connect_async(handle.ws_url()).await.unwrap();
    ws.send(Message::Text(json!({"type":"auth","token":"wrong"}).to_string().into()))
        .await
        .unwrap();
    let msg = ws.next().await.unwrap().unwrap();
    let value: Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert_eq!(value["type"], "error");
    assert_eq!(value["code"], "unauthorized");
}

#[tokio::test]
async fn bridge_resolve_read_and_patch_modes() {
    let (dir, handle, uri, notes) = setup().await;
    let ws_url = handle.ws_url();
    let token = handle.token.clone();

    let resolved = bridge_request(&ws_url, &token, json!({"type":"resolve_uri","uri":uri}))
        .await
        .unwrap();
    assert_eq!(resolved["type"], "file_info");
    assert_eq!(resolved["file"]["name"], "notes.txt");
    assert_eq!(resolved["file"]["hash"], blake3_file(&notes).unwrap());

    let chunk = bridge_request(
        &ws_url,
        &token,
        json!({"type":"read_chunk","uri":uri,"offset":0,"length":5}),
    )
    .await
    .unwrap();
    assert_eq!(chunk["type"], "chunk");
    assert_eq!(chunk["eof"], false);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(chunk["data_base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(bytes, b"hello");

    let base_hash = blake3_file(&notes).unwrap();
    let patch_b64 = base64::engine::general_purpose::STANDARD.encode(b"patched");
    let applied = bridge_request(
        &ws_url,
        &token,
        json!({
            "type":"apply_patch",
            "uri":uri,
            "base_hash":base_hash,
            "patch_base64":patch_b64,
            "save_mode":"new_version",
            "patch_mode":"replace"
        }),
    )
    .await
    .unwrap();
    assert_eq!(applied["type"], "patch_applied");
    let new_path = PathBuf::from(applied["new_path"].as_str().unwrap());
    assert_eq!(new_path.file_name().unwrap().to_string_lossy(), "notes_v1.txt");
    assert_eq!(std::fs::read(&notes).unwrap(), b"hello world\n");
    assert_eq!(std::fs::read(&new_path).unwrap(), b"patched");

    let inplace_b64 = base64::engine::general_purpose::STANDARD.encode(b"inplace");
    let inplace = bridge_request(
        &ws_url,
        &token,
        json!({
            "type":"apply_patch",
            "uri":uri,
            "base_hash":blake3_file(&notes).unwrap(),
            "patch_base64":inplace_b64,
            "save_mode":"in_place",
            "patch_mode":"replace"
        }),
    )
    .await
    .unwrap();
    assert_eq!(inplace["type"], "patch_applied");
    assert_eq!(PathBuf::from(inplace["new_path"].as_str().unwrap()), notes);
    assert_eq!(std::fs::read(&notes).unwrap(), b"inplace");

    let append_b64 = base64::engine::general_purpose::STANDARD.encode(b"++");
    let appended = bridge_request(
        &ws_url,
        &token,
        json!({
            "type":"apply_patch",
            "uri":uri,
            "base_hash":blake3_hex(b"inplace"),
            "patch_base64":append_b64,
            "save_mode":"new_version",
            "patch_mode":"append"
        }),
    )
    .await
    .unwrap();
    assert_eq!(appended["type"], "patch_applied");
    let append_path = PathBuf::from(appended["new_path"].as_str().unwrap());
    assert_eq!(append_path.file_name().unwrap().to_string_lossy(), "notes_v2.txt");
    assert_eq!(std::fs::read(&append_path).unwrap(), b"inplace++");

    let mismatch = bridge_request(
        &ws_url,
        &token,
        json!({
            "type":"apply_patch",
            "uri":uri,
            "base_hash":"deadbeef",
            "patch_base64":append_b64,
            "save_mode":"new_version"
        }),
    )
    .await
    .unwrap();
    assert_eq!(mismatch["type"], "error");
    assert_eq!(mismatch["code"], "hash_mismatch");

    let topo = bridge_request(&ws_url, &token, json!({"type":"export_topology"}))
        .await
        .unwrap();
    assert_eq!(topo["type"], "topology");
    assert!(topo["topology"].is_object());

    let _ = dir;
}

#[tokio::test]
async fn bridge_archive_restore_and_events() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().to_path_buf();
    let v1 = root.join("report_v1.txt");
    let v2 = root.join("report_v2.txt");
    std::fs::write(&v1, b"v1").unwrap();
    std::fs::write(&v2, b"v2").unwrap();
    let h1 = blake3_file(&v1).unwrap();
    let h2 = blake3_file(&v2).unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let n1 = make_node(1, &v1, "report_v1.txt", "txt", &h1, Some(7));
    let n2 = make_node(2, &v2, "report_v2.txt", "txt", &h2, Some(7));
    store.upsert_file(&n1, &FileFeatures { file_id: 1, ..Default::default() }).unwrap();
    store.upsert_file(&n2, &FileFeatures { file_id: 2, ..Default::default() }).unwrap();
    store
        .upsert_stack(&VersionStack {
            id: 7,
            member_file_ids: vec![1, 2],
            head_file_id: 2,
            stem_title: "report".to_string(),
        })
        .unwrap();
    let handle = start_bridge(BridgeConfig::loopback(store, vec![root.clone()])).await.unwrap();
    let ws_url = handle.ws_url();
    let token = handle.token.clone();

    let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
    ws.send(Message::Text(json!({"type":"auth","token":token}).to_string().into()))
        .await
        .unwrap();
    let auth = ws.next().await.unwrap().unwrap();
    let auth: Value = serde_json::from_str(auth.to_text().unwrap()).unwrap();
    assert_eq!(auth["type"], "auth_ok");
    ws.send(Message::Text(json!({"type":"subscribe"}).to_string().into()))
        .await
        .unwrap();
    let sub = ws.next().await.unwrap().unwrap();
    let sub: Value = serde_json::from_str(sub.to_text().unwrap()).unwrap();
    assert_eq!(sub["type"], "subscribed");

    handle.notify(BridgeEvent::FilesChanged { paths: vec!["x".into()] });
    let ev = ws.next().await.unwrap().unwrap();
    let ev: Value = serde_json::from_str(ev.to_text().unwrap()).unwrap();
    assert_eq!(ev["type"], "file_changed");
    assert_eq!(ev["paths"][0], "x");

    let archived = bridge_request(&ws_url, &token, json!({"type":"archive_stack","stack_id":7}))
        .await
        .unwrap();
    assert_eq!(archived["type"], "archive_result");
    let tx_id = archived["transaction"]["id"].as_u64().unwrap();
    assert!(!v1.exists());
    assert!(v2.exists());
    assert_eq!(archived["transaction"]["moves"].as_array().unwrap().len(), 1);

    let restored = bridge_request(
        &ws_url,
        &token,
        json!({"type":"restore_transaction","transaction_id":tx_id}),
    )
    .await
    .unwrap();
    assert_eq!(restored["type"], "restore_result");
    assert!(v1.exists());
    assert_eq!(std::fs::read(&v1).unwrap(), b"v1");
}
