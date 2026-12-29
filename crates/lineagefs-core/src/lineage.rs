use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use rayon::prelude::*;
use regex::Regex;

use crate::chunking::{
    content_overlap, minhash_lsh_keys, minhash_similarity, normalize_stem, stem_similarity,
};
use crate::embedding::{cosine_similarity, extract_keywords};
use crate::model::{
    ClusterIsland, FileFeatures, FileId, FileNode, LineageEdge, RelationType, StackId, VersionStack,
};
use crate::util::{
    extension_lower, file_stem, is_reference_source_extension, normalize_path_key, path_components_keywords,
};

fn parent_dir_key(file: &FileNode) -> String {
    let p = file.absolute_path.replace('\\', "/");
    normalize_path_key(p.rsplit_once('/').map(|(d, _)| d).unwrap_or(""))
}

fn project_root_key(file: &FileNode) -> String {
    let p = file.absolute_path.replace('\\', "/");
    let parts: Vec<&str> = p.split('/').collect();
    if let Some(idx) = parts.iter().position(|s| s.starts_with("project_")) {
        return normalize_path_key(&parts[..=idx].join("/"));
    }
    let parent = parts[..parts.len().saturating_sub(1)].join("/");
    let parent_name = parent.rsplit('/').next().unwrap_or("");
    if matches!(parent_name, "out" | "output" | "outputs" | "figures" | "charts" | "plots" | "dist" | "build") {
        let grand = parent.rsplit_once('/').map(|(g, _)| g).unwrap_or("");
        return normalize_path_key(grand);
    }
    normalize_path_key(&parent)
}

pub const VERSION_STEM_THRESHOLD: f32 = 0.85;
pub const VERSION_CONTENT_THRESHOLD: f32 = 0.60;
pub const TEMPORAL_WINDOW_MS: i64 = 15 * 60 * 1000;
pub const SEMANTIC_THRESHOLD: f32 = 0.72;

/// Semantic gravity is extracted from documents, not template code.
pub fn is_semantic_document(kind: crate::model::FileKind) -> bool {
    use crate::model::FileKind;
    matches!(
        kind,
        FileKind::Document
            | FileKind::Presentation
            | FileKind::Pdf
            | FileKind::Text
            | FileKind::Ebook
    )
}

#[derive(Debug, Clone, Default)]
pub struct InferenceResult {
    pub stacks: Vec<VersionStack>,
    pub stack_assignments: HashMap<FileId, StackId>,
    pub edges: Vec<LineageEdge>,
}

struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }
    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            let p = self.parent[x];
            self.parent[x] = self.find(p);
        }
        self.parent[x]
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        if self.rank[ra] < self.rank[rb] {
            self.parent[ra] = rb;
        } else if self.rank[ra] > self.rank[rb] {
            self.parent[rb] = ra;
        } else {
            self.parent[rb] = ra;
            self.rank[ra] += 1;
        }
    }
}

/// Rule 1: fold v1..vN into VersionStacks by stem similarity or unpacked
/// FastCDC chunk overlap (> 60%), with MinHash fallback for tiny documents.
pub fn infer_version_stacks(
    files: &[FileNode],
    features: &HashMap<FileId, FileFeatures>,
    start_stack_id: StackId,
    start_edge_id: u64,
) -> (Vec<VersionStack>, HashMap<FileId, StackId>, Vec<LineageEdge>) {
    let n = files.len();
    if n == 0 {
        return (Vec::new(), HashMap::new(), Vec::new());
    }
    let id_to_idx: HashMap<FileId, usize> = files.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let dir_keys: Vec<String> = files.iter().map(parent_dir_key).collect();
    let ext_keys: Vec<String> = files.iter().map(|f| f.extension.to_ascii_lowercase()).collect();
    let stem_keys: Vec<String> = files
        .iter()
        .map(|f| normalize_stem(&file_stem(std::path::Path::new(&f.file_name))))
        .collect();
    let mut uf = UnionFind::new(n);

    // 1) Stem groups: same extension + normalized stem + same parent directory.
    // The directory guard prevents unrelated projects' template files
    // (analysis.py, README.md, ...) from folding into one global stack.
    let mut stem_groups: HashMap<(String, String, String), Vec<usize>> = HashMap::new();
    for i in 0..n {
        stem_groups
            .entry((ext_keys[i].clone(), stem_keys[i].clone(), dir_keys[i].clone()))
            .or_default()
            .push(i);
    }
    for group in stem_groups.values() {
        if group.len() > 1 {
            let first = group[0];
            for &idx in &group[1..] {
                uf.union(first, idx);
            }
        }
    }

    // 2) Content overlap via chunk inverted index.
    let mut chunk_index: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let mut seen: HashSet<u64> = HashSet::new();
        for h in &f.cdc_chunk_hashes {
            if seen.insert(*h) {
                chunk_index.entry(*h).or_default().push(i);
            }
        }
    }
    let mut pair_shared: HashMap<(usize, usize), u32> = HashMap::new();
    for ids in chunk_index.values() {
        if ids.len() < 2 || ids.len() > 64 {
            continue;
        }
        for a in 0..ids.len() {
            for b in (a + 1)..ids.len() {
                let (i, j) = (ids[a].min(ids[b]), ids[a].max(ids[b]));
                if ext_keys[i] == ext_keys[j] && dir_keys[i] == dir_keys[j] {
                    *pair_shared.entry((i, j)).or_insert(0) += 1;
                }
            }
        }
    }
    for ((i, j), shared) in pair_shared {
        let a = &files[i];
        let b = &files[j];
        let min_chunks = a.cdc_chunk_hashes.len().min(b.cdc_chunk_hashes.len());
        if shared < 2 && min_chunks > 2 {
            continue;
        }
        let overlap = content_overlap(&a.cdc_chunk_hashes, &b.cdc_chunk_hashes);
        if overlap > VERSION_CONTENT_THRESHOLD {
            uf.union(i, j);
        }
    }

    // 3) MinHash LSH fallback for small / heavily edited documents.
    let mut lsh_index: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if let Some(feat) = features.get(&f.id) {
            if feat.minhash.len() >= 8 {
                for key in minhash_lsh_keys(&feat.minhash, 8) {
                    lsh_index.entry(key).or_default().push(i);
                }
            }
        }
    }
    for ids in lsh_index.values() {
        if ids.len() < 2 || ids.len() > 48 {
            continue;
        }
        for a in 0..ids.len() {
            for b in (a + 1)..ids.len() {
                let (i, j) = (ids[a].min(ids[b]), ids[a].max(ids[b]));
                if ext_keys[i] != ext_keys[j] || dir_keys[i] != dir_keys[j] {
                    continue;
                }
                let (Some(fa), Some(fb)) = (features.get(&files[i].id), features.get(&files[j].id)) else {
                    continue;
                };
                if minhash_similarity(&fa.minhash, &fb.minhash) > VERSION_CONTENT_THRESHOLD {
                    uf.union(i, j);
                }
            }
        }
    }

    // Build components.
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let r = uf.find(i);
        comps.entry(r).or_default().push(i);
    }
    let mut stacks = Vec::new();
    let mut assignments = HashMap::new();
    let mut edges = Vec::new();
    let mut stack_id = start_stack_id;
    let mut edge_id = start_edge_id;

    let mut comp_list: Vec<Vec<usize>> = comps.into_values().filter(|c| c.len() >= 2).collect();
    comp_list.sort_by_key(|c| {
        c.iter()
            .map(|i| (files[*i].modified_at_ms, files[*i].id))
            .min()
            .unwrap_or((0, 0))
    });

    for mut comp in comp_list {
        comp.sort_by_key(|i| (files[*i].modified_at_ms, files[*i].id));
        let member_ids: Vec<FileId> = comp.iter().map(|i| files[*i].id).collect();
        let head_idx = *comp.last().unwrap();
        let head = &files[head_idx];
        let stem_title = normalize_stem(&file_stem(std::path::Path::new(&head.file_name)));
        let stack = VersionStack {
            id: stack_id,
            member_file_ids: member_ids.clone(),
            head_file_id: head.id,
            stem_title: if stem_title.is_empty() {
                file_stem(std::path::Path::new(&head.file_name))
            } else {
                stem_title
            },
        };
        for id in &member_ids {
            assignments.insert(*id, stack_id);
        }
        for w in comp.windows(2) {
            let a = &files[w[0]];
            let b = &files[w[1]];
            let stem_sim = stem_similarity(
                &file_stem(std::path::Path::new(&a.file_name)),
                &file_stem(std::path::Path::new(&b.file_name)),
            );
            let overlap = content_overlap(&a.cdc_chunk_hashes, &b.cdc_chunk_hashes);
            let (confidence, evidence) = if stem_sim > VERSION_STEM_THRESHOLD {
                (
                    0.99,
                    format!(
                        "主干相似度 {:.2} + 修改时间差 {} 秒",
                        stem_sim,
                        ((b.modified_at_ms - a.modified_at_ms).max(0)) / 1000
                    ),
                )
            } else {
                (
                    0.95,
                    format!(
                        "容器解包后 FastCDC 分块重合度 {:.0}% + 修改时间差 {} 秒",
                        overlap * 100.0,
                        ((b.modified_at_ms - a.modified_at_ms).max(0)) / 1000
                    ),
                )
            };
            edges.push(LineageEdge {
                edge_id,
                source_file_id: a.id,
                target_file_id: b.id,
                relation_type: RelationType::VersionEvolution,
                confidence,
                evidence_detail: evidence,
            });
            edge_id += 1;
        }
        stacks.push(stack);
        stack_id += 1;
    }

    (stacks, assignments, edges)
}

/// Rule 2: explicit path references in code / markdown / LaTeX / HTML / notebooks.
pub fn infer_explicit_references(
    files: &[FileNode],
    features: &HashMap<FileId, FileFeatures>,
    start_edge_id: u64,
) -> Vec<LineageEdge> {
    let mut path_map: HashMap<String, FileId> = HashMap::new();
    let mut name_map: HashMap<String, Vec<FileId>> = HashMap::new();
    for f in files {
        path_map.insert(normalize_path_key(&f.absolute_path), f.id);
        name_map
            .entry(f.file_name.to_lowercase())
            .or_default()
            .push(f.id);
    }
    let mut edges = Vec::new();
    let mut edge_id = start_edge_id;
    for f in files {
        if !is_reference_source_extension(&f.extension) {
            continue;
        }
        let Some(feat) = features.get(&f.id) else {
            continue;
        };
        if feat.text_excerpt.trim().is_empty() {
            continue;
        }
        let refs = scan_references(&feat.text_excerpt, &f.extension);
        let mut seen_targets: HashSet<FileId> = HashSet::new();
        for r in refs {
            let targets = resolve_reference(&f.absolute_path, &r.raw, &path_map, &name_map);
            for target in targets {
                if target == f.id || !seen_targets.insert(target) {
                    continue;
                }
                edges.push(LineageEdge {
                    edge_id,
                    source_file_id: f.id,
                    target_file_id: target,
                    relation_type: RelationType::ExplicitReference,
                    confidence: 0.95,
                    evidence_detail: format!("第 {} 行引用 {}", r.line, r.raw),
                });
                edge_id += 1;
                if seen_targets.len() >= 64 {
                    break;
                }
            }
        }
    }
    edges
}

#[derive(Debug, Clone)]
pub struct ReferenceHit {
    pub raw: String,
    pub line: usize,
}

pub fn scan_references(text: &str, ext: &str) -> Vec<ReferenceHit> {
    let mut hits: Vec<ReferenceHit> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    static COMPILED: OnceLock<Vec<Regex>> = OnceLock::new();
    let compiled = COMPILED.get_or_init(|| {
        let ext_list = "png|jpe?g|gif|webp|svg|pdf|csv|tsv|xlsx?|docx?|pptx?|md|txt|json|html?|py|rs|tsx?|jsx?|tex|bib|mp4|mov|wav|mp3|zip|ipynb|parquet|yaml|yml|toml|xml|sql|wasm";
        let patterns = [
            format!(r#"(?i)["'`]([^"'`\r\n]{{1,260}}\.(?:{ext_list}))["'`]"#),
            r#"!?\[[^\]]*\]\(([^)\r\n]+)\)"#.to_string(),
            r#"\\(?:includegraphics|input|include|bibliography)\{([^}\r\n]+)\}"#.to_string(),
            r#"(?i)(?:src|href)\s*=\s*["']([^"']+)["']"#.to_string(),
            r#"(?i)(?:from|import)\s*\(?\s*["'](\.[^"']+)["']"#.to_string(),
        ];
        patterns.iter().filter_map(|p| Regex::new(p).ok()).collect()
    });
    for re in compiled {
        for caps in re.captures_iter(text) {
            let Some(m) = caps.get(1) else { continue };
            let raw = m.as_str().trim().to_string();
            if raw.is_empty() || raw.len() > 260 {
                continue;
            }
            let lower = raw.to_ascii_lowercase();
            if lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("data:")
                || lower.starts_with("mailto:")
                || lower.starts_with("javascript:")
                || lower.starts_with('#')
                || lower.starts_with("lineagefs://")
            {
                continue;
            }
            let line = text[..m.start()].bytes().filter(|b| *b == b'\n').count() + 1;
            if seen.insert(raw.clone()) {
                hits.push(ReferenceHit { raw, line });
            }
            if hits.len() >= 128 {
                break;
            }
        }
    }
    // Extensionless LaTeX includes: try common image/PDF extensions.
    if ext == "tex" {
        static TEX_RE: OnceLock<Option<Regex>> = OnceLock::new();
        if let Some(re) = TEX_RE.get_or_init(|| Regex::new(r#"\\(?:includegraphics|input|include)\{([^}.\r\n]+)\}"#).ok()) {
            for caps in re.captures_iter(text) {
                let base = caps[1].trim();
                for suffix in [".pdf", ".png", ".jpg", ".tex"] {
                    let raw = format!("{base}{suffix}");
                    if seen.insert(raw.clone()) {
                        let line = text[..caps.get(0).unwrap().start()].bytes().filter(|b| *b == b'\n').count() + 1;
                        hits.push(ReferenceHit { raw, line });
                    }
                }
            }
        }
    }
    hits
}

pub fn resolve_reference(
    source_path: &str,
    raw: &str,
    path_map: &HashMap<String, FileId>,
    name_map: &HashMap<String, Vec<FileId>>,
) -> Vec<FileId> {
    let mut cleaned = raw.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`').to_string();
    if let Some(idx) = cleaned.find(|c| c == '?' || c == '#') {
        cleaned.truncate(idx);
    }
    if let Some(idx) = cleaned.find(" \"") {
        cleaned.truncate(idx);
    }
    let cleaned = cleaned.replace('\\', "/");
    if cleaned.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let source_norm = source_path.replace('\\', "/");
    let source_dir = source_norm.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let is_abs = cleaned.starts_with('/') || cleaned.chars().nth(1) == Some(':');
    let candidate = if is_abs {
        cleaned.clone()
    } else {
        join_lexical(source_dir, &cleaned)
    };
    if let Some(id) = path_map.get(&normalize_path_key(&candidate)) {
        out.push(*id);
    }
    if out.is_empty() {
        let base = cleaned.rsplit('/').next().unwrap_or(&cleaned).to_lowercase();
        if let Some(ids) = name_map.get(&base) {
            out.extend(ids.iter().copied().take(3));
        }
    }
    if out.is_empty() && !cleaned.contains('.') {
        for suffix in [".ts", ".tsx", ".js", ".jsx", ".py", ".rs", ".md", ".json"] {
            let cand = format!("{cleaned}{suffix}");
            let base = cand.rsplit('/').next().unwrap_or(&cand).to_lowercase();
            if let Some(ids) = name_map.get(&base) {
                out.extend(ids.iter().copied().take(2));
                break;
            }
        }
    }
    out
}

fn join_lexical(base: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for p in rel.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let prefix = if base.starts_with('/') { "/" } else { "" };
    format!("{prefix}{}", parts.join("/"))
}

/// Rule 3: 15-minute sliding window + extension flow heuristics.
pub fn infer_temporal_derivations(
    files: &[FileNode],
    start_edge_id: u64,
    existing_pairs: &HashSet<(FileId, FileId)>,
) -> Vec<LineageEdge> {
    let ext_keys: Vec<String> = files.iter().map(|f| f.extension.to_ascii_lowercase()).collect();
    let stem_keys: Vec<String> = files
        .iter()
        .map(|f| normalize_stem(&file_stem(std::path::Path::new(&f.file_name))))
        .collect();
    let dir_keys: Vec<String> = files.iter().map(parent_dir_key).collect();
    let project_keys: Vec<String> = files.iter().map(project_root_key).collect();
    let mut sorted: Vec<usize> = (0..files.len()).collect();
    sorted.sort_by_key(|&i| (files[i].modified_at_ms, files[i].id));
    let mut by_ext: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_stem: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_dir: HashMap<String, Vec<usize>> = HashMap::new();
    let mut edges = Vec::new();
    let mut edge_id = start_edge_id;
    let mut seen: HashSet<(FileId, FileId)> = existing_pairs.clone();
    for i in 0..sorted.len() {
        let target_idx = sorted[i];
        let target = &files[target_idx];
        let target_ext = ext_keys[target_idx].clone();
        let target_stem = stem_keys[target_idx].clone();
        let target_dir = dir_keys[target_idx].clone();
        let mut candidates: Vec<(i64, f32, &FileNode)> = Vec::new();
        let mut candidate_idx: HashSet<usize> = HashSet::new();

        // Same-directory predecessors first: this keeps project islands
        // coherent while still capturing script -> chart derivations.
        if let Some(list) = by_dir.get(&target_dir) {
            for &j in list.iter().rev() {
                let source_idx = sorted[j];
                let source = &files[source_idx];
                let dt = target.modified_at_ms - source.modified_at_ms;
                if dt > TEMPORAL_WINDOW_MS {
                    break;
                }
                if dt < 0 || source.id == target.id || !candidate_idx.insert(j) {
                    continue;
                }
                let same_stem = stem_keys[source_idx] == target_stem;
                let flow = flow_score(&source.extension, &target.extension);
                if flow.is_none() && !same_stem {
                    continue;
                }
                let score = flow.unwrap_or(0.6) + if same_stem { 0.3 } else { 0.0 };
                candidates.push((dt, score, source));
                if candidates.len() >= 64 {
                    break;
                }
            }
        }

        // Cross-directory fallback only when the target has no same-directory
        // temporal predecessor (e.g. scripts/plot.py -> output/chart.png).
        if candidates.is_empty() {
            let target_project = &project_keys[target_idx];
            let mut sources = flow_sources_for(&target_ext);
            sources.sort_by(|a, b| {
                b.1.partial_cmp(&a.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.0.cmp(b.0))
            });
            for (src_ext, flow) in sources {
                if candidates.len() >= 64 {
                    break;
                }
                let Some(list) = by_ext.get(src_ext) else {
                    continue;
                };
                for &j in list.iter().rev() {
                    let source_idx = sorted[j];
                    let source = &files[source_idx];
                    let dt = target.modified_at_ms - source.modified_at_ms;
                    if dt > TEMPORAL_WINDOW_MS {
                        break;
                    }
                    if dt < 0 || source.id == target.id || !candidate_idx.insert(j) {
                        continue;
                    }
                    if &project_keys[source_idx] != target_project {
                        continue;
                    }
                    let same_stem = stem_keys[source_idx] == target_stem;
                    let score = flow + if same_stem { 0.3 } else { 0.0 };
                    candidates.push((dt, score, source));
                    if candidates.len() >= 64 {
                        break;
                    }
                }
            }
        }

        candidates.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        for (dt, _score, source) in candidates.into_iter().take(4) {
            if !seen.insert((source.id, target.id)) {
                continue;
            }
            edges.push(LineageEdge {
                edge_id,
                source_file_id: source.id,
                target_file_id: target.id,
                relation_type: RelationType::TemporalDerivation,
                confidence: 0.75,
                evidence_detail: format!(
                    "修改时间差 {} 秒 + 扩展名流向 .{} -> .{}",
                    dt / 1000,
                    source.extension,
                    target.extension
                ),
            });
            edge_id += 1;
        }
        by_ext.entry(target_ext).or_default().push(i);
        by_stem.entry(target_stem).or_default().push(i);
        by_dir.entry(target_dir).or_default().push(i);
    }
    edges
}

const FLOWS: &[(&[&str], &[&str], f32)] = &[
    (
        &["py", "r", "m", "jl", "ipynb", "csv", "tsv", "json", "parquet"],
        &["png", "jpg", "jpeg", "svg", "pdf", "csv", "xlsx", "html", "json", "md", "txt", "mp4", "gif"],
        0.9,
    ),
    (
        &["docx", "doc", "md", "tex", "pptx", "xlsx", "odt", "rtf", "txt"],
        &["pdf", "docx", "html", "md"],
        0.9,
    ),
    (
        &["psd", "ai", "fig", "svg", "sketch"],
        &["png", "jpg", "jpeg", "svg", "pdf", "webp"],
        0.85,
    ),
    (
        &["rs", "ts", "js", "tsx", "jsx", "c", "cpp", "go", "java"],
        &["wasm", "js", "map", "json", "html", "exe", "bin"],
        0.7,
    ),
    (
        &["wav", "mp3", "flac", "aiff"],
        &["mp3", "wav", "flac", "mp4", "ogg"],
        0.8,
    ),
    (
        &["mp4", "mov", "mkv", "avi"],
        &["gif", "mp4", "webm", "wav", "mp3"],
        0.8,
    ),
    (&["tex", "bib"], &["pdf"], 0.95),
    (&["csv"], &["xlsx", "json", "png", "pdf"], 0.85),
    (&["xlsx"], &["csv", "pdf", "png"], 0.85),
    (&["ipynb"], &["html", "pdf", "py", "png"], 0.9),
    (&["html"], &["pdf", "png"], 0.8),
    (&["svg"], &["png", "pdf"], 0.85),
    (&["png"], &["pdf", "jpg", "webp"], 0.7),
    (&["md"], &["html", "pdf", "docx"], 0.85),
];

pub fn flow_score(src: &str, dst: &str) -> Option<f32> {
    let src = src.to_ascii_lowercase();
    let dst = dst.to_ascii_lowercase();
    if src == dst {
        return None;
    }
    for (srcs, dsts, score) in FLOWS {
        if srcs.contains(&src.as_str()) && dsts.contains(&dst.as_str()) {
            return Some(*score);
        }
    }
    None
}

/// Reverse flow lookup: source extensions that can derive into `dst`.
pub fn flow_sources_for(dst: &str) -> Vec<(&'static str, f32)> {
    let dst = dst.to_ascii_lowercase();
    let mut out: HashMap<&'static str, f32> = HashMap::new();
    for (srcs, dsts, score) in FLOWS {
        if dsts.contains(&dst.as_str()) {
            for src in *srcs {
                if *src == dst.as_str() {
                    continue;
                }
                let entry = out.entry(*src).or_insert(0.0);
                if *score > *entry {
                    *entry = *score;
                }
            }
        }
    }
    out.into_iter().collect()
}

/// Rule 4: cross-directory semantic gravity via local hashed embeddings.
pub fn infer_semantic_affinity(
    files: &[FileNode],
    features: &HashMap<FileId, FileFeatures>,
    start_edge_id: u64,
    existing_pairs: &HashSet<(FileId, FileId)>,
) -> Vec<LineageEdge> {
    let mut token_index: HashMap<String, Vec<usize>> = HashMap::new();
    let mut file_tokens: Vec<Vec<String>> = vec![Vec::new(); files.len()];
    for (i, f) in files.iter().enumerate() {
        if !is_semantic_document(f.kind) {
            continue;
        }
        let Some(feat) = features.get(&f.id) else { continue };
        if feat.text_excerpt.trim().len() < 64 || feat.embedding.is_empty() {
            continue;
        }
        let mut kws: Vec<String> = if feat.keywords.is_empty() {
            extract_keywords(&feat.text_excerpt, 10)
        } else {
            feat.keywords.iter().take(10).cloned().collect()
        };
        for k in path_components_keywords(&f.absolute_path).into_iter().take(4) {
            if !kws.contains(&k) {
                kws.push(k);
            }
        }
        kws.truncate(10);
        for kw in &kws {
            token_index.entry(kw.clone()).or_default().push(i);
        }
        file_tokens[i] = kws;
    }
    let max_df = (files.len() / 20).max(64);
    let n = files.len();
    let candidates: Vec<Vec<(usize, f32)>> = files
        .par_iter()
        .enumerate()
        .map_init(
            || (vec![0u32; n], Vec::<usize>::new()),
            |(counts, touched), (i, f)| {
                if !is_semantic_document(f.kind) {
                    return Vec::new();
                }
                let Some(fa) = features.get(&f.id) else { return Vec::new() };
                if fa.embedding.is_empty() || file_tokens[i].is_empty() {
                    return Vec::new();
                }
                touched.clear();
                for kw in &file_tokens[i] {
                    if let Some(ids) = token_index.get(kw) {
                        if ids.len() > max_df {
                            continue;
                        }
                        for &j in ids {
                            if j != i {
                                if counts[j] == 0 {
                                    touched.push(j);
                                }
                                counts[j] += 1;
                            }
                        }
                    }
                }
                let mut cands: Vec<(usize, u32)> = touched
                    .iter()
                    .map(|&j| (j, counts[j]))
                    .filter(|(_, c)| *c >= 2)
                    .collect();
                for &j in touched.iter() {
                    counts[j] = 0;
                }
                cands.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                cands.truncate(24);
                let mut out = Vec::with_capacity(cands.len());
                for (j, _) in cands {
                    let other = &files[j];
                    let Some(fb) = features.get(&other.id) else { continue };
                    let sim = cosine_similarity(&fa.embedding, &fb.embedding);
                    if sim >= SEMANTIC_THRESHOLD {
                        out.push((j, sim));
                    }
                }
                out
            },
        )
        .collect();

    let mut edges = Vec::new();
    let mut edge_id = start_edge_id;
    let mut seen: HashSet<(FileId, FileId)> = existing_pairs.clone();
    for (i, cands) in candidates.into_iter().enumerate() {
        if cands.is_empty() {
            continue;
        }
        let f = &files[i];
        let mut added = 0;
        for (j, sim) in cands {
            let other = &files[j];
            let (src, dst) = if (f.modified_at_ms, f.id) <= (other.modified_at_ms, other.id) {
                (f.id, other.id)
            } else {
                (other.id, f.id)
            };
            if src == dst || seen.contains(&(src, dst)) || seen.contains(&(dst, src)) {
                continue;
            }
            seen.insert((src, dst));
            let shared: Vec<&str> = file_tokens[i]
                .iter()
                .filter(|k| file_tokens[j].contains(k))
                .take(3)
                .map(|s| s.as_str())
                .collect();
            edges.push(LineageEdge {
                edge_id,
                source_file_id: src,
                target_file_id: dst,
                relation_type: RelationType::SemanticAffinity,
                confidence: (sim * 0.9).clamp(0.55, 0.9),
                evidence_detail: format!(
                    "本地语义余弦 {:.2} · 关键词 {}",
                    sim,
                    if shared.is_empty() {
                        "—".to_string()
                    } else {
                        shared.join(", ")
                    }
                ),
            });
            edge_id += 1;
            added += 1;
            if added >= 3 {
                break;
            }
        }
    }
    edges
}

/// Run all four inference rules and deduplicate ordered pairs by confidence.
pub fn infer_all(
    files: &[FileNode],
    features: &HashMap<FileId, FileFeatures>,
    start_stack_id: StackId,
    start_edge_id: u64,
) -> InferenceResult {
    let t = std::time::Instant::now();
    let (stacks, stack_assignments, version_edges) =
        infer_version_stacks(files, features, start_stack_id, start_edge_id);
    eprintln!("[infer] version_stacks {} ms ({} edges, {} stacks)", t.elapsed().as_millis(), version_edges.len(), stacks.len());
    let mut all_edges = version_edges;
    let mut next_edge_id = all_edges.iter().map(|e| e.edge_id + 1).max().unwrap_or(start_edge_id);
    let mut pairs: HashSet<(FileId, FileId)> = all_edges.iter().map(|e| (e.source_file_id, e.target_file_id)).collect();

    let t = std::time::Instant::now();
    let explicit = infer_explicit_references(files, features, next_edge_id);
    eprintln!("[infer] explicit {} ms ({} edges)", t.elapsed().as_millis(), explicit.len());
    next_edge_id = explicit.iter().map(|e| e.edge_id + 1).max().unwrap_or(next_edge_id);
    for e in explicit {
        if pairs.insert((e.source_file_id, e.target_file_id)) {
            all_edges.push(e);
        }
    }

    let t = std::time::Instant::now();
    let temporal = infer_temporal_derivations(files, next_edge_id, &pairs);
    eprintln!("[infer] temporal {} ms ({} edges)", t.elapsed().as_millis(), temporal.len());
    next_edge_id = temporal.iter().map(|e| e.edge_id + 1).max().unwrap_or(next_edge_id);
    for e in temporal {
        if pairs.insert((e.source_file_id, e.target_file_id)) {
            all_edges.push(e);
        }
    }

    let t = std::time::Instant::now();
    let semantic = infer_semantic_affinity(files, features, next_edge_id, &pairs);
    eprintln!("[infer] semantic {} ms ({} edges)", t.elapsed().as_millis(), semantic.len());
    for e in semantic {
        if pairs.insert((e.source_file_id, e.target_file_id)) {
            all_edges.push(e);
        }
    }

    InferenceResult {
        stacks,
        stack_assignments,
        edges: all_edges,
    }
}

/// Build weighted adjacency for DBSCAN / island clustering.
pub fn build_gravity_adjacency(files: &[FileNode], edges: &[LineageEdge]) -> HashMap<FileId, Vec<(FileId, f32)>> {
    let mut adj: HashMap<FileId, Vec<(FileId, f32)>> = HashMap::new();
    for f in files {
        adj.entry(f.id).or_default();
    }
    for e in edges {
        let w = e.relation_type.gravity_weight() * e.confidence;
        adj.entry(e.source_file_id).or_default().push((e.target_file_id, w));
        adj.entry(e.target_file_id).or_default().push((e.source_file_id, w));
    }
    adj
}

/// Derive an island title from TF-IDF-ish keywords and directory hints.
pub fn infer_island_title(
    members: &[&FileNode],
    features: &HashMap<FileId, FileFeatures>,
    global_df: &HashMap<String, u32>,
    total_docs: usize,
) -> (String, Vec<String>) {
    let mut tf: HashMap<String, f32> = HashMap::new();
    for f in members {
        let mut local: HashMap<String, f32> = HashMap::new();
        if let Some(feat) = features.get(&f.id) {
            let kws: Vec<String> = if feat.keywords.is_empty() {
                extract_keywords(&feat.text_excerpt, 12)
            } else {
                feat.keywords.iter().take(12).cloned().collect()
            };
            for kw in kws {
                *local.entry(kw).or_insert(0.0) += 1.0;
            }
        }
        for kw in path_components_keywords(&f.absolute_path) {
            *local.entry(kw).or_insert(0.0) += 0.6;
        }
        for (kw, c) in local {
            let df = *global_df.get(&kw).unwrap_or(&1) as f32;
            let idf = ((total_docs as f32 + 1.0) / (df + 1.0)).ln() + 1.0;
            *tf.entry(kw).or_insert(0.0) += c * idf;
        }
    }
    let mut scored: Vec<(String, f32)> = tf.into_iter().collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
    let keywords: Vec<String> = scored.iter().take(5).map(|(k, _)| k.clone()).collect();
    let title = if keywords.is_empty() {
        format!("未命名岛屿 · {} 个文件", members.len())
    } else {
        format!("{} · {} 个文件", keywords.iter().take(3).cloned().collect::<Vec<_>>().join(" / "), members.len())
    };
    (title, keywords)
}

/// Convenience for tests: build a minimal FileNode.
pub fn make_test_node(id: FileId, name: &str, mtime: i64, chunks: Vec<u64>) -> FileNode {
    let path = std::path::Path::new(name);
    FileNode {
        id,
        uri: format!("lineagefs://file/test{id}"),
        absolute_path: format!("C:/test/{name}"),
        file_name: file_name_of(path),
        extension: extension_lower(path),
        size_bytes: 100,
        created_at_ms: mtime,
        modified_at_ms: mtime,
        cdc_chunk_hashes: chunks,
        version_stack_id: None,
        island_id: 0,
        pos_x: 0.0,
        pos_y: 0.0,
        is_pinned: false,
        blake3_hash: format!("test{id}"),
        kind: crate::model::FileKind::from_extension(&extension_lower(path)),
        archived: false,
    }
}

fn file_name_of(path: &std::path::Path) -> String {
    path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string()
}

/// Placeholder so callers can build an empty island without layout.
pub fn empty_island(id: u64, title: &str) -> ClusterIsland {
    ClusterIsland {
        id,
        inferred_title: title.to_string(),
        centroid_x: 0.0,
        centroid_y: 0.0,
        bounding_radius: 0.0,
        is_pinned: false,
        boundary_polygon: Vec::new(),
        member_count: 0,
        keywords: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container::{build_minimal_docx, build_minimal_pdf, build_minimal_xlsx, unpack_bytes};
    use crate::chunking::{chunk_hashes, minhash_signature, MINHASH_HASHES};
    use crate::embedding::embed_text;

    fn feat(text: &str) -> FileFeatures {
        FileFeatures {
            file_id: 0,
            text_excerpt: text.to_string(),
            embedding: embed_text(text),
            minhash: minhash_signature(text, MINHASH_HASHES),
            ..Default::default()
        }
    }

    #[test]
    fn version_stack_folds_docx_xlsx_pdf_punctuation_edits() {
        let base = "Quarterly revenue report for the optical light table project. ".repeat(60);
        let edited = format!("{}!", base);
        let docx1 = unpack_bytes("docx", &build_minimal_docx(&base));
        let docx2 = unpack_bytes("docx", &build_minimal_docx(&edited));
        let xlsx1 = unpack_bytes("xlsx", &build_minimal_xlsx(&[vec!["item".into(), "value".into()], vec!["alpha".into(), "42".into()]]));
        let xlsx2 = unpack_bytes("xlsx", &build_minimal_xlsx(&[vec!["item".into(), "value".into()], vec!["alpha".into(), "43".into()]]));
        let pdf1 = unpack_bytes("pdf", &build_minimal_pdf(&base));
        let pdf2 = unpack_bytes("pdf", &build_minimal_pdf(&edited));

        let mut files = Vec::new();
        let mut features = HashMap::new();
        let mut id = 1;
        for (name, mtime, content) in [
            ("report_v1.docx", 1000, docx1),
            ("report_v2.docx", 2000, docx2),
            ("budget_v1.xlsx", 1000, xlsx1),
            ("budget_v2.xlsx", 2000, xlsx2),
            ("paper_v1.pdf", 1000, pdf1),
            ("paper_v2.pdf", 2000, pdf2),
        ] {
            let node = make_test_node(id, name, mtime, chunk_hashes(&content.payload));
            let mut f = feat(&content.text);
            f.file_id = id;
            features.insert(id, f);
            files.push(node);
            id += 1;
        }
        let (stacks, assignments, edges) = infer_version_stacks(&files, &features, 1, 1);
        assert_eq!(stacks.len(), 3, "docx/xlsx/pdf should each fold into one stack");
        assert_eq!(assignments.len(), 6);
        assert_eq!(edges.len(), 3);
        assert!(edges.iter().all(|e| e.relation_type == RelationType::VersionEvolution));
    }

    #[test]
    fn explicit_reference_resolves_relative_path() {
        let mut files = vec![
            make_test_node(1, "analysis.py", 1000, vec![1]),
            make_test_node(2, "fig_chart.png", 2000, vec![2]),
            make_test_node(3, "data.csv", 500, vec![3]),
        ];
        files[0].absolute_path = "C:/proj/analysis.py".into();
        files[1].absolute_path = "C:/proj/out/fig_chart.png".into();
        files[2].absolute_path = "C:/proj/data.csv".into();
        let mut features = HashMap::new();
        let mut f = feat("import pandas as pd\nplt.savefig('out/fig_chart.png')\ndf = pd.read_csv(\"data.csv\")\n");
        f.file_id = 1;
        features.insert(1, f);
        let edges = infer_explicit_references(&files, &features, 1);
        assert_eq!(edges.len(), 2);
        assert!(edges.iter().all(|e| e.relation_type == RelationType::ExplicitReference));
        assert!(edges.iter().any(|e| e.target_file_id == 2));
        assert!(edges.iter().any(|e| e.target_file_id == 3));
    }

    #[test]
    fn temporal_flow_connects_script_to_chart() {
        let mut files = vec![
            make_test_node(1, "plot.py", 1_000_000, vec![1]),
            make_test_node(2, "chart.png", 1_018_000, vec![2]),
        ];
        files[0].absolute_path = "C:/proj/plot.py".into();
        files[1].absolute_path = "C:/proj/chart.png".into();
        let edges = infer_temporal_derivations(&files, 1, &HashSet::new());
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].source_file_id, 1);
        assert_eq!(edges[0].target_file_id, 2);
        assert_eq!(edges[0].relation_type, RelationType::TemporalDerivation);
    }

    #[test]
    fn semantic_affinity_connects_cross_directory_docs() {
        let text = "neural network training loss curve on imagenet dataset with learning rate schedule and optimizer ablation study";
        let mut files = vec![
            make_test_node(1, "paper_notes.md", 1000, vec![1]),
            make_test_node(2, "download_summary.md", 2000, vec![2]),
            make_test_node(3, "tax_invoice.csv", 3000, vec![3]),
        ];
        files[0].absolute_path = "C:/docs/paper_notes.md".into();
        files[1].absolute_path = "C:/downloads/download_summary.md".into();
        files[2].absolute_path = "C:/finance/tax_invoice.csv".into();
        let mut features = HashMap::new();
        let mut f1 = feat(text);
        f1.file_id = 1;
        let mut f2 = feat(&format!("{text} extra notes"));
        f2.file_id = 2;
        let mut f3 = feat("quarterly tax invoice payroll accounting spreadsheet department expense report");
        f3.file_id = 3;
        features.insert(1, f1);
        features.insert(2, f2);
        features.insert(3, f3);
        let edges = infer_semantic_affinity(&files, &features, 1, &HashSet::new());
        assert!(edges.iter().any(|e| e.source_file_id == 1 && e.target_file_id == 2));
        assert!(!edges.iter().any(|e| e.target_file_id == 3));
    }
}
