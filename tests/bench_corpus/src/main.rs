use std::path::PathBuf;

use anyhow::Result;
use bench_corpus::{generate_corpus, run_accuracy_gate};
use clap::{Parser, Subcommand};
use lineagefs_core::util::sha256_file;

#[derive(Parser)]
#[command(name = "bench-corpus", about = "LineageFS 100k mixed corpus generator and accuracy gate")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Generate a mixed corpus (docx/xlsx/pptx/pdf/png/code/csv/...).
    Generate {
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 100_000)]
        count: usize,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        json: bool,
    },
    /// Generate a small 4-island demo corpus for the light table.
    Demo {
        #[arg(long)]
        out: PathBuf,
    },
    /// Run the single-punctuation version-stack accuracy gate.
    Accuracy {
        #[arg(long)]
        json: bool,
    },
    /// Hash every file under a root (SHA-256) for zero-intrusion verification.
    HashTree {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Generate { out, count, seed, json } => {
            let started = std::time::Instant::now();
            let total = generate_corpus(&out, count, seed, Some(&|done, projects| {
                if !json && (done == projects || done % 200 == 0) {
                    eprintln!("generated {done}/{projects} projects");
                }
            }))?;
            let report = serde_json::json!({
                "out": out.to_string_lossy(),
                "files": total,
                "requested": count,
                "seed": seed,
                "duration_ms": started.elapsed().as_millis() as u64
            });
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("generated {total} files in {} ms at {}", started.elapsed().as_millis(), out.display());
            }
        }
        Commands::Demo { out } => {
            let total = generate_corpus(&out, 120, 7, None)?;
            println!("generated demo corpus: {total} files at {}", out.display());
        }
        Commands::Accuracy { json } => {
            let report = run_accuracy_gate()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("accuracy gate: {}", serde_json::to_string(&report)?);
            }
            if report.get("accuracy").and_then(|v| v.as_f64()).unwrap_or(0.0) < 1.0 {
                std::process::exit(2);
            }
        }
        Commands::HashTree { root, out } => {
            let mut entries: Vec<(String, String)> = Vec::new();
            collect_hashes(&root, &mut entries)?;
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let json = serde_json::to_string_pretty(&entries)?;
            if let Some(out) = out {
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&out, &json)?;
                println!("hashed {} files -> {}", entries.len(), out.display());
            } else {
                println!("{json}");
            }
        }
    }
    Ok(())
}

fn collect_hashes(dir: &std::path::Path, out: &mut Vec<(String, String)>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_hashes(&path, out)?;
        } else if path.is_file() {
            let hash = sha256_file(&path)?;
            out.push((path.to_string_lossy().to_string(), hash));
        }
    }
    Ok(())
}
