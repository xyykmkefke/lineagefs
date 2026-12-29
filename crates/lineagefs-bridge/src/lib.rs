use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use lineagefs_core::model::{FileId, FileMeta, FileNode, StackId, TopologyExport};
use lineagefs_core::util::{
    blake3_file, constant_time_eq, extension_lower, file_stem, normalize_path_key, random_token,
    write_atomic,
};
use lineagefs_store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

pub const BRIDGE_PROTOCOL: &str = "lineagefs-bridge/v1";
pub const MAX_CHUNK_BYTES: usize = 1024 * 1024;
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeEvent {
    FilesChanged { paths: Vec<String> },
    ArchiveOrRestore,
}

#[derive(Clone)]
pub struct BridgeConfig {
    pub bind: SocketAddr,
    pub token: String,
    pub roots: Vec<PathBuf>,
    pub store: Arc<Store>,
    pub on_event: Option<Arc<dyn Fn(BridgeEvent) + Send + Sync>>,
}

impl BridgeConfig {
    pub fn loopback(store: Arc<Store>, roots: Vec<PathBuf>) -> Self {
        Self {
            bind: "127.0.0.1:0".parse().unwrap(),
            token: random_token(32),
            roots,
            store,
            on_event: None,
        }
    }
}

pub struct BridgeHandle {
    pub addr: SocketAddr,
    pub token: String,
    pub event_tx: broadcast::Sender<BridgeEvent>,
    shutdown_tx: watch::Sender<bool>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl BridgeHandle {
    pub fn ws_url(&self) -> String {
        format!("ws://{}/bridge", self.addr)
    }

    pub fn pdfdecomp_url(&self, uri: &str) -> String {
        format!(
            "pdfdecomp://open?bridge={}&token={}&uri={}",
            percent_encode(&self.ws_url()),
            percent_encode(&self.token),
            percent_encode(uri)
        )
    }

    pub fn notify(&self, event: BridgeEvent) {
        let _ = self.event_tx.send(event);
    }

    pub fn shutdown(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(join) = self.join.take() {
            join.abort();
        }
    }
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

pub async fn start_bridge(config: BridgeConfig) -> anyhow::Result<BridgeHandle> {
    if !config.bind.ip().is_loopback() {
        anyhow::bail!("bridge must bind to a loopback address");
    }
    let listener = TcpListener::bind(config.bind).await?;
    let addr = listener.local_addr()?;
    let (event_tx, _) = broadcast::channel::<BridgeEvent>(256);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let state = Arc::new(ServerState {
        token: config.token.clone(),
        roots: config.roots.clone(),
        store: config.store.clone(),
        on_event: config.on_event.clone(),
        event_tx: event_tx.clone(),
    });
    let join = tokio::spawn(accept_loop(listener, state, shutdown_rx));
    Ok(BridgeHandle {
        addr,
        token: config.token,
        event_tx,
        shutdown_tx,
        join: Some(join),
    })
}

struct ServerState {
    token: String,
    roots: Vec<PathBuf>,
    store: Arc<Store>,
    on_event: Option<Arc<dyn Fn(BridgeEvent) + Send + Sync>>,
    event_tx: broadcast::Sender<BridgeEvent>,
}

async fn accept_loop(listener: TcpListener, state: Arc<ServerState>, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() { break; }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        if !peer.ip().is_loopback() {
                            continue;
                        }
                        let state = state.clone();
                        let shutdown = shutdown.clone();
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, state, shutdown).await;
                        });
                    }
                    Err(_) => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
}

async fn handle_connection(
    stream: TcpStream,
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let mut ws = tokio_tungstenite::accept_async(stream).await?;
    let session_id = uuid::Uuid::new_v4().to_string();

    // First message must authenticate within 5 seconds.
    let auth_msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await;
    let auth_ok = match auth_msg {
        Ok(Some(Ok(Message::Text(text)))) => {
            let v: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
            let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let token = v.get("token").and_then(|x| x.as_str()).unwrap_or("");
            ty == "auth" && constant_time_eq(token.as_bytes(), state.token.as_bytes())
        }
        _ => false,
    };
    if !auth_ok {
        let _ = send_json(&mut ws, &json!({"type":"error","code":"unauthorized","message":"invalid or missing bridge token"})).await;
        let _ = ws.close(None).await;
        return Ok(());
    }
    send_json(
        &mut ws,
        &json!({"type":"auth_ok","session_id":session_id,"protocol":BRIDGE_PROTOCOL,"pid":std::process::id()}),
    )
    .await?;

    let mut events = state.event_tx.subscribe();
    let mut subscribed = false;
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() { break; }
            }
            ev = events.recv() => {
                if !subscribed { continue; }
                match ev {
                    Ok(BridgeEvent::FilesChanged { paths }) => {
                        let _ = send_json(&mut ws, &json!({"type":"file_changed","paths":paths})).await;
                    }
                    Ok(BridgeEvent::ArchiveOrRestore) => {
                        let _ = send_json(&mut ws, &json!({"type":"archive_updated"})).await;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let _ = send_json(&mut ws, &json!({"type":"file_changed","paths":[],"lagged":true})).await;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            msg = ws.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if text.len() > MAX_MESSAGE_BYTES {
                            let _ = send_json(&mut ws, &json!({"type":"error","code":"message_too_large","message":"message exceeds 16 MiB"})).await;
                            continue;
                        }
                        let value: Value = match serde_json::from_str(text.as_str()) {
                            Ok(v) => v,
                            Err(e) => {
                                let _ = send_json(&mut ws, &json!({"type":"error","code":"bad_json","message":e.to_string()})).await;
                                continue;
                            }
                        };
                        let ty = value.get("type").and_then(|x| x.as_str()).unwrap_or("");
                        match ty {
                            "ping" => { let _ = send_json(&mut ws, &json!({"type":"pong"})).await; }
                            "subscribe" => {
                                subscribed = true;
                                let _ = send_json(&mut ws, &json!({"type":"subscribed"})).await;
                            }
                            "resolve_uri" => {
                                let resp = handle_resolve_uri(&state, &value);
                                let _ = send_json(&mut ws, &resp).await;
                            }
                            "read_chunk" => {
                                let resp = handle_read_chunk(&state, &value).await;
                                let _ = send_json(&mut ws, &resp).await;
                            }
                            "apply_patch" => {
                                let resp = handle_apply_patch(&state, &value).await;
                                let _ = send_json(&mut ws, &resp).await;
                            }
                            "export_topology" => {
                                let island_id = value.get("island_id").and_then(|x| x.as_u64());
                                match state.store.export_topology(island_id) {
                                    Ok(topo) => {
                                        let _ = send_json(&mut ws, &json!({"type":"topology","topology":topo})).await;
                                    }
                                    Err(e) => {
                                        let _ = send_json(&mut ws, &json!({"type":"error","code":"store_error","message":e.to_string()})).await;
                                    }
                                }
                            }
                            "archive_stack" => {
                                let stack_id = value.get("stack_id").and_then(|x| x.as_u64()).unwrap_or(0);
                                match state.store.archive_old_versions(stack_id) {
                                    Ok(tx) => {
                                        notify_event(&state, BridgeEvent::ArchiveOrRestore);
                                        let _ = send_json(&mut ws, &json!({"type":"archive_result","transaction":tx})).await;
                                    }
                                    Err(e) => {
                                        let _ = send_json(&mut ws, &json!({"type":"error","code":"archive_failed","message":e.to_string()})).await;
                                    }
                                }
                            }
                            "restore_transaction" => {
                                let tx_id = value.get("transaction_id").and_then(|x| x.as_u64()).unwrap_or(0);
                                match state.store.restore_archive(tx_id) {
                                    Ok(tx) => {
                                        notify_event(&state, BridgeEvent::ArchiveOrRestore);
                                        let _ = send_json(&mut ws, &json!({"type":"restore_result","transaction":tx})).await;
                                    }
                                    Err(e) => {
                                        let _ = send_json(&mut ws, &json!({"type":"error","code":"restore_failed","message":e.to_string()})).await;
                                    }
                                }
                            }
                            _ => {
                                let _ = send_json(&mut ws, &json!({"type":"error","code":"unknown_type","message":format!("unknown message type: {ty}")})).await;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = ws.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
    Ok(())
}

fn notify_event(state: &ServerState, event: BridgeEvent) {
    if let Some(cb) = &state.on_event {
        cb(event.clone());
    }
    let _ = state.event_tx.send(event);
}

async fn send_json(ws: &mut WebSocketStream<TcpStream>, value: &Value) -> anyhow::Result<()> {
    ws.send(Message::Text(value.to_string().into())).await?;
    Ok(())
}

fn handle_resolve_uri(state: &ServerState, value: &Value) -> Value {
    let uri = value.get("uri").and_then(|x| x.as_str()).unwrap_or("");
    match resolve_uri(state, uri) {
        Ok(file) => json!({"type":"file_info","file":bridge_file_info(&file)}),
        Err((code, message)) => json!({"type":"error","code":code,"message":message}),
    }
}

async fn handle_read_chunk(state: &ServerState, value: &Value) -> Value {
    let uri = value.get("uri").and_then(|x| x.as_str()).unwrap_or("");
    let offset = value.get("offset").and_then(|x| x.as_u64()).unwrap_or(0);
    let length = value.get("length").and_then(|x| x.as_u64()).unwrap_or(65536).min(MAX_CHUNK_BYTES as u64) as usize;
    let file = match resolve_uri(state, uri) {
        Ok(f) => f,
        Err((code, message)) => return json!({"type":"error","code":code,"message":message}),
    };
    let path = PathBuf::from(&file.absolute_path);
    let mut f = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => return json!({"type":"error","code":"io_error","message":e.to_string()}),
    };
    if let Err(e) = f.seek(std::io::SeekFrom::Start(offset)).await {
        return json!({"type":"error","code":"io_error","message":e.to_string()});
    }
    let mut buf = vec![0u8; length];
    let mut read = 0usize;
    while read < length {
        match f.read(&mut buf[read..]).await {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(e) => return json!({"type":"error","code":"io_error","message":e.to_string()}),
        }
    }
    buf.truncate(read);
    let eof = offset + read as u64 >= file.size_bytes;
    json!({
        "type":"chunk",
        "offset":offset,
        "length":read,
        "eof":eof,
        "data_base64":base64::engine::general_purpose::STANDARD.encode(&buf)
    })
}

async fn handle_apply_patch(state: &ServerState, value: &Value) -> Value {
    let uri = value.get("uri").and_then(|x| x.as_str()).unwrap_or("");
    let base_hash = value.get("base_hash").and_then(|x| x.as_str()).unwrap_or("");
    let patch_b64 = value.get("patch_base64").and_then(|x| x.as_str()).unwrap_or("");
    let save_mode = value.get("save_mode").and_then(|x| x.as_str()).unwrap_or("new_version");
    let patch_mode = value.get("patch_mode").and_then(|x| x.as_str()).unwrap_or("replace");
    let new_name = value.get("new_name").and_then(|x| x.as_str());

    let file = match resolve_uri(state, uri) {
        Ok(f) => f,
        Err((code, message)) => return json!({"type":"error","code":code,"message":message}),
    };
    let patch = match base64::engine::general_purpose::STANDARD.decode(patch_b64) {
        Ok(p) => p,
        Err(e) => return json!({"type":"error","code":"bad_patch","message":e.to_string()}),
    };
    let original_path = PathBuf::from(&file.absolute_path);
    let current_hash = match blake3_file(&original_path) {
        Ok(h) => h,
        Err(e) => return json!({"type":"error","code":"io_error","message":e.to_string()}),
    };
    let expected = if base_hash.is_empty() { &file.blake3_hash } else { base_hash };
    if !constant_time_eq(current_hash.as_bytes(), expected.as_bytes()) {
        return json!({"type":"error","code":"hash_mismatch","message":"base_hash does not match current file"});
    }
    let new_bytes = if patch_mode == "append" {
        match std::fs::read(&original_path) {
            Ok(mut base) => {
                base.extend_from_slice(&patch);
                base
            }
            Err(e) => return json!({"type":"error","code":"io_error","message":e.to_string()}),
        }
    } else {
        patch
    };

    let target_path = if save_mode == "in_place" {
        original_path.clone()
    } else {
        let dir = original_path.parent().unwrap_or_else(|| Path::new("."));
        let name = match new_name {
            Some(n) if !n.is_empty() => match sanitize_file_name(n) {
                Some(n) => n,
                None => return json!({"type":"error","code":"bad_name","message":"invalid new_name"}),
            },
            _ => next_version_name(dir, &file.file_name),
        };
        let candidate = dir.join(name);
        if !path_under_roots(state, &candidate) {
            return json!({"type":"error","code":"outside_roots","message":"target path is outside mounted roots"});
        }
        candidate
    };
    if !path_under_roots(state, &target_path) {
        return json!({"type":"error","code":"outside_roots","message":"target path is outside mounted roots"});
    }
    if let Err(e) = write_atomic(&target_path, &new_bytes) {
        return json!({"type":"error","code":"io_error","message":e.to_string()});
    }
    let target_str = target_path.to_string_lossy().to_string();
    notify_event(
        state,
        BridgeEvent::FilesChanged {
            paths: vec![target_str.clone()],
        },
    );
    json!({
        "type":"patch_applied",
        "save_mode":save_mode,
        "new_path":target_str,
        "new_hash":lineagefs_core::util::blake3_hex(&new_bytes),
        "bytes":new_bytes.len(),
        "source_uri":uri
    })
}

fn resolve_uri(state: &ServerState, uri: &str) -> Result<FileNode, (&'static str, String)> {
    let Some(hash) = FileNode::hash_from_uri(uri) else {
        return Err(("bad_uri", "expected lineagefs://file/<blake3_hash>".to_string()));
    };
    let file = state
        .store
        .get_file_by_hash(hash)
        .map_err(|e| ("store_error", e.to_string()))?
        .ok_or_else(|| ("not_found", format!("no indexed file for hash {hash}")))?;
    if !path_under_roots(state, Path::new(&file.absolute_path)) {
        return Err(("outside_roots", "file is outside mounted roots".to_string()));
    }
    Ok(file)
}

fn path_under_roots(state: &ServerState, path: &Path) -> bool {
    let key = normalize_path_key(&path.to_string_lossy());
    state.roots.iter().any(|root| {
        let rk = normalize_path_key(&root.to_string_lossy());
        key == rk || key.starts_with(&format!("{rk}/"))
    })
}

fn sanitize_file_name(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }
    if name.chars().any(|c| c == ':' || c == '*' || c == '?' || c == '"' || c == '<' || c == '>' || c == '|') {
        return None;
    }
    Some(name.to_string())
}

fn next_version_name(dir: &Path, original_name: &str) -> String {
    let path = Path::new(original_name);
    let stem = file_stem(path);
    let ext = extension_lower(path);
    let mut max_v = 0u32;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let p = Path::new(&name);
            if extension_lower(p) != ext {
                continue;
            }
            let s = file_stem(p);
            if let Some(rest) = s.strip_prefix(&format!("{stem}_v")) {
                if let Ok(n) = rest.parse::<u32>() {
                    max_v = max_v.max(n);
                }
            }
        }
    }
    let next = max_v + 1;
    let candidate = if ext.is_empty() {
        format!("{stem}_v{next}")
    } else {
        format!("{stem}_v{next}.{ext}")
    };
    if dir.join(&candidate).exists() {
        format!("{stem}_v{next}_{}.{}", random_token(3), ext)
    } else {
        candidate
    }
}

fn bridge_file_info(file: &FileNode) -> Value {
    let meta = FileMeta::from(file);
    json!({
        "id": meta.id,
        "uri": meta.uri,
        "path": file.absolute_path,
        "name": meta.file_name,
        "extension": meta.extension,
        "kind": meta.kind,
        "size_bytes": meta.size_bytes,
        "modified_at_ms": meta.modified_at_ms,
        "island_id": meta.island_id,
        "version_stack_id": meta.version_stack_id,
        "hash": file.blake3_hash
    })
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Build a PdfDecomp launch URL for a file URI.
pub fn build_pdfdecomp_url(ws_url: &str, token: &str, uri: &str) -> String {
    format!(
        "pdfdecomp://open?bridge={}&token={}&uri={}",
        percent_encode(ws_url),
        percent_encode(token),
        percent_encode(uri)
    )
}

/// Client helper used by tests and external tools.
pub async fn bridge_request(
    ws_url: &str,
    token: &str,
    request: Value,
) -> anyhow::Result<Value> {
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_url).await?;
    ws.send(Message::Text(json!({"type":"auth","token":token}).to_string().into())).await?;
    let auth = ws.next().await.ok_or_else(|| anyhow::anyhow!("no auth response"))??;
    let auth: Value = serde_json::from_str(auth.to_text()?)?;
    if auth.get("type").and_then(|x| x.as_str()) != Some("auth_ok") {
        anyhow::bail!("bridge auth failed: {auth}");
    }
    ws.send(Message::Text(request.to_string().into())).await?;
    let resp = ws.next().await.ok_or_else(|| anyhow::anyhow!("no response"))??;
    let value: Value = serde_json::from_str(resp.to_text()?)?;
    let _ = ws.close(None).await;
    Ok(value)
}

/// Export a topology JSON string with stable formatting.
pub fn topology_json(topo: &TopologyExport) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(topo)?)
}

/// Convenience for tests: read a file chunk synchronously.
pub fn read_chunk_sync(path: &Path, offset: u64, length: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; length.min(MAX_CHUNK_BYTES)];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

#[allow(dead_code)]
fn _keep_types(_: FileId, _: StackId) {}
