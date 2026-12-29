use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use crossbeam_channel::unbounded;
use lineagefs_bridge::{start_bridge, BridgeConfig};
use lineagefs_core::layout::LayoutConfig;
use lineagefs_core::util::random_token;
use lineagefs_daemon::engine::{diff_scan_paths, GraphEngine};
use lineagefs_daemon::scanner::scan_roots;
use lineagefs_daemon::server::{
    make_ws_token, serve, spawn_indexer, AppState, BridgeInfo, IndexCommand,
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
    #[arg(long = "root", required = true)]
    roots: Vec<PathBuf>,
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

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Scan(args) => run_scan(args),
        Commands::Serve(args) => run_serve(args).await,
        Commands::Export(args) => run_export(args),
        Commands::Archive(args) => run_archive(args),
        Commands::Restore(args) => run_restore(args),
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

async fn run_serve(args: ServeArgs) -> Result<()> {
    let cfg = LayoutConfig::default();
    let roots = canonical_roots(&args.roots);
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
            }
        }
        (engine, None)
    };
    let engine = Arc::new(RwLock::new(engine));

    let mut watcher = if args.no_watch {
        None
    } else {
        Some(PrunedWatcher::start(&roots, watch_tx.clone())?)
    };
    let watch_suppress = Arc::new(parking_lot::Mutex::new(std::collections::HashMap::new()));
    let indexer = spawn_indexer(
        engine.clone(),
        store.clone(),
        roots.clone(),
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
        roots: roots.clone(),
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
    if let Some(w) = watcher.as_mut() {
        w.stop();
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
