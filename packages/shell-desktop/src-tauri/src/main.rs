#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use tauri::Manager;

const DEFAULT_PORT: u16 = 47820;

struct DaemonState(Mutex<Option<Child>>);

fn main() {
    tauri::Builder::default()
        .manage(DaemonState(Mutex::new(None)))
        .setup(|app| {
            let child = start_daemon(app.handle());
            *app.state::<DaemonState>().0.lock().unwrap() = child;
            let handle = app.handle().clone();
            let port = std::env::var("LINEAGEFS_PORT")
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(DEFAULT_PORT);
            std::thread::spawn(move || {
                for _ in 0..24 {
                    std::thread::sleep(Duration::from_millis(150));
                    if port_open(port) {
                        return;
                    }
                }
                if let Some(window) = handle.get_webview_window("main") {
                    let html = r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>LineageFS · daemon 未启动</title><style>
*{box-sizing:border-box}
html,body{margin:0;min-height:100%}
body{font-family:system-ui,"Microsoft YaHei",sans-serif;background:#0b0f17;color:#e5e7eb;padding:48px;line-height:1.65;overflow-wrap:anywhere}
main{max-width:900px;margin:0 auto}
h1{color:#f59e0b;font-size:30px;margin:0 0 20px;line-height:1.3}
p{margin:0 0 14px;font-size:16px}
code{font-family:ui-monospace,Consolas,monospace;background:#111827;border:1px solid #1f2937;border-radius:4px;padding:2px 6px;font-size:13px;white-space:nowrap}
code.cmd{display:block;margin-top:8px;padding:12px 14px;white-space:pre-wrap;word-break:normal;overflow-wrap:anywhere;line-height:1.55}
.foot{color:#94a3b8;margin-top:28px;font-size:13px}
</style></head><body><main><h1>LineageFS daemon 未能启动</h1>
<p>桌面壳已尝试启动本机 daemon，但 <code>127.0.0.1:__PORT__</code> 在 3.6 秒内没有响应。</p>
<p>请检查：<code>lineagefs-daemon.exe</code> 是否与桌面壳在同一目录，或设置环境变量 <code>LINEAGEFS_DAEMON_BIN</code> / <code>LINEAGEFS_ROOT</code> / <code>LINEAGEFS_DB</code>。</p>
<p>也可以在终端手动运行：<code class="cmd">lineagefs-daemon.exe serve --root demo_data --db demo.db --bind 127.0.0.1:__PORT__ --web-dist lighttable-web-dist</code></p>
<p>然后按 Ctrl+R 重试。</p>
<p class="foot">LineageFS · local-first spatial lineage file system</p></main></body></html>"#
                        .replace("__PORT__", &port.to_string());
                    let js = format!(
                        "document.open(); document.write({}); document.close();",
                        serde_json::to_string(&html).unwrap_or_else(|_| "''".to_string())
                    );
                    let _ = window.eval(&js);
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                if let Some(state) = window.try_state::<DaemonState>() {
                    if let Ok(mut guard) = state.0.lock() {
                        if let Some(mut child) = guard.take() {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running LineageFS desktop shell");
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        Duration::from_millis(180),
    )
    .is_ok()
}

fn start_daemon(app: &tauri::AppHandle) -> Option<Child> {
    let port = std::env::var("LINEAGEFS_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    if port_open(port) {
        return None;
    }

    let daemon = resolve_daemon_bin()?;
    if let Some(daemon_version) = probe_daemon_version(&daemon) {
        let desktop_version = env!("CARGO_PKG_VERSION");
        if daemon_version != desktop_version {
            eprintln!(
                "[lineagefs-desktop] version mismatch: desktop v{desktop_version} vs daemon v{daemon_version}"
            );
        }
    }
    let roots_config = resolve_roots_config(app);
    let roots = load_roots_config(&roots_config);
    let db = resolve_db_path(app);
    let web_dist = resolve_web_dist(app);
    if let Some(parent) = db.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut cmd = Command::new(&daemon);
    cmd.arg("serve");
    for root in &roots {
        cmd.arg("--root").arg(root);
    }
    cmd.arg("--roots-config").arg(&roots_config);
    if let Some(demo) = resolve_demo_root(app) {
        cmd.arg("--demo-root").arg(demo);
    }
    cmd.arg("--db")
        .arg(&db)
        .arg("--bind")
        .arg(format!("127.0.0.1:{port}"));
    if let Some(dist) = web_dist {
        cmd.arg("--web-dist").arg(dist);
    }
    cmd.env("LINEAGEFS_DESKTOP_VERSION", env!("CARGO_PKG_VERSION"));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    match cmd.spawn() {
        Ok(child) => Some(child),
        Err(err) => {
            eprintln!("[lineagefs-desktop] failed to start daemon: {err}");
            None
        }
    }
}

fn probe_daemon_version(bin: &Path) -> Option<String> {
    let output = Command::new(bin).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim()
        .strip_prefix("lineagefs-daemon ")
        .map(|v| v.trim().to_string())
}

fn resolve_daemon_bin() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("LINEAGEFS_DAEMON_BIN") {
        let path = PathBuf::from(p);
        if path.exists() {
            return Some(path);
        }
    }
    let exe_name = if cfg!(windows) {
        "lineagefs-daemon.exe"
    } else {
        "lineagefs-daemon"
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(exe_name));
            candidates.push(dir.join("bin").join(exe_name));
            candidates.push(dir.join("resources").join(exe_name));
            for ancestor in dir.ancestors().take(6) {
                candidates.push(ancestor.join("target").join("release").join(exe_name));
                candidates.push(ancestor.join("target").join("debug").join(exe_name));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(6) {
            candidates.push(ancestor.join("target").join("release").join(exe_name));
            candidates.push(ancestor.join("target").join("debug").join(exe_name));
        }
    }
    candidates.into_iter().find(|p| p.exists())
}

fn resolve_roots_config(app: &tauri::AppHandle) -> PathBuf {
    if let Ok(dir) = app.path().app_data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        return dir.join("roots.json");
    }
    PathBuf::from("lineagefs-roots.json")
}

fn load_roots_config(path: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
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
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

fn resolve_demo_root(app: &tauri::AppHandle) -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(6) {
            let demo = ancestor.join("demo_data");
            if demo.is_dir() {
                return Some(demo);
            }
        }
    }
    if let Ok(resource_dir) = app.path().resource_dir() {
        let demo = resource_dir.join("demo_data");
        if demo.is_dir() {
            return Some(demo);
        }
    }
    None
}

fn resolve_db_path(app: &tauri::AppHandle) -> PathBuf {
    if let Ok(db) = std::env::var("LINEAGEFS_DB") {
        return PathBuf::from(db);
    }
    if let Ok(dir) = app.path().app_data_dir() {
        return dir.join("lineagefs.db");
    }
    PathBuf::from("lineagefs.db")
}

fn resolve_web_dist(app: &tauri::AppHandle) -> Option<PathBuf> {
    if let Ok(dist) = std::env::var("LINEAGEFS_WEB_DIST") {
        let path = PathBuf::from(dist);
        if path.join("index.html").exists() {
            return Some(path);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(6) {
            let candidate = ancestor.join("packages").join("lighttable-web").join("dist");
            if candidate.join("index.html").exists() {
                return Some(candidate);
            }
        }
    }
    if let Ok(resource_dir) = app.path().resource_dir() {
        for candidate in [
            resource_dir.join("lighttable-web-dist"),
            resource_dir.join("dist"),
            resource_dir.join("_up_").join("_up_").join("lighttable-web").join("dist"),
        ] {
            if candidate.join("index.html").exists() {
                return Some(candidate);
            }
        }
    }
    None
}

#[allow(dead_code)]
fn _assert_path(_p: &Path) {}
