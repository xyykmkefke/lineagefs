use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use crossbeam_channel::unbounded;
use lineagefs_core::layout::LayoutConfig;
use lineagefs_core::lineage::make_test_node;
use lineagefs_core::model::FileFeatures;
use lineagefs_daemon::engine::GraphEngine;
use lineagefs_daemon::server::{build_router, AppState};
use lineagefs_store::Store;
use parking_lot::{Mutex, RwLock};
use tokio::sync::broadcast;
use tower::ServiceExt;

fn test_state() -> Arc<AppState> {
    test_state_with_roots(vec![std::path::PathBuf::from("C:/demo")])
}

fn test_state_with_roots(roots: Vec<std::path::PathBuf>) -> Arc<AppState> {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let engine = Arc::new(RwLock::new(GraphEngine::empty(LayoutConfig::default())));
    let (events, _) = broadcast::channel(16);
    let (cmd_tx, _cmd_rx) = unbounded();
    Arc::new(AppState {
        store,
        engine,
        roots: Arc::new(RwLock::new(roots)),
        roots_config: None,
        demo_root: None,
        watcher: None,
        ws_token: "test-token".to_string(),
        bridge: Arc::new(RwLock::new(None)),
        events,
        cmd_tx,
        scan_stats: Arc::new(RwLock::new(None)),
        started_at_ms: 0,
        web_dist: None,
        thumb_cache: Mutex::new(std::collections::HashMap::new()),
        atlas_cache: Mutex::new(None),
        watch_suppress: Arc::new(Mutex::new(std::collections::HashMap::new())),
    })
}

async fn get_json(app: axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let resp = app
        .oneshot(
            Request::builder()
                .uri(uri)
                .header("x-lineagefs-token", "test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn meta_compact_omits_edges_and_returns_edge_count() {
    let state = test_state();
    let app = build_router(state);
    let (status, json) = get_json(app.clone(), "/api/meta?compact=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["edge_count"], 0);
    assert_eq!(json["edges"].as_array().map(|a| a.len()), Some(0));
    assert_eq!(json["files"].as_array().map(|a| a.len()), Some(0));

    let (status, full) = get_json(app, "/api/meta").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(full["edges"].as_array().map(|a| a.len()), Some(0));
    assert_eq!(full["edge_count"], 0);
}

#[tokio::test]
async fn archive_history_starts_empty() {
    let state = test_state();
    let app = build_router(state);
    let (status, json) = get_json(app, "/api/archive/history").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["transactions"].as_array().map(|a| a.len()), Some(0));
}

async fn post_json(app: axum::Router, uri: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .header("x-lineagefs-token", "test-token")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

fn sample_topology() -> serde_json::Value {
    let node = |id: u64, name: &str, stack: Option<u64>| {
        serde_json::json!({
            "id": id,
            "uri": format!("lineagefs://file/hash{id}"),
            "absolute_path": format!("C:/demo/{name}"),
            "file_name": name,
            "extension": "md",
            "size_bytes": 10,
            "created_at_ms": 1,
            "modified_at_ms": 2,
            "cdc_chunk_hashes": [id, id + 10],
            "version_stack_id": stack,
            "island_id": 1,
            "pos_x": id as f64 * 100.0,
            "pos_y": 0.0,
            "is_pinned": false,
            "blake3_hash": format!("hash{id}"),
            "kind": "text",
            "archived": false
        })
    };
    serde_json::json!({
        "format": "lineagefs-topology/v1",
        "exported_at_ms": 1,
        "islands": [{
            "id": 1,
            "inferred_title": "demo",
            "centroid_x": 50.0,
            "centroid_y": 0.0,
            "bounding_radius": 100.0,
            "is_pinned": false,
            "boundary_polygon": [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
            "member_count": 2,
            "keywords": ["demo"]
        }],
        "version_stacks": [{
            "id": 1,
            "member_file_ids": [1, 2],
            "head_file_id": 2,
            "stem_title": "note"
        }],
        "nodes": [node(1, "note_v1.md", Some(1)), node(2, "note_v2.md", Some(1))],
        "edges": [{
            "edge_id": 1,
            "source_file_id": 1,
            "target_file_id": 2,
            "relation_type": "version_evolution",
            "confidence": 0.99,
            "evidence_detail": "stem"
        }]
    })
}

#[tokio::test]
async fn import_topology_replaces_graph_and_validates() {
    let state = test_state();
    let app = build_router(state);
    let (status, json) = post_json(app.clone(), "/api/import/topology", sample_topology()).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["ok"], true);
    assert_eq!(json["imported"]["files"], 2);
    assert_eq!(json["imported"]["islands"], 1);
    assert_eq!(json["imported"]["stacks"], 1);
    assert_eq!(json["imported"]["edges"], 1);

    let (status, meta) = get_json(app.clone(), "/api/meta?compact=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta["files"].as_array().map(|a| a.len()), Some(2));
    assert_eq!(meta["stacks"].as_array().map(|a| a.len()), Some(1));
    assert_eq!(meta["edge_count"], 1);

    let mut bad = sample_topology();
    bad["format"] = serde_json::json!("lineagefs-topology/v0");
    let (status, json) = post_json(app.clone(), "/api/import/topology", bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json["error"].as_str().unwrap_or("").contains("format"));

    let mut dangling = sample_topology();
    dangling["edges"][0]["target_file_id"] = serde_json::json!(999);
    let (status, _) = post_json(app, "/api/import/topology", dangling).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn import_topology_rejects_paths_outside_roots() {
    let state = test_state();
    let app = build_router(state);
    let mut outside = sample_topology();
    outside["nodes"][0]["absolute_path"] = serde_json::json!("C:/Windows/System32/evil.md");
    let (status, json) = post_json(app.clone(), "/api/import/topology", outside).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json["error"].as_str().unwrap_or("").contains("outside mounted roots"));
    let (status, meta) = get_json(app, "/api/meta?compact=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta["files"].as_array().map(|a| a.len()), Some(0));
}

#[tokio::test]
async fn guard_blocks_non_loopback_host_and_origin() {
    let app = build_router(test_state());
    let bad_host = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .header("host", "evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

    let bad_origin = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

    let good = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .header("host", "127.0.0.1:47820")
                .header("origin", "http://127.0.0.1:47820")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(good.status(), StatusCode::OK);
}


#[tokio::test]
async fn post_requires_matching_api_token() {
    let app = build_router(test_state());
    let missing = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/import/topology")
                .header("content-type", "application/json")
                .body(Body::from(sample_topology().to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    let wrong = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/import/topology")
                .header("content-type", "application/json")
                .header("x-lineagefs-token", "wrong-token")
                .body(Body::from(sample_topology().to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    let valid = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/import/topology")
                .header("content-type", "application/json")
                .header("x-lineagefs-token", "test-token")
                .body(Body::from(sample_topology().to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
}


fn topology_with_paths(paths: &[std::path::PathBuf]) -> serde_json::Value {
    let mut topo = sample_topology();
    for (idx, path) in paths.iter().enumerate() {
        topo["nodes"][idx]["absolute_path"] = serde_json::json!(path.to_string_lossy());
        topo["nodes"][idx]["size_bytes"] = serde_json::json!(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0));
    }
    topo
}

#[tokio::test]
async fn archive_and_restore_preview_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let p1 = dir.path().join("note_v1.md");
    let p2 = dir.path().join("note_v2.md");
    std::fs::write(&p1, b"v1").unwrap();
    std::fs::write(&p2, b"v2").unwrap();
    let app = build_router(test_state_with_roots(vec![dir.path().to_path_buf()]));
    let (status, imported) = post_json(app.clone(), "/api/import/topology", topology_with_paths(&[p1.clone(), p2.clone()])).await;
    assert_eq!(status, StatusCode::OK, "{imported}");

    let (status, preview) = get_json(app.clone(), "/api/archive/preview?stack_id=1").await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["total_files"], 1);
    assert_eq!(preview["total_bytes"], 2);
    assert_eq!(preview["moves"][0]["file_name"], "note_v1.md");
    assert_eq!(preview["moves"][0]["exists"], true);
    assert!(preview["moves"][0]["target_path"].as_str().unwrap_or("").contains(".lineage_archive"));

    let (status, archived) = post_json(app.clone(), "/api/archive", serde_json::json!({"stack_id": 1})).await;
    assert_eq!(status, StatusCode::OK, "{archived}");
    let tx_id = archived["transaction"]["id"].as_u64().unwrap();
    assert_eq!(archived["transaction"]["moves"][0]["archived_path"], preview["moves"][0]["target_path"]);

    let (status, restore_preview) = get_json(app.clone(), &format!("/api/restore/preview?transaction_id={tx_id}")).await;
    assert_eq!(status, StatusCode::OK, "{restore_preview}");
    assert_eq!(restore_preview["status"], "committed");
    assert_eq!(restore_preview["total_files"], 1);
    assert_eq!(restore_preview["total_bytes"], 2);
    assert_eq!(restore_preview["moves"][0]["archived_exists"], true);
    assert_eq!(restore_preview["moves"][0]["original_exists"], false);

    let (status, restored) = post_json(app, "/api/restore", serde_json::json!({"transaction_id": tx_id})).await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored["transaction"]["status"], "restored");
    assert!(p1.exists());
    assert_eq!(std::fs::read(&p1).unwrap(), b"v1");
}

#[tokio::test]
async fn archive_error_redacts_mounted_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let p1 = root.join("note_v1.md");
    let p2 = root.join("note_v2.md");
    std::fs::write(&p1, b"v1").unwrap();
    std::fs::write(&p2, b"v2").unwrap();
    let archive_dir = root.join(".lineage_archive");
    std::fs::create_dir_all(&archive_dir).unwrap();
    std::fs::write(archive_dir.join("note"), b"blocker").unwrap();
    let app = build_router(test_state_with_roots(vec![root.to_path_buf()]));
    let (status, imported) = post_json(app.clone(), "/api/import/topology", topology_with_paths(&[p1, p2])).await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    let (status, error) = post_json(app, "/api/archive", serde_json::json!({"stack_id": 1})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let message = error["error"].as_str().unwrap_or("");
    assert!(message.contains("<root>"), "{message}");
    let root_str = root.to_string_lossy().to_ascii_lowercase();
    assert!(!message.to_ascii_lowercase().contains(&root_str), "{message}");
}


#[tokio::test]
async fn archive_audit_and_export_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let p1 = dir.path().join("note_v1.md");
    let p2 = dir.path().join("note_v2.md");
    std::fs::write(&p1, b"v1").unwrap();
    std::fs::write(&p2, b"v2").unwrap();
    let app = build_router(test_state_with_roots(vec![dir.path().to_path_buf()]));
    let (status, imported) = post_json(app.clone(), "/api/import/topology", topology_with_paths(&[p1, p2])).await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    let (status, archived) = post_json(app.clone(), "/api/archive", serde_json::json!({"stack_id": 1})).await;
    assert_eq!(status, StatusCode::OK, "{archived}");

    let (status, audit) = get_json(app.clone(), "/api/archive/audit").await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert_eq!(audit["ok"], true);
    assert_eq!(audit["committed"], 1);
    assert_eq!(audit["total_moves"], 1);

    let (status, exported) = get_json(app.clone(), "/api/archive/export?format=json").await;
    assert_eq!(status, StatusCode::OK, "{exported}");
    assert_eq!(exported["format"], "lineagefs-archive-audit/v1");
    assert_eq!(exported["transactions"].as_array().map(|a| a.len()), Some(1));
    assert_eq!(exported["audit"]["ok"], true);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/archive/export?format=markdown")
                .header("x-lineagefs-token", "test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("content-type").and_then(|v| v.to_str().ok()), Some("text/markdown; charset=utf-8"));
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let md = String::from_utf8_lossy(&bytes);
    assert!(md.contains("# LineageFS 归档审计报告"), "{md}");
    assert!(md.contains("note_v1.md"), "{md}");

    let (status, _) = get_json(app, "/api/archive/export?format=xml").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}


#[tokio::test]
async fn get_requires_token_and_accepts_cookie_header_or_query() {
    let app = build_router(test_state());
    let no_token = app
        .clone()
        .oneshot(Request::builder().uri("/api/meta?compact=1").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);

    let header = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/meta?compact=1")
                .header("x-lineagefs-token", "test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(header.status(), StatusCode::OK);

    let cookie = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/meta?compact=1")
                .header("cookie", "theme=dark; lineagefs_token=test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cookie.status(), StatusCode::OK);

    let query = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/meta?compact=1&token=test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(query.status(), StatusCode::OK);

    let health = app
        .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    let set_cookie = health
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(set_cookie.contains("lineagefs_token=test-token"), "{set_cookie}");
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.contains("SameSite=Strict"), "{set_cookie}");
}


#[tokio::test]
async fn search_endpoint_returns_fts_hits_and_respects_group() {
    let state = test_state();
    let f1 = make_test_node(1, "budget_notes.md", 100, vec![1]);
    let f2 = make_test_node(2, "pipeline.py", 200, vec![2]);
    state
        .store
        .replace_graph(
            &[f1, f2],
            &[
                FileFeatures {
                    file_id: 1,
                    text_excerpt: "quarterly photometry telescope budget forecast".into(),
                    keywords: vec!["budget".into(), "photometry".into()],
                    ..Default::default()
                },
                FileFeatures {
                    file_id: 2,
                    text_excerpt: "code photometry pipeline".into(),
                    keywords: vec!["pipeline".into()],
                    ..Default::default()
                },
            ],
            &[],
            &[],
            &[],
        )
        .unwrap();
    let app = build_router(state);
    let (status, json) = get_json(app.clone(), "/api/search?q=photometry&limit=10").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["engine"], "fts5-unicode61");
    assert_eq!(json["total"], 2);
    assert_eq!(json["hits"].as_array().unwrap().len(), 2);
    assert!(json["hits"][0]["snippet"].as_str().unwrap().contains("photometry"));
    let (_, table) = get_json(app.clone(), "/api/search?q=photometry&group=table").await;
    assert_eq!(table["total"], 0);
    let (_, code) = get_json(app, "/api/search?q=photometry&group=code").await;
    assert_eq!(code["total"], 1);
    assert_eq!(code["hits"][0]["file_id"], 2);
}


#[tokio::test]
async fn roots_organize_and_detach_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("Report  v1.TXT"), "same duplicate payload").unwrap();
    std::fs::write(root.join("copy.txt"), "same duplicate payload").unwrap();
    let state = test_state_with_roots(vec![]);
    let app = build_router(state.clone());

    let (status, listed) = get_json(app.clone(), "/api/roots").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["roots"].as_array().map(|a| a.len()), Some(0));

    let (status, bad) = post_json(app.clone(), "/api/roots", serde_json::json!({"roots": ["relative/path"]})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(bad["error"].as_str().unwrap_or("").contains("绝对路径"));

    let root_text = root.to_string_lossy().to_string();
    let (status, applied) = post_json(app.clone(), "/api/roots", serde_json::json!({"roots": [root_text]})).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["stats"]["files"], 2);
    assert_eq!(applied["roots"].as_array().map(|a| a.len()), Some(1));
    let (status, listed) = get_json(app.clone(), "/api/roots").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["roots"].as_array().map(|a| a.len()), Some(1));

    let (status, org) = get_json(app.clone(), "/api/organize/suggestions").await;
    assert_eq!(status, StatusCode::OK);
    assert!(org["duplicates"].as_array().map(|a| a.len()).unwrap_or(0) >= 1);
    assert!(org["naming"].as_array().map(|a| a.len()).unwrap_or(0) >= 1);

    let p1 = root.join("Report  v1.TXT");
    let p2 = root.join("copy.txt");
    let mut f1 = make_test_node(101, "Report  v1.TXT", 100, vec![1]);
    let mut f2 = make_test_node(102, "copy.txt", 200, vec![2]);
    f1.absolute_path = p1.to_string_lossy().to_string();
    f2.absolute_path = p2.to_string_lossy().to_string();
    f1.version_stack_id = Some(7);
    f2.version_stack_id = Some(7);
    state
        .store
        .replace_graph(
            &[f1, f2],
            &[FileFeatures { file_id: 101, ..Default::default() }, FileFeatures { file_id: 102, ..Default::default() }],
            &[lineagefs_core::model::VersionStack { id: 7, member_file_ids: vec![101, 102], head_file_id: 102, stem_title: "report".into() }],
            &[],
            &[],
        )
        .unwrap();
    let (status, detached) = post_json(app.clone(), "/api/stack/detach", serde_json::json!({"file_id": 101})).await;
    assert_eq!(status, StatusCode::OK, "{detached}");
    assert_eq!(detached["stack"]["member_file_ids"][0], 101);
    assert!(state.store.get_stack(7).unwrap().unwrap().member_file_ids == vec![102]);
    let (status, missing) = post_json(app, "/api/stack/detach", serde_json::json!({"file_id": 99999})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let _ = missing;
}
