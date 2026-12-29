use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use lineagefs_core::container::{
    build_minimal_docx, build_minimal_pdf, build_minimal_pptx, build_minimal_xlsx,
};
use rayon::prelude::*;

pub const TOPICS: &[(&str, &str)] = &[
    ("quantum_optics", "quantum optics photonic lattice entanglement experiment"),
    ("protein_folding", "protein folding molecular dynamics structure prediction"),
    ("market_forecast", "market forecast revenue demand time series model"),
    ("robotics_lab", "robotics manipulation control trajectory planning"),
    ("climate_model", "climate model ocean temperature carbon flux simulation"),
    ("neural_training", "neural network training loss imagenet optimizer ablation"),
    ("genome_assembly", "genome assembly sequencing variant calling pipeline"),
    ("urban_mobility", "urban mobility traffic flow transit simulation"),
    ("battery_materials", "battery materials electrolyte cathode cycling"),
    ("astronomy_survey", "astronomy survey telescope photometry catalog"),
    ("drug_discovery", "drug discovery molecule docking binding affinity"),
    ("speech_recognition", "speech recognition acoustic model transcription"),
    ("supply_chain", "supply chain inventory logistics optimization"),
    ("renewable_grid", "renewable grid solar wind storage dispatch"),
    ("compiler_design", "compiler design intermediate representation optimization"),
    ("database_kernel", "database kernel storage engine transaction recovery"),
    ("graph_learning", "graph learning message passing node classification"),
    ("fluid_dynamics", "fluid dynamics turbulence simulation solver"),
    ("remote_sensing", "remote sensing satellite imagery segmentation"),
    ("financial_risk", "financial risk portfolio volatility stress test"),
];

pub const FILES_PER_PROJECT: usize = 30;

pub fn generate_corpus(out: &Path, count: usize, seed: u64, progress: Option<&(dyn Fn(usize, usize) + Sync)>) -> Result<usize> {
    fs::create_dir_all(out)?;
    let projects = count.div_ceil(FILES_PER_PROJECT).max(1);
    let base_now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let written = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<Result<usize>> = (0..projects)
        .into_par_iter()
        .map(|p| {
            let remaining = count.saturating_sub(written.load(std::sync::atomic::Ordering::Relaxed));
            if remaining == 0 {
                return Ok(0);
            }
            let n = remaining.min(FILES_PER_PROJECT);
            let (topic_slug, topic_text) = TOPICS[(p + seed as usize) % TOPICS.len()];
            let project_dir = out.join(format!("projects/{topic_slug}/project_{p:05}"));
            let base_ms = base_now_ms - (p as i64) * 3_600_000;
            let files = project_files(p, seed, topic_slug, topic_text, base_ms);
            let mut wrote = 0usize;
            for (rel, data, mtime_ms) in files.into_iter().take(n) {
                let path = project_dir.join(&rel);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&path, &data)?;
                if let Ok(f) = fs::File::options().write(true).open(&path) {
                    let _ = f.set_modified(UNIX_EPOCH + Duration::from_millis(mtime_ms.max(0) as u64));
                }
                wrote += 1;
                written.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let d = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if let Some(cb) = progress {
                if d == projects || d % 100 == 0 {
                    cb(d, projects);
                }
            }
            Ok(wrote)
        })
        .collect();
    let mut total = 0usize;
    for r in results {
        total += r?;
    }
    Ok(total)
}

fn project_files(
    p: usize,
    seed: u64,
    topic_slug: &str,
    topic_text: &str,
    base_ms: i64,
) -> Vec<(String, Vec<u8>, i64)> {
    let tag = format!("project-{p:05}-seed-{seed}");
    let body = format!(
        "{topic_text}. Project {tag}. This report analyses the {topic_slug} experiment, \
         the measured signal, the baseline comparison, and the reproducible pipeline. \
         All numbers are synthetic benchmark data generated locally by LineageFS."
    );
    let body_v2 = format!("{body}!");
    let body_v3 = format!("{body}?");
    let csv = make_csv(p, topic_slug);
    let png = make_png(p, topic_slug, 0);
    let png2 = make_png(p, topic_slug, 1);
    let py = format!(
        "import pandas as pd\nimport matplotlib.pyplot as plt\n\n# {tag} ({topic_slug})\n\
         df = pd.read_csv(\"data.csv\")\n\
         fig, ax = plt.subplots(figsize=(6, 4))\n\
         ax.plot(df[\"x\"], df[\"y\"], label=\"{topic_slug}\")\n\
         ax.set_title(\"{topic_slug} experiment {p}\")\n\
         plt.savefig(\"out/fig_chart.png\", dpi=160)\n\
         plt.savefig(\"out/fig_chart_v2.png\", dpi=160)\n"
    );
    let notes = format!(
        "# {topic_slug} notes\n\nProject {tag}.\n\n![chart](out/fig_chart.png)\n\n\
         See [report](report_final.pdf) and [data](data.csv).\n\n{topic_text}\n"
    );
    let readme = format!(
        "# {topic_slug} / project {p}\n\n{topic_text}\n\n- [notes](notes.md)\n- [report](report_final.pdf)\n- [analysis](analysis.py)\n"
    );
    let tex = format!(
        "\\documentclass{{article}}\n\\begin{{document}}\n\\section{{{topic_slug}}}\n\
         {topic_text}. Project {tag}.\n\\includegraphics[width=0.8\\linewidth]{{out/fig_chart.png}}\n\
         \\bibliography{{refs}}\n\\end{{document}}\n"
    );
    let html = format!(
        "<!doctype html><html><head><title>{topic_slug} {p}</title><link rel=\"stylesheet\" href=\"style.css\"></head>\
         <body><h1>{topic_slug}</h1><img src=\"out/fig_chart.png\" alt=\"chart\"><script src=\"app.js\"></script></body></html>"
    );
    let js = format!("// {tag}\nconst topic = \"{topic_slug}\";\nconsole.log(topic, {p});\n");
    let ts = format!(
        "// {tag}\nexport interface Experiment {{ id: number; topic: string; }}\n\
         export const experiment: Experiment = {{ id: {p}, topic: \"{topic_slug}\" }};\n\
         export function summarize(e: Experiment): string {{ return `${{e.topic}}-${{e.id}}`; }}\n"
    );
    let rs = format!(
        "// {tag}\npub struct Experiment {{ pub id: usize, pub topic: &'static str }}\n\
         pub fn describe(e: &Experiment) -> String {{ format!(\"{{}}-{{}}\", e.topic, e.id) }}\n"
    );
    let css = format!("body {{ font-family: system-ui; background: #0b0f17; color: #e5e7eb; }} h1 {{ color: #f59e0b; }} /* {tag} */\n");
    let config = format!(
        "{{\"project\": {p}, \"seed\": {seed}, \"topic\": \"{topic_slug}\", \"keywords\": \"{topic_text}\", \"version\": 2}}\n"
    );
    let data_json = format!(
        "{{\"project\": {p}, \"topic\": \"{topic_slug}\", \"series\": [{}]}}\n",
        (0..12).map(|i| format!("{{\"x\": {i}, \"y\": {}}}", (p * 7 + i * 13) % 97)).collect::<Vec<_>>().join(",")
    );
    let log = format!(
        "[info] {tag} start {topic_slug}\n[info] loaded data.csv rows=20\n[info] rendered out/fig_chart.png\n[info] done\n"
    );
    let todo = format!("# TODO {topic_slug}\n\n- [x] collect data\n- [x] render chart\n- [ ] write {topic_slug} paper\n");
    let draft1 = format!("# Draft {p}\n\n{topic_text}\n\nFirst draft for project {tag}.\n");
    let draft2 = format!("# Draft {p}\n\n{topic_text}\n\nSecond draft for project {tag}.\n");
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"320\" height=\"200\" viewBox=\"0 0 320 200\">\
         <rect width=\"320\" height=\"200\" fill=\"#111827\"/>\
         <polyline fill=\"none\" stroke=\"#06b6d4\" stroke-width=\"3\" points=\"{}\"/>\
         <text x=\"16\" y=\"24\" fill=\"#f59e0b\" font-size=\"14\">{topic_slug} {p}</text></svg>",
        (0..12).map(|i| format!("{},{}", 16 + i * 24, 170 - ((p * 7 + i * 13) % 97))).collect::<Vec<_>>().join(" ")
    );
    let xlsx1 = build_minimal_xlsx(&[
        vec!["item".into(), "value".into(), "topic".into()],
        vec!["alpha".into(), format!("{}", 40 + p % 50), topic_slug.into()],
        vec!["beta".into(), format!("{}", 60 + p % 40), topic_slug.into()],
    ]);
    let xlsx2 = build_minimal_xlsx(&[
        vec!["item".into(), "value".into(), "topic".into()],
        vec!["alpha".into(), format!("{}", 41 + p % 50), topic_slug.into()],
        vec!["beta".into(), format!("{}", 60 + p % 40), topic_slug.into()],
    ]);
    let metrics1 = build_minimal_xlsx(&[
        vec!["metric".into(), "score".into()],
        vec!["accuracy".into(), format!("{}.{}", 80 + p % 15, p % 10)],
        vec!["latency_ms".into(), format!("{}", 12 + p % 20)],
    ]);
    let metrics2 = build_minimal_xlsx(&[
        vec!["metric".into(), "score".into()],
        vec!["accuracy".into(), format!("{}.{}", 81 + p % 15, p % 10)],
        vec!["latency_ms".into(), format!("{}", 12 + p % 20)],
    ]);
    let docx1 = build_minimal_docx(&body);
    let docx2 = build_minimal_docx(&body_v2);
    let summary1 = build_minimal_docx(&format!("Summary for {tag}. {topic_text}"));
    let summary2 = build_minimal_docx(&format!("Summary for {tag}. {topic_text}!"));
    let pdf1 = build_minimal_pdf(&body);
    let pdf2 = build_minimal_pdf(&body_v2);
    let pdf3 = build_minimal_pdf(&body_v3);
    let pptx = build_minimal_pptx(&format!("{topic_slug} — project {p}\n{topic_text}"));

    vec![
        ("analysis.py".into(), py.into_bytes(), base_ms),
        ("data.csv".into(), csv.into_bytes(), base_ms + 10_000),
        ("out/fig_chart.png".into(), png.clone(), base_ms + 30_000),
        ("out/fig_chart_v2.png".into(), png2, base_ms + 40_000),
        ("report_v1.docx".into(), docx1, base_ms + 60_000),
        ("report_v2.docx".into(), docx2, base_ms + 120_000),
        ("report_final.pdf".into(), pdf1, base_ms + 180_000),
        ("report_final_v2.pdf".into(), pdf2, base_ms + 240_000),
        ("budget_v1.xlsx".into(), xlsx1, base_ms + 300_000),
        ("budget_v2.xlsx".into(), xlsx2, base_ms + 360_000),
        ("slides.pptx".into(), pptx, base_ms + 420_000),
        ("notes.md".into(), notes.into_bytes(), base_ms + 480_000),
        ("README.md".into(), readme.into_bytes(), base_ms + 540_000),
        ("paper.tex".into(), tex.into_bytes(), base_ms + 600_000),
        ("config.json".into(), config.into_bytes(), base_ms + 660_000),
        ("script_01.ts".into(), ts.into_bytes(), base_ms + 720_000),
        ("module_01.rs".into(), rs.into_bytes(), base_ms + 780_000),
        ("index.html".into(), html.into_bytes(), base_ms + 840_000),
        ("app.js".into(), js.into_bytes(), base_ms + 900_000),
        ("style.css".into(), css.into_bytes(), base_ms + 960_000),
        ("data.json".into(), data_json.into_bytes(), base_ms + 1_020_000),
        ("log.txt".into(), log.into_bytes(), base_ms + 1_080_000),
        ("todo.md".into(), todo.into_bytes(), base_ms + 1_140_000),
        ("draft_v1.md".into(), draft1.into_bytes(), base_ms + 1_200_000),
        ("draft_v2.md".into(), draft2.into_bytes(), base_ms + 1_260_000),
        ("summary_v1.docx".into(), summary1, base_ms + 1_320_000),
        ("summary_v2.docx".into(), summary2, base_ms + 1_380_000),
        ("metrics_v1.xlsx".into(), metrics1, base_ms + 1_440_000),
        ("metrics_v2.xlsx".into(), metrics2, base_ms + 1_500_000),
        ("figure_01.svg".into(), svg.into_bytes(), base_ms + 1_560_000),
        ("photo_01.png".into(), png, base_ms + 1_620_000),
        ("report_extra.pdf".into(), pdf3, base_ms + 1_680_000),
    ]
}

fn make_csv(p: usize, topic: &str) -> String {
    let mut s = String::from("x,y,label\n");
    for i in 0..20 {
        s.push_str(&format!("{i},{},{topic}_{p}\n", (p * 7 + i * 13) % 97));
    }
    s
}

fn make_png(p: usize, topic: &str, variant: u32) -> Vec<u8> {
    let w = 64u32;
    let h = 64u32;
    let mut img = RgbaImage::new(w, h);
    let hue = ((p as u32 * 37 + variant * 91) % 360) as f32;
    let (r, g, b) = hsv_to_rgb(hue, 0.65, 0.85);
    for y in 0..h {
        for x in 0..w {
            let wave = (((x + variant * 7) as f32 * 0.18 + (y as f32) * 0.11).sin() * 0.5 + 0.5) as u8;
            let base = 20 + wave / 3;
            let px = if x < 6 || y < 6 {
                [r, g, b, 255]
            } else if (x as usize + y as usize + p) % 17 == 0 {
                [245, 158, 11, 255]
            } else {
                [base, base + 6, base + 16, 255]
            };
            img.put_pixel(x, y, image::Rgba(px));
        }
    }
    let mut out = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter);
    encoder
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .unwrap();
    let _ = topic;
    out
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

/// Accuracy gate: single-punctuation edits in docx/xlsx/pdf must fold into one stack.
pub fn run_accuracy_gate() -> Result<serde_json::Value> {
    use lineagefs_core::analyzer::analyze_file;
    use lineagefs_core::lineage::infer_version_stacks;
    use lineagefs_core::model::{FileFeatures, FileId, FileNode};
    use std::collections::HashMap;

    let dir = tempfile::tempdir()?;
    let base = "Quarterly revenue report for the optical light table project. ".repeat(60);
    let edited = format!("{base}!");
    let mut files: Vec<FileNode> = Vec::new();
    let mut features: HashMap<FileId, FileFeatures> = HashMap::new();
    let mut id = 1u64;
    let mut add = |name: &str, bytes: Vec<u8>, mtime: i64, files: &mut Vec<FileNode>, features: &mut HashMap<FileId, FileFeatures>, id: &mut u64| -> Result<()> {
        let path = dir.path().join(name);
        fs::write(&path, bytes)?;
        let analysis = analyze_file(&path)?;
        let node = analysis.clone().into_node(*id, 0, 0.0, 0.0);
        let mut feat = analysis.into_features(*id);
        feat.file_id = *id;
        let mut node = node;
        node.modified_at_ms = mtime;
        features.insert(*id, feat);
        files.push(node);
        *id += 1;
        Ok(())
    };
    // Same-stem version pairs.
    add("report_v1.docx", build_minimal_docx(&base), 1000, &mut files, &mut features, &mut id)?;
    add("report_v2.docx", build_minimal_docx(&edited), 2000, &mut files, &mut features, &mut id)?;
    add("budget_v1.xlsx", build_minimal_xlsx(&[vec!["item".into(), "value".into()], vec!["alpha".into(), "42".into()]]), 1000, &mut files, &mut features, &mut id)?;
    add("budget_v2.xlsx", build_minimal_xlsx(&[vec!["item".into(), "value".into()], vec!["alpha".into(), "43".into()]]), 2000, &mut files, &mut features, &mut id)?;
    add("paper_v1.pdf", build_minimal_pdf(&base), 1000, &mut files, &mut features, &mut id)?;
    add("paper_v2.pdf", build_minimal_pdf(&edited), 2000, &mut files, &mut features, &mut id)?;
    // Renamed single-punctuation pairs (content/MinHash path).
    add("renamed_alpha.docx", build_minimal_docx(&format!("{base} renamed alpha")), 3000, &mut files, &mut features, &mut id)?;
    add("renamed_beta.docx", build_minimal_docx(&format!("{base} renamed alpha!")), 4000, &mut files, &mut features, &mut id)?;
    add("renamed_gamma.pdf", build_minimal_pdf(&format!("{base} renamed gamma")), 3000, &mut files, &mut features, &mut id)?;
    add("renamed_delta.pdf", build_minimal_pdf(&format!("{base} renamed gamma!")), 4000, &mut files, &mut features, &mut id)?;

    let (stacks, assignments, _edges) = infer_version_stacks(&files, &features, 1, 1);
    let pair_in_same_stack = |a: u64, b: u64| -> bool {
        assignments.get(&a).is_some() && assignments.get(&a) == assignments.get(&b)
    };
    let docx = pair_in_same_stack(1, 2);
    let xlsx = pair_in_same_stack(3, 4);
    let pdf = pair_in_same_stack(5, 6);
    let renamed_docx = pair_in_same_stack(7, 8);
    let renamed_pdf = pair_in_same_stack(9, 10);
    let total = 5;
    let passed = [docx, xlsx, pdf, renamed_docx, renamed_pdf].iter().filter(|x| **x).count();
    Ok(serde_json::json!({
        "docx_same_stem": docx,
        "xlsx_same_stem": xlsx,
        "pdf_same_stem": pdf,
        "docx_renamed": renamed_docx,
        "pdf_renamed": renamed_pdf,
        "stacks": stacks.len(),
        "passed": passed,
        "total": total,
        "accuracy": passed as f64 / total as f64
    }))
}

pub fn demo_dir(out: &Path) -> PathBuf {
    out.to_path_buf()
}
