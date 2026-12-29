use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rand::RngCore;
use sha2::{Digest, Sha256};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn system_time_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Normalize a path for case-insensitive, separator-insensitive comparisons.
pub fn normalize_path_key(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    if let Some(rest) = s.strip_prefix("//./") {
        s = rest.to_string();
    }
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    s.trim_end_matches('/').to_lowercase()
}

pub fn normalize_path(path: &Path) -> String {
    normalize_path_key(&path.to_string_lossy())
}

pub fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

pub fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub fn blake3_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn random_token(n_bytes: usize) -> String {
    let mut buf = vec![0u8; n_bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    s.chars().take(max_chars).collect()
}

pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", n, UNITS[i])
    } else {
        format!("{:.1} {}", v, UNITS[i])
    }
}

pub fn is_office_extension(ext: &str) -> bool {
    matches!(ext, "docx" | "xlsx" | "pptx" | "epub")
}

pub fn is_pdf_extension(ext: &str) -> bool {
    ext == "pdf"
}

pub fn is_reference_source_extension(ext: &str) -> bool {
    matches!(
        ext,
        "py" | "md"
            | "markdown"
            | "tex"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "html"
            | "htm"
            | "ipynb"
            | "r"
            | "m"
            | "jl"
            | "sh"
            | "ps1"
            | "yaml"
            | "yml"
            | "toml"
            | "json"
            | "css"
            | "scss"
            | "vue"
            | "svelte"
    )
}

pub fn is_text_extension(ext: &str) -> bool {
    matches!(
        ext,
        "txt" | "md"
            | "markdown"
            | "rst"
            | "tex"
            | "bib"
            | "log"
            | "csv"
            | "tsv"
            | "json"
            | "jsonl"
            | "xml"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "py"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "java"
            | "go"
            | "rb"
            | "php"
            | "swift"
            | "kt"
            | "scala"
            | "sh"
            | "ps1"
            | "bat"
            | "sql"
            | "r"
            | "m"
            | "lua"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "less"
            | "vue"
            | "svelte"
            | "ipynb"
            | "svg"
    )
}

pub fn language_for_extension(ext: &str) -> &'static str {
    match ext {
        "py" => "python",
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "md" | "markdown" => "markdown",
        "json" | "jsonl" => "json",
        "html" | "htm" => "html",
        "css" | "scss" | "less" => "css",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "sh" | "bash" => "bash",
        "ps1" => "powershell",
        "sql" => "sql",
        "tex" => "latex",
        "csv" | "tsv" => "csv",
        "xml" | "svg" => "xml",
        _ => "text",
    }
}

pub fn mime_for_extension(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "json" => "application/json",
        "csv" => "text/csv",
        "txt" | "md" | "py" | "rs" | "ts" | "js" | "html" | "css" | "xml" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Read at most `cap` bytes from a file. Returns (bytes, total_size).
pub fn read_file_capped(path: &Path, cap: usize) -> std::io::Result<(Vec<u8>, u64)> {
    let meta = std::fs::metadata(path)?;
    let total = meta.len();
    let mut file = File::open(path)?;
    let mut buf = Vec::with_capacity(total.min(cap as u64) as usize);
    let mut take = file.take(cap as u64);
    take.read_to_end(&mut buf)?;
    Ok((buf, total))
}

/// Ensure `candidate` stays under `root` after lexical normalization.
pub fn safe_join_under(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let root_abs = std::fs::canonicalize(root).ok()?;
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root_abs.join(candidate)
    };
    let mut clean = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other.as_os_str()),
        }
    }
    let clean_key = normalize_path_key(&clean.to_string_lossy());
    let root_key = normalize_path_key(&root_abs.to_string_lossy());
    if clean_key == root_key || clean_key.starts_with(&format!("{root_key}/")) {
        Some(clean)
    } else {
        None
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.lineagefs-tmp-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
        random_token(4)
    ));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Normalize text for tokenization and shingling.
pub fn normalize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

/// Tokenize mixed Latin / CJK text. CJK runs become character bigrams.
pub fn tokenize(text: &str) -> Vec<String> {
    let norm = normalize_text(text);
    let mut tokens = Vec::new();
    for word in norm.split_whitespace() {
        let chars: Vec<char> = word.chars().collect();
        let has_cjk = chars.iter().any(|c| is_cjk(*c));
        if has_cjk {
            if chars.len() == 1 {
                tokens.push(word.to_string());
            } else {
                for w in chars.windows(2) {
                    let s: String = w.iter().collect();
                    tokens.push(s);
                }
            }
        } else if word.len() >= 2 {
            tokens.push(word.to_string());
        }
    }
    tokens
}

pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

pub fn is_stopword(tok: &str) -> bool {
    matches!(
        tok,
        "the" | "and" | "for" | "with" | "this" | "that" | "from" | "into" | "are" | "was"
            | "were" | "has" | "have" | "had" | "not" | "but" | "all" | "can" | "will" | "our"
            | "their" | "its" | "you" | "your" | "they" | "them" | "then" | "than" | "when"
            | "where" | "which" | "while" | "also" | "more" | "most" | "some" | "such" | "only"
            | "over" | "under" | "between" | "through" | "about" | "after" | "before" | "each"
            | "other" | "using" | "used" | "use" | "based" | "project" | "projects" | "report"
            | "experiment" | "data" | "file" | "files" | "lineagefs" | "synthetic" | "benchmark"
            | "generated" | "locally" | "numbers" | "measured" | "signal" | "baseline"
            | "comparison" | "reproducible" | "pipeline" | "seed" | "analysis" | "analyses"
            | "summary" | "draft" | "notes" | "figure" | "chart" | "table" | "value" | "item"
            | "alpha" | "beta" | "metric" | "score" | "accuracy" | "latency" | "info" | "loaded"
            | "rendered" | "done" | "start" | "rows" | "topic" | "keywords" | "version" | "config"
            | "index" | "style" | "script" | "module" | "photo" | "extra" | "final" | "v1"
            | "v2" | "pdf" | "docx" | "xlsx" | "pptx" | "png" | "svg" | "csv" | "json" | "md"
            | "tex" | "html" | "css" | "js" | "ts" | "rs" | "py" | "txt" | "log" | "todo"
            | "readme" | "paper" | "slides" | "budget" | "metrics" | "out" | "first" | "second"
            | "new" | "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight"
            | "nine" | "ten" | "per" | "via" | "within" | "without" | "both" | "same" | "different"
    )
}

pub fn top_keywords(text: &str, limit: usize) -> Vec<String> {
    use std::collections::HashMap;
    let mut counts: HashMap<String, u32> = HashMap::new();
    for tok in tokenize(text) {
        if tok.chars().count() < 2 || is_stopword(&tok) {
            continue;
        }
        *counts.entry(tok).or_insert(0) += 1;
    }
    let mut v: Vec<(String, u32)> = counts.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.into_iter().take(limit).map(|(k, _)| k).collect()
}

pub fn path_components_keywords(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in path.replace('\\', "/").split('/') {
        let p = part.trim();
        if p.is_empty() || p.len() > 64 {
            continue;
        }
        let stem = p.rsplit_once('.').map(|(s, _)| s).unwrap_or(p);
        for tok in tokenize(stem) {
            if tok.chars().count() >= 2 && !is_stopword(&tok) {
                out.push(tok);
            }
        }
    }
    out
}
