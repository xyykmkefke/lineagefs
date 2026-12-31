use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as AxPath, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use crossbeam_channel::{Receiver, Sender};
use futures_util::{SinkExt, StreamExt};
use lineagefs_bridge::{build_pdfdecomp_url, BridgeEvent};
use lineagefs_core::container::parse_delimited_rows;
use lineagefs_core::layout::LayoutConfig;
use lineagefs_core::model::{
    ArchiveTransaction, ClusterIsland, FileId, FileMeta, FileNode, GpuCardInstance, IslandId, ScanStats,
    StackId, TopologyExport,
};
use lineagefs_core::thumbnail::{encode_png, generate_thumbnail, generate_tile};
use lineagefs_core::util::{
    constant_time_eq, language_for_extension, mime_for_extension, normalize_path_key, now_ms,
    random_token,
};
use lineagefs_store::Store;
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::broadcast;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::engine::{diff_scan_paths, GraphEngine};
use crate::scanner::scan_roots;
use crate::watcher::{PrunedWatcher, WatchBatch};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BridgeInfo {
    pub ws_url: String,
    pub token: String,
}

#[derive(Debug, Clone)]
pub enum IndexCommand {
    Paths(Vec<PathBuf>),
    Rescan,
    Reload,
    BridgeEvent(BridgeEvent),
    Shutdown,
}

pub struct AppState {
    pub store: Arc<Store>,
    pub engine: Arc<RwLock<GraphEngine>>,
    pub roots: Arc<RwLock<Vec<PathBuf>>>,
    pub roots_config: Option<PathBuf>,
    pub demo_root: Option<PathBuf>,
    pub watcher: Option<Arc<Mutex<Option<PrunedWatcher>>>>,
    pub ws_token: String,
    pub bridge: Arc<RwLock<Option<BridgeInfo>>>,
    pub events: broadcast::Sender<String>,
    pub cmd_tx: Sender<IndexCommand>,
    pub scan_stats: Arc<RwLock<Option<ScanStats>>>,
    pub started_at_ms: i64,
    pub web_dist: Option<PathBuf>,
    pub thumb_cache: Mutex<HashMap<(FileId, u32), Vec<u8>>>,
    pub atlas_cache: Mutex<Option<Vec<u8>>>,
    pub watch_suppress: Arc<Mutex<HashMap<String, i64>>>,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/meta", get(meta))
        .route("/api/search", get(search))
        .route("/api/instances.bin", get(instances_bin))
        .route("/api/islands", get(islands))
        .route("/api/lineage/{id}", get(lineage))
        .route("/api/stack/{id}", get(stack_detail))
        .route("/api/quicklook/{id}", get(quicklook))
        .route("/api/thumbnail/{id}", get(thumbnail))
        .route("/api/raw/{id}", get(raw_file))
        .route("/api/atlas.bin", get(atlas_bin))
        .route("/api/export/topology", get(export_topology_get))
        .route("/api/export", post(export_topology_post))
        .route("/api/import/topology", post(import_topology))
        .route("/api/archive", post(archive_stack))
        .route("/api/archive/preview", get(archive_preview))
        .route("/api/archive/audit", get(archive_audit))
        .route("/api/archive/export", get(archive_export))
        .route("/api/archive/history", get(archive_history))
        .route("/api/restore", post(restore_archive))
        .route("/api/restore/preview", get(restore_preview))
        .route("/api/pin", post(pin))
        .route("/api/move", post(move_file))
        .route("/api/move_island", post(move_island))
        .route("/api/rescan", post(rescan))
        .route("/api/roots", get(get_roots).post(set_roots))
        .route("/api/roots/pick", post(pick_root))
        .route("/api/roots/demo", post(add_demo_root))
        .route("/api/organize/suggestions", get(organize_suggestions))
        .route("/api/stack/detach", post(detach_stack))
        .route("/api/open", post(open_file))
        .route("/api/pdfdecomp/{id}", get(pdfdecomp_url))
        .route("/ws", get(ws_handler))
        .with_state(state.clone());
    let router = if let Some(dist) = &state.web_dist {
        let index = dist.join("index.html");
        api.fallback_service(ServeDir::new(dist).not_found_service(ServeFile::new(index)))
    } else {
        api.fallback(|| async {
            Html(
                "<!doctype html><meta charset=utf-8><title>LineageFS</title><body style=\"font-family:system-ui;background:#0b0f17;color:#e5e7eb;padding:40px\"><h1>LineageFS daemon</h1><p>Web UI dist not found. Run <code>npm run build</code> in <code>packages/lighttable-web</code> or pass <code>--web-dist</code>.</p></body>",
            )
        })
    };
    router
        .layer(CompressionLayer::new())
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), guard_local_request))
}

fn authority_is_loopback(authority: &str) -> bool {
    let authority = authority.trim();
    let host = if authority.starts_with('[') {
        authority
            .find(']')
            .map(|idx| &authority[..=idx])
            .unwrap_or(authority)
    } else {
        authority.split(':').next().unwrap_or("")
    };
    matches!(host.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

fn origin_is_allowed(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    if lower == "tauri://localhost" || lower == "http://tauri.localhost" || lower == "https://tauri.localhost" {
        return true;
    }
    let Some((scheme, rest)) = lower.split_once("://") else {
        return false;
    };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    authority_is_loopback(rest.split('/').next().unwrap_or(""))
}

async fn guard_local_request(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        if !authority_is_loopback(host) {
            return (StatusCode::FORBIDDEN, "forbidden host").into_response();
        }
    }
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if !origin_is_allowed(origin) {
            return (StatusCode::FORBIDDEN, "forbidden origin").into_response();
        }
    }
    let path = req.uri().path();
    if path.starts_with("/api/") && path != "/api/health" {
        let header_token = req.headers().get("x-lineagefs-token").and_then(|v| v.to_str().ok());
        let cookie_token = cookie_value(req.headers(), "lineagefs_token");
        let query_token = query_param(req.uri().query(), "token");
        let authorized = [header_token, cookie_token.as_deref(), query_token.as_deref()]
            .into_iter()
            .flatten()
            .any(|token| constant_time_eq(token.as_bytes(), state.ws_token.as_bytes()));
        if !authorized {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "missing or invalid api token"})),
            )
                .into_response();
        }
    }
    next.run(req).await
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            if key == name {
                Some(value.to_string())
            } else {
                None
            }
        })
}

fn query_param(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        if key == name {
            Some(value.to_string())
        } else {
            None
        }
    })
}

fn replace_case_insensitive(haystack: &str, needle: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut last = 0;
    while let Some(pos) = lower[last..].find(&needle_lower) {
        let start = last + pos;
        out.push_str(&haystack[last..start]);
        out.push_str("<root>");
        last = start + needle.len();
    }
    out.push_str(&haystack[last..]);
    out
}

fn redact_roots(roots: &[PathBuf], message: &str) -> String {
    let mut out = message.to_string();
    for root in roots {
        let raw = root.to_string_lossy().to_string();
        let mut variants = vec![raw.clone()];
        if let Ok(canon) = std::fs::canonicalize(root) {
            variants.push(canon.to_string_lossy().to_string());
        }
        for variant in variants {
            let trimmed = variant.trim_end_matches(['\\', '/']).to_string();
            if trimmed.len() < 3 {
                continue;
            }
            let slash = trimmed.replace('\\', "/");
            let backslash = trimmed.replace('/', "\\");
            for needle in [trimmed, slash, backslash] {
                out = replace_case_insensitive(&out, &needle);
            }
        }
    }
    out
}

fn redact_error(state: &AppState, err: &impl std::fmt::Display) -> String {
    redact_roots(&roots_snapshot(state), &err.to_string())
}

fn roots_snapshot(state: &AppState) -> Vec<PathBuf> {
    state.roots.read().clone()
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    state: Arc<AppState>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let app = build_router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

async fn health(State(state): State<Arc<AppState>>) -> Response {
    let (files, islands, stacks, edges) = {
        let engine = state.engine.read();
        (engine.files.len(), engine.islands.len(), engine.stacks.len(), engine.edges.len())
    };
    let store_stats = state.store.stats().unwrap_or_default();
    let bridge = state.bridge.read().clone();
    let scan_stats = state.scan_stats.read().clone();
    let mut response = Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "desktop_version": std::env::var("LINEAGEFS_DESKTOP_VERSION").ok(),
        "roots": roots_snapshot(&state).iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
        "roots_persisted": state.roots_config.is_some(),
        "watching": state.watcher.as_ref().map(|w| w.lock().is_some()).unwrap_or(false),
        "files": files,
        "islands": islands,
        "stacks": stacks,
        "edges": edges,
        "store": store_stats,
        "ws_token": state.ws_token,
        "bridge": bridge,
        "scan_stats": scan_stats,
        "vram_cap_bytes": 384u64 * 1024 * 1024,
        "started_at_ms": state.started_at_ms,
        "now_ms": now_ms()
    }))
    .into_response();
    let cookie = format!(
        "lineagefs_token={}; Path=/; HttpOnly; SameSite=Strict",
        state.ws_token
    );
    if let Ok(value) = header::HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

async fn meta(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let compact = q
        .get("compact")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let engine = state.engine.read();
    let files = engine.meta_list();
    let islands = engine.islands_sorted();
    let stacks = engine.stacks_sorted();
    let edge_count = engine.edges.len();
    let edges = if compact { Vec::new() } else { engine.edges_sorted() };
    Json(json!({
        "files": files,
        "islands": islands,
        "stacks": stacks,
        "edges": edges,
        "edge_count": edge_count,
        "stats": state.store.stats().unwrap_or_default()
    }))
}

async fn search(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let query = q.get("q").cloned().unwrap_or_default();
    let group = q.get("group").cloned().unwrap_or_else(|| "all".to_string());
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(20)
        .clamp(1, 50);
    let kinds: Option<Vec<&str>> = match group.as_str() {
        "document" => Some(vec!["document", "ebook"]),
        "pdf" => Some(vec!["pdf"]),
        "table" => Some(vec!["spreadsheet", "data"]),
        "code" => Some(vec!["code"]),
        "media" => Some(vec!["image", "audio", "video"]),
        "other" => Some(vec!["presentation", "text", "archive", "other"]),
        _ => None,
    };
    match state.store.search_files(&query, limit, kinds.as_deref()) {
        Ok(mut res) => {
            res.group = group;
            Json(res).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": redact_error(&state, &e)})),
        )
            .into_response(),
    }
}

async fn instances_bin(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let bbox = match (
        q.get("min_x").and_then(|v| v.parse::<f32>().ok()),
        q.get("min_y").and_then(|v| v.parse::<f32>().ok()),
        q.get("max_x").and_then(|v| v.parse::<f32>().ok()),
        q.get("max_y").and_then(|v| v.parse::<f32>().ok()),
    ) {
        (Some(a), Some(b), Some(c), Some(d)) => Some((a, b, c, d)),
        _ => None,
    };
    let instances: Vec<GpuCardInstance> = state.engine.read().instances(bbox);
    let count = instances.len();
    let bytes: &[u8] = bytemuck::cast_slice(&instances);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header("X-Instance-Count", count.to_string())
        .header("X-Instance-Stride", "48")
        .body(Body::from(bytes.to_vec()))
        .unwrap()
}

async fn islands(State(state): State<Arc<AppState>>) -> Json<Vec<ClusterIsland>> {
    Json(state.engine.read().islands_sorted())
}

async fn lineage(State(state): State<Arc<AppState>>, AxPath(id): AxPath<u64>) -> Response {
    match state.engine.read().lineage_for(id) {
        Some(view) => Json(view).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error":"file not found"}))).into_response(),
    }
}

async fn stack_detail(State(state): State<Arc<AppState>>, AxPath(id): AxPath<u64>) -> Response {
    match state.engine.read().stack_detail(id) {
        Some(detail) => Json(detail).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error":"stack not found"}))).into_response(),
    }
}

#[derive(serde::Serialize)]
struct QuickLookData {
    file: FileMeta,
    kind: String,
    language: Option<String>,
    text: Option<String>,
    pages: Option<Vec<String>>,
    rows: Option<Vec<Vec<String>>>,
    url: Option<String>,
    thumbnail_url: Option<String>,
    mime: Option<String>,
    page_count: u32,
    sheet_count: u32,
    keywords: Vec<String>,
    payload_kind: String,
    chunk_count: u32,
    size_bytes: u64,
    message: Option<String>,
}

async fn quicklook(State(state): State<Arc<AppState>>, AxPath(id): AxPath<u64>) -> Response {
    let (file, feat) = {
        let engine = state.engine.read();
        let Some(file) = engine.files.get(&id).cloned() else {
            return (StatusCode::NOT_FOUND, Json(json!({"error":"file not found"}))).into_response();
        };
        let feat = engine.features.get(&id).cloned().unwrap_or_default();
        (file, feat)
    };
    let meta = FileMeta::from(&file);
    let ext = file.extension.to_ascii_lowercase();
    let text = feat.text_excerpt.clone();
    let mut data = QuickLookData {
        file: meta,
        kind: "binary".to_string(),
        language: None,
        text: None,
        pages: None,
        rows: None,
        url: None,
        thumbnail_url: Some(format!("/api/thumbnail/{id}?size=512")),
        mime: Some(mime_for_extension(&ext).to_string()),
        page_count: feat.page_count,
        sheet_count: feat.sheet_count,
        keywords: feat.keywords.clone(),
        payload_kind: feat.payload_kind.clone(),
        chunk_count: feat.chunk_count,
        size_bytes: file.size_bytes,
        message: None,
    };
    match file.kind {
        lineagefs_core::model::FileKind::Image => {
            data.kind = "image".to_string();
            data.url = Some(format!("/api/raw/{id}"));
        }
        lineagefs_core::model::FileKind::Audio => {
            data.kind = "audio".to_string();
            data.url = Some(format!("/api/raw/{id}"));
        }
        lineagefs_core::model::FileKind::Video => {
            data.kind = "video".to_string();
            data.url = Some(format!("/api/raw/{id}"));
        }
        lineagefs_core::model::FileKind::Pdf => {
            data.kind = "pdf".to_string();
            data.url = Some(format!("/api/raw/{id}"));
            let pages: Vec<String> = if text.trim().is_empty() {
                Vec::new()
            } else {
                text.split('\x0c').map(|p| p.trim().to_string()).collect()
            };
            data.page_count = data.page_count.max(pages.len() as u32);
            data.pages = Some(pages);
            data.text = Some(text);
        }
        lineagefs_core::model::FileKind::Spreadsheet | lineagefs_core::model::FileKind::Data => {
            if ext == "csv" || ext == "tsv" {
                data.kind = "table".to_string();
                let delim = if ext == "tsv" { '\t' } else { ',' };
                data.rows = Some(parse_delimited_rows(&text, delim, 100));
                data.text = Some(text);
            } else if ext == "xlsx" {
                data.kind = "table".to_string();
                let mut rows: Vec<Vec<String>> = Vec::new();
                for line in text.lines().take(100) {
                    if line.starts_with("## ") {
                        rows.push(vec![line.trim_start_matches("## ").to_string()]);
                    } else {
                        rows.push(line.split('\t').map(|s| s.to_string()).collect());
                    }
                }
                data.rows = Some(rows);
                data.text = Some(text);
            } else {
                data.kind = "code".to_string();
                data.language = Some(language_for_extension(&ext).to_string());
                data.text = Some(text);
            }
        }
        lineagefs_core::model::FileKind::Code => {
            data.kind = "code".to_string();
            data.language = Some(language_for_extension(&ext).to_string());
            data.text = Some(text);
        }
        lineagefs_core::model::FileKind::Text
        | lineagefs_core::model::FileKind::Document
        | lineagefs_core::model::FileKind::Presentation
        | lineagefs_core::model::FileKind::Ebook => {
            data.kind = if ext == "md" || ext == "markdown" {
                "markdown".to_string()
            } else {
                "text".to_string()
            };
            data.language = Some(language_for_extension(&ext).to_string());
            data.text = Some(text);
        }
        _ => {
            data.message = Some("No inline preview for this file type. Use Open with default app.".to_string());
        }
    }
    Json(data).into_response()
}

async fn thumbnail(
    State(state): State<Arc<AppState>>,
    AxPath(id): AxPath<u64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let size = q
        .get("size")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(64)
        .clamp(32, 1024);
    let cache_key = (id, size);
    if let Some(png) = state.thumb_cache.lock().get(&cache_key).cloned() {
        return png_response(png);
    }
    let (file, feat) = {
        let engine = state.engine.read();
        let Some(file) = engine.files.get(&id).cloned() else {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        };
        let feat = engine.features.get(&id).cloned();
        (file, feat)
    };
    let path = PathBuf::from(&file.absolute_path);
    if !canonical_under_roots(&roots_snapshot(&state), &path) {
        return (StatusCode::FORBIDDEN, "outside mounted roots").into_response();
    }
    let rgba = if size <= 64 {
        generate_tile(&file, &path, feat.as_ref())
    } else {
        generate_thumbnail(&file, &path, feat.as_ref(), size)
    };
    let w = if size <= 64 { 64 } else { size };
    let png = match encode_png(&rgba, w, w) {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let mut cache = state.thumb_cache.lock();
    if cache.len() > 4096 {
        cache.clear();
    }
    cache.insert(cache_key, png.clone());
    png_response(png)
}

fn png_response(png: Vec<u8>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/png")
        .header(header::CACHE_CONTROL, "public, max-age=60")
        .body(Body::from(png))
        .unwrap()
}

async fn raw_file(
    State(state): State<Arc<AppState>>,
    AxPath(id): AxPath<u64>,
    headers: HeaderMap,
) -> Response {
    let file = {
        let engine = state.engine.read();
        match engine.files.get(&id).cloned() {
            Some(f) => f,
            None => return (StatusCode::NOT_FOUND, "not found").into_response(),
        }
    };
    let path = PathBuf::from(&file.absolute_path);
    if !canonical_under_roots(&roots_snapshot(&state), &path) {
        return (StatusCode::FORBIDDEN, "outside mounted roots").into_response();
    }
    let meta = match tokio::fs::metadata(&path).await {
        Ok(m) => m,
        Err(_) => return (StatusCode::NOT_FOUND, "file not found").into_response(),
    };
    let total = meta.len();
    let mime = mime_for_extension(&file.extension);
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (start, end, status) = if let Some(r) = range {
        match parse_range(r, total) {
            Some((s, e)) => (s, e, StatusCode::PARTIAL_CONTENT),
            None => return (StatusCode::RANGE_NOT_SATISFIABLE, "invalid range").into_response(),
        }
    } else {
        (0, total.saturating_sub(1), StatusCode::OK)
    };
    let len = if total == 0 { 0 } else { end.saturating_sub(start) + 1 };
    let mut f = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
    };
    if let Err(e) = f.seek(std::io::SeekFrom::Start(start)).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
    }
    let mut buf = vec![0u8; len as usize];
    if let Err(e) = f.read_exact(&mut buf).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
    }
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string());
    if status == StatusCode::PARTIAL_CONTENT {
        builder = builder.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"));
    }
    builder.body(Body::from(buf)).unwrap()
}

fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    if total == 0 {
        return None;
    }
    if a.is_empty() {
        let suffix: u64 = b.parse().ok()?;
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start: u64 = a.parse().ok()?;
    let end = if b.is_empty() {
        total - 1
    } else {
        b.parse::<u64>().ok()?.min(total - 1)
    };
    if start > end || start >= total {
        return None;
    }
    Some((start, end))
}

async fn atlas_bin(State(state): State<Arc<AppState>>) -> Response {
    if let Some(bytes) = state.atlas_cache.lock().clone() {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CACHE_CONTROL, "public, max-age=60")
            .body(Body::from(bytes))
            .unwrap();
    }
    let (files, features) = {
        let engine = state.engine.read();
        let mut files: Vec<FileNode> = engine
            .files
            .values()
            .filter(|f| {
                f.id >= 1
                    && f.id <= crate::engine::ATLAS_TILE_LIMIT as u64
                    && path_under_roots(&roots_snapshot(&state), Path::new(&f.absolute_path))
                    && (!Path::new(&f.absolute_path).exists()
                        || canonical_under_roots(&roots_snapshot(&state), Path::new(&f.absolute_path)))
            })
            .cloned()
            .collect();
        files.sort_by_key(|f| f.id);
        let features = engine.features.clone();
        (files, features)
    };
    let mut tiles = Vec::with_capacity(files.len());
    for file in &files {
        let feat = features.get(&file.id);
        let rgba = generate_tile(file, Path::new(&file.absolute_path), feat);
        tiles.push(lineagefs_gpu::atlas::AtlasTileInput {
            file_id: file.id,
            tile_index: crate::engine::tile_index_for_file(file.id),
            rgba,
        });
    }
    match lineagefs_gpu::atlas::build_atlas_payload(&tiles) {
        Ok(payload) => {
            let bytes = payload.to_bytes();
            *state.atlas_cache.lock() = Some(bytes.clone());
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CACHE_CONTROL, "public, max-age=60")
                .body(Body::from(bytes))
                .unwrap()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
    }
}

async fn export_topology_get(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let island_id = q.get("island_id").and_then(|s| s.parse::<u64>().ok());
    match state.store.export_topology(island_id) {
        Ok(topo) => Json(topo).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
    }
}

#[derive(Deserialize)]
struct ExportRequest {
    island_id: Option<IslandId>,
    out_path: Option<String>,
}

async fn export_topology_post(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExportRequest>,
) -> Response {
    match state.store.export_topology(req.island_id) {
        Ok(topo) => {
            let mut written = None;
            if let Some(out) = &req.out_path {
                let path = PathBuf::from(out);
                let json = match serde_json::to_string_pretty(&topo) {
                    Ok(j) => j,
                    Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
                };
                if let Err(e) = std::fs::write(&path, json) {
                    return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
                }
                written = Some(path.to_string_lossy().to_string());
            }
            Json(json!({"topology": topo, "written_to": written})).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ImportTopologyRequest {
    Direct(TopologyExport),
    Wrapped { topology: TopologyExport },
}

async fn import_topology(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ImportTopologyRequest>,
) -> Response {
    let topo = match req {
        ImportTopologyRequest::Direct(topo) => topo,
        ImportTopologyRequest::Wrapped { topology } => topology,
    };
    if topo
        .nodes
        .iter()
        .map(|n| n.absolute_path.as_str())
        .any(|path| !path_under_roots(&roots_snapshot(&state), Path::new(path)))
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "topology path outside mounted roots"})),
        )
            .into_response();
    }
    match state.store.import_topology(&topo) {
        Ok(summary) => {
            reload_engine(&state);
            state.thumb_cache.lock().clear();
            *state.atlas_cache.lock() = None;
            let _ = state
                .events
                .send(json!({"type":"graph_reloaded","reason":"import_topology","imported": summary}).to_string());
            Json(json!({"ok": true, "imported": summary})).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

#[derive(Deserialize)]
struct StackRequest {
    stack_id: StackId,
}

async fn archive_preview(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(stack_id) = q.get("stack_id").and_then(|v| v.parse::<u64>().ok()) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "stack_id required"}))).into_response();
    };
    match state.store.preview_archive_old_versions(stack_id) {
        Ok(preview) => {
            if preview
                .moves
                .iter()
                .any(|m| !path_under_roots(&roots_snapshot(&state), Path::new(&m.original_path)))
            {
                return (StatusCode::FORBIDDEN, "stack path outside mounted roots").into_response();
            }
            Json(preview).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

async fn restore_preview(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(transaction_id) = q.get("transaction_id").and_then(|v| v.parse::<u64>().ok()) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "transaction_id required"}))).into_response();
    };
    match state.store.preview_restore_archive(transaction_id) {
        Ok(preview) => {
            if preview.moves.iter().any(|m| {
                !path_under_roots(&roots_snapshot(&state), Path::new(&m.original_path))
                    || !path_under_roots(&roots_snapshot(&state), Path::new(&m.archived_path))
            }) {
                return (StatusCode::FORBIDDEN, "restore path outside mounted roots").into_response();
            }
            Json(preview).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

async fn archive_audit(State(state): State<Arc<AppState>>) -> Response {
    match state.store.audit_archive() {
        Ok(audit) => Json(audit).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

fn render_archive_markdown(
    transactions: &[ArchiveTransaction],
    audit: &lineagefs_core::model::ArchiveAudit,
    generated_at_ms: i64,
) -> String {
    let mut out = String::new();
    out.push_str("# LineageFS 归档审计报告\n\n");
    out.push_str(&format!("- 生成时间（ms）: {generated_at_ms}\n"));
    out.push_str(&format!("- 版本: {}\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!(
        "- 事务: {}（committed {} / restored {}）\n",
        audit.total_transactions, audit.committed, audit.restored
    ));
    out.push_str(&format!("- 文件移动: {}\n", audit.total_moves));
    out.push_str(&format!(
        "- 审计结果: {}\n",
        if audit.ok { "OK".to_string() } else { format!("{} 个问题", audit.issues.len()) }
    ));
    if !audit.issues.is_empty() {
        out.push_str("\n## 审计问题\n\n");
        for issue in &audit.issues {
            out.push_str(&format!(
                "- 事务 #{} · 文件 #{} · `{}`: {} (`{}`)\n",
                issue.transaction_id, issue.file_id, issue.kind, issue.message, issue.path
            ));
        }
    }
    for tx in transactions {
        out.push_str(&format!("\n## 事务 #{} ({})\n\n", tx.id, tx.status));
        out.push_str(&format!("- 类型: {}\n", tx.kind));
        out.push_str(&format!("- 备注: {}\n", tx.note));
        out.push_str(&format!("- 创建时间（ms）: {}\n", tx.created_at_ms));
        out.push_str(&format!(
            "- 还原时间（ms）: {}\n",
            tx.restored_at_ms.map(|v| v.to_string()).unwrap_or_else(|| "未还原".into())
        ));
        out.push_str(&format!("- 文件数: {}\n", tx.moves.len()));
        for m in &tx.moves {
            out.push_str(&format!("  - `{}` -> `{}`\n", m.original_path, m.archived_path));
        }
    }
    out
}

async fn archive_export(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let format = q.get("format").map(|v| v.as_str()).unwrap_or("json");
    let transactions = match state.store.list_archive_transactions() {
        Ok(t) => t,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    };
    let audit = match state.store.audit_archive() {
        Ok(a) => a,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    };
    let stats = state.store.stats().unwrap_or_default();
    let generated_at_ms = now_ms();
    match format {
        "json" => Json(json!({
            "format": "lineagefs-archive-audit/v1",
            "generated_at_ms": generated_at_ms,
            "version": env!("CARGO_PKG_VERSION"),
            "stats": stats,
            "audit": audit,
            "transactions": transactions,
        }))
        .into_response(),
        "markdown" | "md" => {
            let md = render_archive_markdown(&transactions, &audit, generated_at_ms);
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/markdown; charset=utf-8")
                .body(Body::from(md))
                .unwrap()
        }
        _ => (StatusCode::BAD_REQUEST, Json(json!({"error": "unsupported format (json|markdown)"}))).into_response(),
    }
}

async fn archive_history(State(state): State<Arc<AppState>>) -> Response {
    match state.store.list_archive_transactions() {
        Ok(transactions) => Json(json!({"transactions": transactions})).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

async fn archive_stack(State(state): State<Arc<AppState>>, Json(req): Json<StackRequest>) -> Response {
    match state.store.get_stack(req.stack_id) {
        Ok(Some(stack)) => {
            for fid in stack.member_file_ids.iter().filter(|id| **id != stack.head_file_id) {
                let Ok(Some(file)) = state.store.get_file(*fid) else {
                    return (StatusCode::BAD_REQUEST, "stack member not found").into_response();
                };
                if !canonical_under_roots(&roots_snapshot(&state), Path::new(&file.absolute_path)) {
                    return (StatusCode::FORBIDDEN, "stack path outside mounted roots").into_response();
                }
            }
        }
        Ok(None) => return (StatusCode::BAD_REQUEST, "stack not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
    }
    suppress_all_watch(&state, 2500);
    match state.store.archive_old_versions(req.stack_id) {
        Ok(tx) => {
            suppress_archive_moves(&state, &tx);
            reload_engine(&state);
            let _ = state.events.send(json!({"type":"graph_reloaded","reason":"archive","transaction":tx}).to_string());
            Json(json!({"transaction": tx})).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

#[derive(Deserialize)]
struct RestoreRequest {
    transaction_id: u64,
}

async fn restore_archive(State(state): State<Arc<AppState>>, Json(req): Json<RestoreRequest>) -> Response {
    match state.store.list_archive_transactions() {
        Ok(list) => {
            if let Some(tx) = list.into_iter().find(|t| t.id == req.transaction_id) {
                for m in &tx.moves {
                    if !path_under_roots(&roots_snapshot(&state), Path::new(&m.original_path)) {
                        return (StatusCode::FORBIDDEN, "restore target outside mounted roots").into_response();
                    }
                    if !canonical_under_roots(&roots_snapshot(&state), Path::new(&m.archived_path)) {
                        return (StatusCode::FORBIDDEN, "archive source outside mounted roots").into_response();
                    }
                }
            }
        }
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response(),
    }
    suppress_all_watch(&state, 2500);
    match state.store.restore_archive(req.transaction_id) {
        Ok(tx) => {
            suppress_archive_moves(&state, &tx);
            reload_engine(&state);
            let _ = state.events.send(json!({"type":"graph_reloaded","reason":"restore","transaction":tx}).to_string());
            Json(json!({"transaction": tx})).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

fn suppress_all_watch(state: &AppState, window_ms: i64) {
    state
        .watch_suppress
        .lock()
        .insert("__all__".to_string(), now_ms() + window_ms);
}

fn suppress_archive_moves(state: &AppState, tx: &ArchiveTransaction) {
    let until = now_ms() + 2500;
    let mut map = state.watch_suppress.lock();
    for m in &tx.moves {
        map.insert(normalize_path_key(&m.original_path), until);
        map.insert(normalize_path_key(&m.archived_path), until);
    }
}

fn reload_engine(state: &AppState) {
    let cfg = state.engine.read().cfg;
    if let Ok(engine) = GraphEngine::load_from_store(&state.store, cfg) {
        *state.engine.write() = engine;
        state.thumb_cache.lock().clear();
        *state.atlas_cache.lock() = None;
    }
}

#[derive(Deserialize)]
struct PinRequest {
    file_id: Option<FileId>,
    island_id: Option<IslandId>,
    pinned: bool,
}

async fn pin(State(state): State<Arc<AppState>>, Json(req): Json<PinRequest>) -> Response {
    if let Some(fid) = req.file_id {
        if let Err(e) = state.store.set_file_pinned(fid, req.pinned) {
            return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
        }
        if let Some(f) = state.engine.write().files.get_mut(&fid) {
            f.is_pinned = req.pinned;
        }
        let _ = state.events.send(json!({"type":"pin_updated","file_id":fid,"pinned":req.pinned}).to_string());
        return Json(json!({"ok":true})).into_response();
    }
    if let Some(iid) = req.island_id {
        if let Err(e) = state.store.set_island_pinned(iid, req.pinned) {
            return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
        }
        if let Some(i) = state.engine.write().islands.get_mut(&iid) {
            i.is_pinned = req.pinned;
        }
        let _ = state.events.send(json!({"type":"pin_updated","island_id":iid,"pinned":req.pinned}).to_string());
        return Json(json!({"ok":true})).into_response();
    }
    (StatusCode::BAD_REQUEST, "file_id or island_id required").into_response()
}

#[derive(Deserialize)]
struct MoveRequest {
    file_id: FileId,
    x: f64,
    y: f64,
}

async fn move_file(State(state): State<Arc<AppState>>, Json(req): Json<MoveRequest>) -> Response {
    if let Err(e) = state.store.update_file_position(req.file_id, req.x, req.y, true) {
        return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
    }
    if let Some(f) = state.engine.write().files.get_mut(&req.file_id) {
        f.pos_x = req.x;
        f.pos_y = req.y;
        f.is_pinned = true;
    }
    let _ = state.events.send(json!({"type":"file_moved","file_id":req.file_id,"x":req.x,"y":req.y,"pinned":true}).to_string());
    Json(json!({"ok":true})).into_response()
}

#[derive(Deserialize)]
struct MoveIslandRequest {
    island_id: IslandId,
    x: f64,
    y: f64,
}

async fn move_island(State(state): State<Arc<AppState>>, Json(req): Json<MoveIslandRequest>) -> Response {
    if let Err(e) = state.store.update_island_position(req.island_id, req.x, req.y, true) {
        return (StatusCode::INTERNAL_SERVER_ERROR, redact_error(&state, &e)).into_response();
    }
    if let Some(i) = state.engine.write().islands.get_mut(&req.island_id) {
        i.centroid_x = req.x;
        i.centroid_y = req.y;
        i.is_pinned = true;
    }
    let _ = state.events.send(json!({"type":"island_moved","island_id":req.island_id,"x":req.x,"y":req.y,"pinned":true}).to_string());
    Json(json!({"ok":true})).into_response()
}

async fn rescan(State(state): State<Arc<AppState>>) -> Json<Value> {
    let _ = state.cmd_tx.send(IndexCommand::Rescan);
    Json(json!({"queued":true}))
}

#[derive(Deserialize)]
struct RootsRequest {
    roots: Vec<String>,
}

pub fn load_roots_config(path: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .get("roots")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

fn save_roots_config(path: &Path, roots: &[PathBuf]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = json!({"roots": roots.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>()});
    std::fs::write(path, serde_json::to_vec_pretty(&payload).unwrap_or_default())
}

fn normalize_roots(raw: &[String]) -> std::result::Result<Vec<PathBuf>, String> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for item in raw {
        let text = item.trim();
        if text.is_empty() {
            continue;
        }
        let path = PathBuf::from(text);
        if !path.is_absolute() {
            return Err(format!("必须是绝对路径：{text}"));
        }
        if !path.is_dir() {
            return Err(format!("目录不存在或不是文件夹：{text}"));
        }
        let display = PathBuf::from(lineagefs_core::canonical_display_path(&path));
        let key = normalize_path_key(&display.to_string_lossy());
        if seen.insert(key) {
            out.push(display);
        }
    }
    Ok(out)
}

async fn get_roots(State(state): State<Arc<AppState>>) -> Json<Value> {
    let roots = roots_snapshot(&state);
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok();
    Json(json!({
        "roots": roots.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
        "demo_root": state.demo_root.as_ref().map(|p| p.to_string_lossy().to_string()),
        "home": home,
        "platform": std::env::consts::OS,
        "can_pick": cfg!(target_os = "windows"),
        "persisted": state.roots_config.is_some(),
        "watching": state.watcher.as_ref().map(|w| w.lock().is_some()).unwrap_or(false)
    }))
}

async fn apply_roots(state: &Arc<AppState>, new_roots: Vec<PathBuf>) -> std::result::Result<Value, String> {
    let roots_for_task = new_roots.clone();
    let store = state.store.clone();
    let engine = state.engine.clone();
    let scan = tokio::task::spawn_blocking(move || -> anyhow::Result<crate::engine::ScanOutcome> {
        let outcome = scan_roots(&roots_for_task, &store, LayoutConfig::default(), None)?;
        let cfg = engine.read().cfg;
        let fresh = GraphEngine::load_from_store(&store, cfg)?;
        *engine.write() = fresh;
        Ok(outcome)
    })
    .await
    .map_err(|e| format!("索引任务失败：{e}"))?
    .map_err(|e| e.to_string())?;
    *state.roots.write() = new_roots.clone();
    *state.scan_stats.write() = Some(scan.stats.clone());
    state.thumb_cache.lock().clear();
    *state.atlas_cache.lock() = None;
    if let Some(watcher) = &state.watcher {
        if let Some(w) = watcher.lock().as_ref() {
            w.set_roots(&new_roots);
        }
    }
    let persisted = if let Some(cfg_path) = &state.roots_config {
        save_roots_config(cfg_path, &new_roots).is_ok()
    } else {
        false
    };
    let _ = state.events.send(json!({
        "type": "graph_reloaded",
        "reason": "roots_changed",
        "roots": new_roots.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>()
    }).to_string());
    let _ = state.events.send(json!({"type": "roots_changed", "roots": new_roots.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>()}).to_string());
    Ok(json!({
        "ok": true,
        "roots": new_roots.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
        "stats": scan.stats,
        "persisted": persisted
    }))
}

async fn set_roots(State(state): State<Arc<AppState>>, Json(req): Json<RootsRequest>) -> Response {
    let new_roots = match normalize_roots(&req.roots) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    };
    match apply_roots(&state, new_roots).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

async fn add_demo_root(State(state): State<Arc<AppState>>) -> Response {
    let Some(demo) = state.demo_root.clone() else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "未找到演示数据目录"}))).into_response();
    };
    if !demo.is_dir() {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "演示数据目录不存在"}))).into_response();
    }
    let mut roots = roots_snapshot(&state);
    let key = normalize_path_key(&demo.to_string_lossy());
    if !roots.iter().any(|r| normalize_path_key(&r.to_string_lossy()) == key) {
        roots.push(PathBuf::from(lineagefs_core::canonical_display_path(&demo)));
    }
    match apply_roots(&state, roots).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

async fn organize_suggestions(State(state): State<Arc<AppState>>) -> Response {
    match state.store.organize_report() {
        Ok(report) => Json(report).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

#[derive(Deserialize)]
struct DetachRequest {
    file_id: FileId,
}

async fn detach_stack(State(state): State<Arc<AppState>>, Json(req): Json<DetachRequest>) -> Response {
    let Some(file) = state.store.get_file(req.file_id).ok().flatten() else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "file not found"}))).into_response();
    };
    if !canonical_under_roots(&roots_snapshot(&state), Path::new(&file.absolute_path)) {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "path outside mounted roots"}))).into_response();
    }
    match state.store.detach_from_stack(req.file_id) {
        Ok(stack) => {
            reload_engine(&state);
            let _ = state
                .events
                .send(json!({"type":"graph_reloaded","reason":"detach_stack","file_id":req.file_id,"stack":stack}).to_string());
            Json(json!({"ok": true, "stack": stack})).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": redact_error(&state, &e)}))).into_response(),
    }
}

async fn pick_root() -> Response {
    #[cfg(target_os = "windows")]
    {
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '选择 LineageFS 要索引的文件夹'; $d.ShowNewFolderButton = $true; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8; Write-Output $d.SelectedPath }";
        let out = tokio::task::spawn_blocking(move || {
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-STA", "-Command", script])
                .output()
        })
        .await;
        match out {
            Ok(Ok(output)) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if text.is_empty() {
                    return Json(json!({"cancelled": true})).into_response();
                }
                let path = PathBuf::from(&text);
                if !path.is_dir() {
                    return (StatusCode::BAD_REQUEST, Json(json!({"error": "所选目录不可用"}))).into_response();
                }
                Json(json!({"path": lineagefs_core::canonical_display_path(&path)})).into_response()
            }
            _ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "无法打开系统文件夹选择器，请直接输入绝对路径"}))).into_response(),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        (StatusCode::NOT_IMPLEMENTED, Json(json!({"error": "当前平台不支持系统文件夹选择器，请直接输入绝对路径"}))).into_response()
    }
}

#[derive(Deserialize)]
struct OpenRequest {
    file_id: FileId,
}

async fn open_file(State(state): State<Arc<AppState>>, Json(req): Json<OpenRequest>) -> Response {
    let file = {
        let engine = state.engine.read();
        match engine.files.get(&req.file_id).cloned() {
            Some(f) => f,
            None => return (StatusCode::NOT_FOUND, "not found").into_response(),
        }
    };
    let path = PathBuf::from(&file.absolute_path);
    if !canonical_under_roots(&roots_snapshot(&state), &path) {
        return (StatusCode::FORBIDDEN, "outside mounted roots").into_response();
    }
    match open_with_default_app(&path) {
        Ok(()) => Json(json!({"opened":true})).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "failed to open file").into_response(),
    }
}

fn open_with_default_app(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer").arg(path).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}

async fn pdfdecomp_url(State(state): State<Arc<AppState>>, AxPath(id): AxPath<u64>) -> Response {
    let file = {
        let engine = state.engine.read();
        match engine.files.get(&id).cloned() {
            Some(f) => f,
            None => return (StatusCode::NOT_FOUND, "not found").into_response(),
        }
    };
    let Some(info) = state.bridge.read().clone() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "bridge not running").into_response();
    };
    let url = build_pdfdecomp_url(&info.ws_url, &info.token, &file.uri);
    Json(json!({
        "url": url,
        "ws_url": info.ws_url,
        "token": info.token,
        "uri": file.uri,
        "file": FileMeta::from(&file)
    }))
    .into_response()
}

async fn ws_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    let token = q.get("token").map(|s| s.as_str()).unwrap_or("");
    if !constant_time_eq(token.as_bytes(), state.ws_token.as_bytes()) {
        return (StatusCode::UNAUTHORIZED, "invalid ws token").into_response();
    }
    ws.on_upgrade(move |socket| ws_session(socket, state))
}

async fn ws_session(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();
    let hello = {
        let engine = state.engine.read();
        json!({
            "type":"hello",
            "files": engine.files.len(),
            "islands": engine.islands.len(),
            "stacks": engine.stacks.len(),
            "edges": engine.edges.len(),
            "now_ms": now_ms()
        })
    };
    if sender.send(Message::Text(hello.to_string().into())).await.is_err() {
        return;
    }
    let mut rx = state.events.subscribe();
    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(text) => {
                        if sender.send(Message::Text(text.into())).await.is_err() { break; }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let _ = sender.send(Message::Text(json!({"type":"lagged"}).to_string().into())).await;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            msg = receiver.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        if t.as_str().contains("\"ping\"") {
                            let _ = sender.send(Message::Text(json!({"type":"pong","now_ms":now_ms()}).to_string().into())).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

fn path_under_roots(roots: &[PathBuf], path: &Path) -> bool {
    let key = normalize_path_key(&path.to_string_lossy());
    roots.iter().any(|root| {
        let rk = normalize_path_key(&root.to_string_lossy());
        key == rk || key.starts_with(&format!("{rk}/"))
    })
}

fn canonical_under_roots(roots: &[PathBuf], path: &Path) -> bool {
    if !path_under_roots(roots, path) {
        return false;
    }
    let Ok(canon) = std::fs::canonicalize(path) else {
        return false;
    };
    roots.iter().any(|root| {
        std::fs::canonicalize(root)
            .map(|canon_root| canon.starts_with(&canon_root))
            .unwrap_or(false)
    })
}

/// Indexer thread: consumes debounced watch batches and bridge/index commands.
pub fn spawn_indexer(
    engine: Arc<RwLock<GraphEngine>>,
    store: Arc<Store>,
    roots: Arc<RwLock<Vec<PathBuf>>>,
    watch_rx: Receiver<WatchBatch>,
    cmd_rx: Receiver<IndexCommand>,
    events: broadcast::Sender<String>,
    bridge_events: Option<broadcast::Sender<BridgeEvent>>,
    watch_suppress: Arc<Mutex<HashMap<String, i64>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("lineagefs-indexer".to_string())
        .spawn(move || {
            loop {
                let roots_now = roots.read().clone();
                crossbeam_channel::select! {
                    recv(watch_rx) -> msg => {
                        match msg {
                            Ok(WatchBatch::Paths(paths)) => process_paths(&engine, &store, &roots_now, &paths, &events, &bridge_events, &watch_suppress),
                            Ok(WatchBatch::Rescan) => process_rescan(&engine, &store, &roots_now, &events),
                            Err(_) => {}
                        }
                    }
                    recv(cmd_rx) -> cmd => {
                        match cmd {
                            Ok(IndexCommand::Paths(paths)) => process_paths(&engine, &store, &roots_now, &paths, &events, &bridge_events, &watch_suppress),
                            Ok(IndexCommand::Rescan) => process_rescan(&engine, &store, &roots_now, &events),
                            Ok(IndexCommand::Reload) => process_reload(&engine, &store, &roots_now, &events),
                            Ok(IndexCommand::BridgeEvent(ev)) => match ev {
                                BridgeEvent::FilesChanged { paths } => {
                                    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
                                    process_paths(&engine, &store, &roots_now, &paths, &events, &bridge_events, &watch_suppress);
                                }
                                BridgeEvent::ArchiveOrRestore => {
                                    watch_suppress.lock().insert("__all__".to_string(), now_ms() + 1200);
                                    process_reload(&engine, &store, &roots_now, &events);
                                }
                            },
                            Ok(IndexCommand::Shutdown) => break,
                            Err(_) => break,
                        }
                    }
                }
            }
        })
        .expect("spawn indexer")
}

fn process_paths(
    engine: &Arc<RwLock<GraphEngine>>,
    store: &Arc<Store>,
    roots: &[PathBuf],
    paths: &[PathBuf],
    events: &broadcast::Sender<String>,
    bridge_events: &Option<broadcast::Sender<BridgeEvent>>,
    watch_suppress: &Arc<Mutex<HashMap<String, i64>>>,
) {
    if paths.is_empty() {
        return;
    }
    let now = now_ms();
    let paths: Vec<PathBuf> = {
        let mut map = watch_suppress.lock();
        map.retain(|_, until| *until > now);
        if map.contains_key("__all__") {
            Vec::new()
        } else {
            paths
                .iter()
                .filter(|p| !map.contains_key(&normalize_path_key(&p.to_string_lossy())))
                .cloned()
                .collect()
        }
    };
    if paths.is_empty() {
        return;
    }
    let result = {
        let mut eng = engine.write();
        eng.apply_changes(store, &paths)
    };
    match result {
        Ok(change) => {
            if !change.upserted_files.is_empty()
                || !change.removed_file_ids.is_empty()
                || !change.upserted_islands.is_empty()
                || !change.removed_island_ids.is_empty()
                || !change.upserted_stacks.is_empty()
                || !change.removed_stack_ids.is_empty()
                || !change.added_edges.is_empty()
                || !change.removed_edge_ids.is_empty()
            {
                let payload = json!({
                    "type":"graph_delta",
                    "upserted_files": change.upserted_files,
                    "removed_file_ids": change.removed_file_ids,
                    "upserted_islands": change.upserted_islands,
                    "removed_island_ids": change.removed_island_ids,
                    "upserted_stacks": change.upserted_stacks,
                    "removed_stack_ids": change.removed_stack_ids,
                    "added_edges": change.added_edges,
                    "removed_edge_ids": change.removed_edge_ids,
                    "duration_ms": change.duration_ms,
                    "now_ms": now_ms()
                });
                let _ = events.send(payload.to_string());
            }
            if let Some(tx) = bridge_events {
                let _ = tx.send(BridgeEvent::FilesChanged {
                    paths: paths.iter().map(|p| p.to_string_lossy().to_string()).collect(),
                });
            }
        }
        Err(e) => {
            let _ = events.send(json!({"type":"index_error","message":redact_roots(roots, &e.to_string())}).to_string());
        }
    }
    maybe_auto_compact(store);
}

fn process_rescan(
    engine: &Arc<RwLock<GraphEngine>>,
    store: &Arc<Store>,
    roots: &[PathBuf],
    events: &broadcast::Sender<String>,
) {
    let _ = events.send(json!({"type":"rescan_started","now_ms":now_ms()}).to_string());
    let paths = {
        let eng = engine.read();
        diff_scan_paths(roots, &eng)
    };
    if !paths.is_empty() {
        let result = {
            let mut eng = engine.write();
            eng.apply_changes(store, &paths)
        };
        match result {
            Ok(change) => {
                let _ = events.send(
                    json!({
                        "type":"graph_delta",
                        "upserted_files": change.upserted_files,
                        "removed_file_ids": change.removed_file_ids,
                        "upserted_islands": change.upserted_islands,
                        "removed_island_ids": change.removed_island_ids,
                        "upserted_stacks": change.upserted_stacks,
                        "removed_stack_ids": change.removed_stack_ids,
                        "added_edges": change.added_edges,
                        "removed_edge_ids": change.removed_edge_ids,
                        "duration_ms": change.duration_ms,
                        "rescan": true,
                        "now_ms": now_ms()
                    })
                    .to_string(),
                );
            }
            Err(e) => {
                let _ = events.send(json!({"type":"index_error","message":redact_roots(roots, &e.to_string())}).to_string());
            }
        }
    }
    maybe_auto_compact(store);
    let _ = events.send(json!({"type":"rescan_complete","paths":paths.len(),"now_ms":now_ms()}).to_string());
}

fn process_reload(
    engine: &Arc<RwLock<GraphEngine>>,
    store: &Arc<Store>,
    roots: &[PathBuf],
    events: &broadcast::Sender<String>,
) {
    let cfg = engine.read().cfg;
    match GraphEngine::load_from_store(store, cfg) {
        Ok(new_engine) => {
            let files = new_engine.files.len();
            let islands = new_engine.islands.len();
            *engine.write() = new_engine;
            maybe_auto_compact(store);
            let _ = events.send(json!({"type":"graph_reloaded","files":files,"islands":islands,"now_ms":now_ms()}).to_string());
        }
        Err(e) => {
            let _ = events.send(json!({"type":"index_error","message":redact_roots(roots, &e.to_string())}).to_string());
        }
    }
}

fn maybe_auto_compact(store: &Store) {
    match store.maybe_compact() {
        Ok(Some(report)) => eprintln!(
            "[store] auto compact {} -> {} bytes (saved {} bytes)",
            report.db_bytes_before, report.db_bytes_after, report.saved_bytes
        ),
        Ok(None) => {}
        Err(e) => eprintln!("[store] auto compact skipped: {e}"),
    }
}

pub fn make_ws_token() -> String {
    random_token(24)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_roots_hides_mounted_root_variants() {
        let roots = vec![PathBuf::from("C:/demo")];
        let msg = r"failed to move C:\demo\note.md into c:/demo/.lineage_archive/x";
        let redacted = redact_roots(&roots, msg);
        assert!(!redacted.to_ascii_lowercase().contains("c:/demo"));
        assert!(redacted.contains("<root>"));
    }
}
