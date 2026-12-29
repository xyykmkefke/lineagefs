use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use crossbeam_channel::unbounded;
use lineagefs_core::layout::LayoutConfig;
use lineagefs_daemon::engine::GraphEngine;
use lineagefs_daemon::server::{build_router, AppState};
use lineagefs_store::Store;
use parking_lot::{Mutex, RwLock};
use tokio::sync::broadcast;
use tower::ServiceExt;

fn test_state() -> Arc<AppState> {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let engine = Arc::new(RwLock::new(GraphEngine::empty(LayoutConfig::default())));
    let (events, _) = broadcast::channel(16);
    let (cmd_tx, _cmd_rx) = unbounded();
    Arc::new(AppState {
        store,
        engine,
        roots: Vec::new(),
        ws_token: "test-token".to_string(),
        bridge: Arc::new(RwLock::new(None)),
        events,
        cmd_tx,
        scan_stats: Arc::new(RwLock::new(None)),
        started_at_ms: 0,
        web_dist: None,
        thumb_cache: Mutex::new(std::collections::HashMap::new()),
        atlas_cache: Mutex::new(None),
    })
}

async fn get_json(app: axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let resp = app
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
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
