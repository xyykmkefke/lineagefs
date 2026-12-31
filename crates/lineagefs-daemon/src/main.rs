use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use crossbeam_channel::unbounded;
use lineagefs_bridge::{start_bridge, BridgeConfig};
use lineagefs_core::layout::LayoutConfig;
use lineagefs_core::model::ArchiveBackup;
use lineagefs_core::util::random_token;
use lineagefs_daemon::archive_bundle::{export_archive_bundle, restore_archive_bundle, verify_archive_bundle};
use lineagefs_daemon::engine::{diff_scan_paths, GraphEngine};
use lineagefs_daemon::scanner::scan_roots;
use lineagefs_daemon::server::{
    load_roots_config, make_ws_token, serve, spawn_indexer, AppState, BridgeInfo, IndexCommand,
};
use lineagefs_daemon::watcher::{PrunedWatcher, WatchBatch};
use lineagefs_store::Store;
use parking_lot::RwLock;
use tokio::sync::broadcast;

#[derive(Parser)]
#[command(name = "lineagefs-daemon", version, about = "LineageFS local lineage indexer and optical light table daemon")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Full cold scan of mounted roots into the SQLite WAL graph store.
    Scan(ScanArgs),
    /// Run initial scan/diff, watch roots, serve HTTP + WebSocket + bridge.
    Serve(ServeArgs),
    /// Export topology JSON for the whole graph or one island.
    Export(ExportArgs),
    /// Archive old versions of a version stack into .lineage_archive.
    Archive(ArchiveArgs),
    /// Restore a previously archived transaction.
    Restore(RestoreArgs),
    /// Diagnose DB integrity, roots, archive audit and web dist.
    Doctor(DoctorArgs),
    /// Checkpoint WAL and VACUUM the SQLite store.
    Compact(CompactArgs),
    /// Print archive audit JSON.
    Audit(AuditArgs),
}

#[derive(Parser)]
struct ScanArgs {
    #[arg(long = "root", required = true)]
    roots: Vec<PathBuf>,
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
struct ServeArgs {
    #[arg(long = "root")]
    roots: Vec<PathBuf>,
    #[arg(long)]
    roots_config: Option<PathBuf>,
    #[arg(long)]
    demo_root: Option<PathBuf>,
    #[arg(long)]
    db: PathBuf,
    #[arg(long, default_value = "127.0.0.1:47820")]
    bind: String,
    #[arg(long)]
    web_dist: Option<PathBuf>,
    #[arg(long)]
    no_watch: bool,
    /// Serve the existing DB as-is without diffing the roots on startup.
    #[arg(long)]
    no_diff: bool,
    #[arg(long)]
    token: Option<String>,
    #[arg(long)]
    rescan: bool,
}

#[derive(Parser)]
struct ExportArgs {
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    island: Option<u64>,
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Parser)]
struct ArchiveArgs {
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    stack: u64,
}

#[derive(Parser)]
struct RestoreArgs {
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    transaction: u64,
}

#[derive(Parser)]
struct DoctorArgs {
    #[arg(long = "root")]
    roots: Vec<PathBuf>,
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    web_dist: Option<PathBuf>,
    #[arg(long)]
    json: bool,
    /// Run conservative archive self-heal (dry-run unless --apply is also set).
    #[arg(long)]
    fix: bool,
    /// Apply the archive self-heal actions; requires --fix (or implies it).
    #[arg(long)]
    apply: bool,
}

#[derive(Parser)]
struct CompactArgs {
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
struct AuditArgs {
    #[arg(long)]
    db: PathBuf,
    /// Verify an exported archive backup JSON against the DB and filesystem.
    #[arg(long)]
    verify_backup: Option<PathBuf>,
    /// Dry-run importing missing archive transactions from a backup JSON (use --apply to write).
    #[arg(long)]
    restore_backup: Option<PathBuf>,
    /// With --restore-backup: actually insert missing transaction metadata.
    #[arg(long)]
    apply: bool,
    /// Root directory used for archive bundle export/restore path resolution.
    #[arg(long)]
    root: Option<PathBuf>,
    /// Export a full archive bundle zip (manifest + transactions + archived files) to this path.
    #[arg(long)]
    export_bundle: Option<PathBuf>,
    /// Verify a full archive bundle zip (hashes, manifest, entries).
    #[arg(long)]
    verify_bundle: Option<PathBuf>,
    /// Dry-run restoring a full archive bundle zip (files + missing metadata); use --apply to write.
    #[arg(long)]
    restore_bundle: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Scan(args) => run_scan(args),
        Commands::Serve(args) => run_serve(args).await,
        Commands::Export(args) => run_export(args),
        Commands::Archive(args) => run_archive(args),
        Commands::Restore(args) => run_restore(args),
        Commands::Doctor(args) => run_doctor(args),
        Commands::Compact(args) => run_compact(args),
        Commands::Audit(args) => run_audit(args),
    }
}

fn canonical_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    roots
        .iter()
        .map(|r| PathBuf::from(lineagefs_core::canonical_display_path(r)))
        .collect()
}

fn run_scan(args: ScanArgs) -> Result<()> {
    let store = Store::open(&args.db)?;
    let roots = canonical_roots(&args.roots);
    let outcome = scan_roots(&roots, &store, LayoutConfig::default(), None)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&outcome.stats)?);
    } else {
        println!(
            "indexed {} files into {} islands, {} version stacks, {} lineage edges in {} ms ({} bytes, {} errors)",
            outcome.stats.files,
            outcome.stats.islands,
            outcome.stats.stacks,
            outcome.stats.edges,
            outcome.stats.duration_ms,
            outcome.stats.bytes_read,
            outcome.stats.errors
        );
    }
    Ok(())
}

fn discover_demo_root(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("demo_data");
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().take(5) {
            let p = anc.join("demo_data");
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

async fn run_serve(args: ServeArgs) -> Result<()> {
    let cfg = LayoutConfig::default();
    let roots = if !args.roots.is_empty() {
        canonical_roots(&args.roots)
    } else if let Some(cfg_path) = &args.roots_config {
        canonical_roots(&load_roots_config(cfg_path))
    } else {
        Vec::new()
    };
    let demo_root = discover_demo_root(args.demo_root.clone());
    let store = Arc::new(Store::open(&args.db)?);
    let (cmd_tx, cmd_rx) = unbounded::<IndexCommand>();
    let (watch_tx, watch_rx) = unbounded::<WatchBatch>();
    let (events, _) = broadcast::channel::<String>(2048);

    let bridge_cmd_tx = cmd_tx.clone();
    let bridge_cfg = BridgeConfig {
        bind: "127.0.0.1:0".parse()?,
        token: random_token(32),
        roots: roots.clone(),
        store: store.clone(),
        on_event: Some(Arc::new(move |ev| {
            let _ = bridge_cmd_tx.send(IndexCommand::BridgeEvent(ev));
        })),
    };
    let mut bridge = start_bridge(bridge_cfg).await?;
    let bridge_info = BridgeInfo {
        ws_url: bridge.ws_url(),
        token: bridge.token.clone(),
    };
    let bridge_events = Some(bridge.event_tx.clone());

    let existing_files = store.stats()?.files;
    let (engine, scan_stats) = if existing_files == 0 || args.rescan {
        let outcome = scan_roots(&roots, &store, cfg, None)?;
        let stats = outcome.stats.clone();
        let engine = GraphEngine::from_parts(
            outcome.files,
            outcome.features,
            outcome.stacks,
            outcome.edges,
            outcome.islands,
            cfg,
        );
        (engine, Some(stats))
    } else {
        let mut engine = GraphEngine::load_from_store(&store, cfg)?;
        if !args.no_diff {
            let paths = diff_scan_paths(&roots, &engine);
            if !paths.is_empty() {
                engine.apply_changes(&store, &paths)?;
                match store.maybe_compact() {
                    Ok(Some(report)) => eprintln!(
                        "[store] auto compact {} -> {} bytes (saved {} bytes)",
                        report.db_bytes_before, report.db_bytes_after, report.saved_bytes
                    ),
                    Ok(None) => {}
                    Err(e) => eprintln!("[store] auto compact skipped: {e}"),
                }
            }
        }
        (engine, None)
    };
    let engine = Arc::new(RwLock::new(engine));

    let watcher = if args.no_watch {
        None
    } else {
        Some(Arc::new(parking_lot::Mutex::new(Some(PrunedWatcher::start(
            &roots,
            watch_tx.clone(),
        )?))))
    };
    let roots_shared = Arc::new(RwLock::new(roots.clone()));
    let watch_suppress = Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new()));
    let indexer = spawn_indexer(
        engine.clone(),
        store.clone(),
        roots_shared.clone(),
        watch_rx,
        cmd_rx,
        events.clone(),
        bridge_events,
        watch_suppress.clone(),
    );

    let web_dist = args.web_dist.or_else(|| {
        let default = PathBuf::from("packages/lighttable-web/dist");
        if default.exists() {
            Some(default)
        } else {
            None
        }
    });
    let ws_token = args.token.unwrap_or_else(make_ws_token);
    let state = Arc::new(AppState {
        store: store.clone(),
        engine: engine.clone(),
        roots: roots_shared,
        roots_config: args.roots_config.clone(),
        demo_root,
        watcher: watcher.clone(),
        ws_token: ws_token.clone(),
        bridge: Arc::new(RwLock::new(Some(bridge_info.clone()))),
        events: events.clone(),
        cmd_tx: cmd_tx.clone(),
        scan_stats: Arc::new(RwLock::new(scan_stats)),
        started_at_ms: lineagefs_core::now_ms(),
        web_dist,
        thumb_cache: parking_lot::Mutex::new(std::collections::HashMap::new()),
        atlas_cache: parking_lot::Mutex::new(None),
        watch_suppress,
    });

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    let addr = listener.local_addr()?;
    let ready = serde_json::json!({
        "event": "ready",
        "http": format!("http://{addr}"),
        "ws": format!("ws://{addr}/ws?token={ws_token}"),
        "bridge": bridge_info,
        "files": engine.read().files.len(),
        "islands": engine.read().islands.len(),
        "stacks": engine.read().stacks.len(),
        "edges": engine.read().edges.len()
    });
    println!("{ready}");
    let _ = std::io::stdout().flush();

    let result = serve(listener, state, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await;

    let _ = cmd_tx.send(IndexCommand::Shutdown);
    if let Some(w) = watcher {
        if let Some(mut watcher) = w.lock().take() {
            watcher.stop();
        }
    }
    bridge.shutdown();
    let _ = indexer.join();
    result
}

fn run_export(args: ExportArgs) -> Result<()> {
    let store = Store::open(&args.db)?;
    let topo = store.export_topology(args.island)?;
    let json = serde_json::to_string_pretty(&topo)?;
    if let Some(out) = args.out {
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out, &json)?;
        println!("exported {} nodes, {} edges to {}", topo.nodes.len(), topo.edges.len(), out.display());
    } else {
        println!("{json}");
    }
    Ok(())
}

fn run_archive(args: ArchiveArgs) -> Result<()> {
    let store = Store::open(&args.db)?;
    let tx = store.archive_old_versions(args.stack)?;
    println!("{}", serde_json::to_string_pretty(&tx)?);
    Ok(())
}

fn run_restore(args: RestoreArgs) -> Result<()> {
    let store = Store::open(&args.db)?;
    let tx = store.restore_archive(args.transaction)?;
    println!("{}", serde_json::to_string_pretty(&tx)?);
    Ok(())
}

fn run_compact(args: CompactArgs) -> Result<()> {
    let store = Store::open(&args.db)?;
    let report = store.compact()?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "compacted {}: {} -> {} bytes (saved {} bytes)",
            args.db.display(),
            report.db_bytes_before,
            report.db_bytes_after,
            report.saved_bytes
        );
    }
    Ok(())
}

fn run_audit(args: AuditArgs) -> Result<()> {
    let store = Store::open(&args.db)?;
    if let Some(out) = args.export_bundle.as_ref() {
        let root = args.root.as_ref().ok_or_else(|| anyhow::anyhow!("--export-bundle requires --root"))?;
        let manifest = export_archive_bundle(&store, root, out)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "format": manifest.format,
                "files": manifest.files.len(),
                "transactions": manifest.backup.transactions.len(),
                "out": out.display().to_string(),
                "audit": manifest.audit
            }))?
        );
        return Ok(());
    }
    if let Some(bundle) = args.verify_bundle.as_ref() {
        let report = verify_archive_bundle(bundle)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report.ok {
            anyhow::bail!("archive bundle verification failed with {} issue(s)", report.issues.len());
        }
        return Ok(());
    }
    if let Some(bundle) = args.restore_bundle.as_ref() {
        let root = args.root.as_ref().ok_or_else(|| anyhow::anyhow!("--restore-bundle requires --root"))?;
        let report = restore_archive_bundle(&store, root, bundle, args.apply)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report.ok {
            anyhow::bail!("archive bundle restore failed");
        }
        return Ok(());
    }
    if let Some(path) = args.verify_backup.as_ref().or(args.restore_backup.as_ref()) {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("failed to read archive backup {}: {e}", path.display()))?;
        let backup: ArchiveBackup = serde_json::from_str(&raw)
            .map_err(|e| anyhow::anyhow!("invalid archive backup JSON {}: {e}", path.display()))?;
        let apply = args.restore_backup.is_some() && args.apply;
        let report = store.sync_archive_backup(&backup, apply)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report.ok {
            anyhow::bail!("archive backup verification failed with {} issue(s)", report.issues.len());
        }
        return Ok(());
    }
    let audit = store.audit_archive()?;
    println!("{}", serde_json::to_string_pretty(&audit)?);
    Ok(())
}

fn run_doctor(args: DoctorArgs) -> Result<()> {
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let db_exists = args.db.exists();
    let mut db_bytes = std::fs::metadata(&args.db).map(|m| m.len()).unwrap_or(0);
    let mut journal_mode = String::new();
    let mut integrity: Vec<String> = Vec::new();
    let mut stats = serde_json::Value::Null;
    let mut archive = serde_json::Value::Null;
    let mut repair = serde_json::Value::Null;
    let mut repair_actions: Vec<(String, String, Option<String>)> = Vec::new();
    if !db_exists {
        errors.push(format!("database not found: {}", args.db.display()));
    } else {
        let store = Store::open(&args.db)?;
        journal_mode = store.journal_mode().unwrap_or_default();
        integrity = store.integrity_check()?;
        if integrity != vec!["ok".to_string()] {
            errors.push(format!("sqlite integrity_check failed: {}", integrity.join("; ")));
        }
        let store_stats = store.stats()?;
        db_bytes = store_stats.db_bytes;
        stats = serde_json::to_value(&store_stats)?;
        let mut audit = store.audit_archive()?;
        if args.fix || args.apply {
            let report = store.repair_archive(!args.apply)?;
            if !report.ok {
                warnings.push(format!("archive repair has {} unfixable issue(s)", report.unfixable.len()));
            }
            repair_actions = report
                .actions
                .iter()
                .map(|a| (a.kind.clone(), a.path.clone(), a.target_path.clone()))
                .collect();
            repair = serde_json::to_value(&report)?;
            if args.apply {
                audit = store.audit_archive()?;
            }
        }
        if !audit.ok {
            warnings.push(format!("archive audit found {} issue(s)", audit.issues.len()));
        }
        archive = serde_json::to_value(&audit)?;
    }

    let mut roots_report = Vec::new();
    for root in &args.roots {
        let exists = root.exists();
        let readable = exists && std::fs::read_dir(root).is_ok();
        let path = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !exists {
            errors.push(format!("mounted root not found: {}", root.display()));
        } else if !readable {
            errors.push(format!("mounted root not readable: {}", root.display()));
        }
        roots_report.push(serde_json::json!({
            "path": path.to_string_lossy(),
            "exists": exists,
            "readable": readable,
        }));
    }

    let web_dist = args.web_dist.clone().or_else(|| {
        let default = PathBuf::from("packages/lighttable-web/dist");
        if default.exists() {
            Some(default)
        } else {
            None
        }
    });
    let web_report = match &web_dist {
        Some(path) => {
            let exists = path.exists();
            let index = path.join("index.html").exists();
            if !exists || !index {
                warnings.push(format!("web dist incomplete: {}", path.display()));
            }
            serde_json::json!({
                "path": path.to_string_lossy(),
                "exists": exists,
                "index": index,
            })
        }
        None => {
            warnings.push("web dist not found; UI will not be served".into());
            serde_json::Value::Null
        }
    };

    let report = serde_json::json!({
        "ok": errors.is_empty(),
        "version": env!("CARGO_PKG_VERSION"),
        "db": {
            "path": args.db.to_string_lossy(),
            "exists": db_exists,
            "bytes": db_bytes,
            "journal_mode": journal_mode,
            "integrity": integrity,
        },
        "stats": stats,
        "archive": archive,
        "repair": repair,
        "roots": roots_report,
        "web_dist": web_report,
        "warnings": warnings,
        "errors": errors,
    });
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "LineageFS doctor {}: {}",
            env!("CARGO_PKG_VERSION"),
            if errors.is_empty() { "OK" } else { "FAILED" }
        );
        println!("db: {} ({} bytes, journal={})", args.db.display(), db_bytes, journal_mode);
        if !integrity.is_empty() {
            println!("integrity: {}", integrity.join("; "));
        }
        if let Some(stats) = report.get("stats").filter(|v| !v.is_null()) {
            println!("stats: {stats}");
        }
        if let Some(archive) = report.get("archive").filter(|v| !v.is_null()) {
            println!("archive: {archive}");
        }
        if let Some(repair) = report.get("repair").filter(|v| !v.is_null()) {
            println!("repair: {repair}");
            for (kind, path, target) in &repair_actions {
                match target {
                    Some(target) => println!("  {kind}: {path} -> {target}"),
                    None => println!("  {kind}: {path}"),
                }
            }
        }
        for warning in &warnings {
            println!("WARN: {warning}");
        }
        for error in &errors {
            eprintln!("ERROR: {error}");
        }
    }
    if !errors.is_empty() {
        anyhow::bail!("doctor found {} error(s)", errors.len());
    }
    Ok(())
}
