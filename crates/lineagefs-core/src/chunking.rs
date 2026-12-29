use std::collections::HashMap;
use std::sync::OnceLock;

use fastcdc::v2020::FastCDC;
use regex::Regex;

use crate::util::normalize_text;

pub const CDC_MIN: usize = 128;
pub const CDC_AVG: usize = 512;
pub const CDC_MAX: usize = 1024;
pub const MINHASH_HASHES: usize = 16;

/// FastCDC content-defined chunk hashes. The input must already be the
/// unpacked semantic payload (never raw ZIP/PDF compressed bytes).
pub fn chunk_hashes(payload: &[u8]) -> Vec<u64> {
    if payload.is_empty() {
        return vec![0];
    }
    if payload.len() <= CDC_MIN {
        return vec![hash64(payload)];
    }
    let chunker = FastCDC::new(payload, CDC_MIN, CDC_AVG, CDC_MAX);
    let mut out = Vec::new();
    for chunk in chunker {
        let slice = &payload[chunk.offset..chunk.offset + chunk.length];
        out.push(hash64(slice));
    }
    if out.is_empty() {
        out.push(hash64(payload));
    }
    out
}

fn hash64(bytes: &[u8]) -> u64 {
    let h = blake3::hash(bytes);
    let b = h.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Dice overlap of chunk hash multisets: 2 * |A ∩ B| / (|A| + |B|).
pub fn content_overlap(a: &[u64], b: &[u64]) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut ca: HashMap<u64, u32> = HashMap::with_capacity(a.len());
    for h in a {
        *ca.entry(*h).or_insert(0) += 1;
    }
    let mut cb: HashMap<u64, u32> = HashMap::with_capacity(b.len());
    for h in b {
        *cb.entry(*h).or_insert(0) += 1;
    }
    let mut inter = 0u64;
    for (h, n) in &ca {
        if let Some(m) = cb.get(h) {
            inter += (*n).min(*m) as u64;
        }
    }
    (2.0 * inter as f32) / ((a.len() + b.len()) as f32)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn shingle_hashes(text: &str) -> Vec<u64> {
    let norm = normalize_text(text);
    let chars: Vec<char> = norm.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    if chars.len() < 5 {
        return vec![fnv1a64(norm.as_bytes())];
    }
    let mut out = Vec::with_capacity(chars.len() - 4);
    let mut buf = [0u8; 20];
    for w in chars.windows(5) {
        let mut len = 0;
        for c in w {
            let mut tmp = [0u8; 4];
            let s = c.encode_utf8(&mut tmp);
            for b in s.as_bytes() {
                if len < buf.len() {
                    buf[len] = *b;
                    len += 1;
                }
            }
        }
        out.push(fnv1a64(&buf[..len]));
    }
    out
}

/// MinHash signature over 5-character shingles of normalized text.
pub fn minhash_signature(text: &str, num_hashes: usize) -> Vec<u64> {
    let shingles = shingle_hashes(text);
    if shingles.is_empty() {
        return Vec::new();
    }
    let mut sig = vec![u64::MAX; num_hashes];
    for (i, base) in shingles.iter().enumerate() {
        let x = *base ^ (i as u64).wrapping_mul(0x9e3779b97f4a7c15);
        for (k, slot) in sig.iter_mut().enumerate() {
            let a = 0x9e3779b97f4a7c15u64.wrapping_mul(k as u64 + 1) | 1;
            let b = 0xbf58476d1ce4e5b9u64.wrapping_mul(k as u64 + 7);
            let h = x.wrapping_mul(a).wrapping_add(b);
            let h = h ^ (h >> 29);
            if h < *slot {
                *slot = h;
            }
        }
    }
    sig
}

pub fn minhash_similarity(a: &[u64], b: &[u64]) -> f32 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let eq = a.iter().zip(b.iter()).filter(|(x, y)| x == y).count();
    eq as f32 / a.len() as f32
}

/// Banded LSH keys for candidate generation.
pub fn minhash_lsh_keys(sig: &[u64], bands: usize) -> Vec<u64> {
    if sig.is_empty() || bands == 0 {
        return Vec::new();
    }
    let rows = (sig.len() / bands).max(1);
    let mut keys = Vec::with_capacity(bands);
    for b in 0..bands {
        let start = b * rows;
        let end = (start + rows).min(sig.len());
        if start >= end {
            break;
        }
        let mut h = 0xcbf29ce484222325u64;
        for v in &sig[start..end] {
            h ^= *v;
            h = h.wrapping_mul(0x100000001b3);
        }
        keys.push(h);
    }
    keys
}

/// Strip version suffixes and date stamps to obtain a comparable stem.
pub fn normalize_stem(stem: &str) -> String {
    let mut s = stem.to_lowercase();
    s = s
        .replace('（', "(")
        .replace('）', ")")
        .replace('【', "[")
        .replace('】', "]")
        .replace('－', "-")
        .replace('＿', "_")
        .replace('　', " ");

    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            r"(?i)(?:[_\-\s.]*)\(?\s*(?:v|ver|version|rev|r)\s*\d+(?:\.\d+)*\s*\)?",
            r"(?i)(?:[_\-\s.]*)(?:final|终版|最终版|定稿|修订版|修改版|草稿|draft|copy|副本|备份|backup|old|new|latest|最新)(?:[_\-\s.]*\d+)?",
            r"(?:[_\-\s.]*)\(\s*\d+\s*\)",
            r"(?:[_\-\s.]*)20\d{2}[-_.]?\d{2}[-_.]?\d{2}",
            r"(?:[_\-\s.]+)\d{1,3}$",
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    });
    for re in patterns {
        s = re.replace_all(&s, "").into_owned();
    }
    let s = s.trim_matches(|c: char| c == '_' || c == '-' || c == '.' || c == ' ' || c == '(' || c == ')');
    if s.is_empty() {
        stem.to_lowercase()
    } else {
        s.to_string()
    }
}

pub fn stem_similarity(a: &str, b: &str) -> f32 {
    let na = normalize_stem(a);
    let nb = normalize_stem(b);
    if na == nb {
        return 1.0;
    }
    let ca: Vec<char> = na.chars().collect();
    let cb: Vec<char> = nb.chars().collect();
    let max_len = ca.len().max(cb.len());
    if max_len == 0 {
        return 1.0;
    }
    let dist = levenshtein(&ca, &cb);
    1.0 - (dist as f32 / max_len as f32)
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunking_is_deterministic_and_resyncs() {
        let base: Vec<u8> = (0..200_000u32)
            .flat_map(|i| format!("line {i:06} lineagefs content payload\n").into_bytes())
            .collect();
        let a = chunk_hashes(&base);
        let b = chunk_hashes(&base);
        assert_eq!(a, b);
        assert!(a.len() > 10);
        let mut modified = base.clone();
        let pos = modified.len() / 2;
        modified[pos] = b'X';
        let c = chunk_hashes(&modified);
        assert!(content_overlap(&a, &c) > 0.8);
    }

    #[test]
    fn stem_normalization_folds_versions() {
        assert_eq!(normalize_stem("合同_v1"), normalize_stem("合同_v2"));
        assert_eq!(normalize_stem("report_final"), normalize_stem("report_v3"));
        assert_eq!(normalize_stem("budget(1)"), normalize_stem("budget"));
        assert_eq!(normalize_stem("notes_2026-12-28"), normalize_stem("notes"));
        assert!(stem_similarity("report_v1", "report_v2") > 0.99);
        assert!(stem_similarity("report_v1", "budget_v1") < 0.85);
    }

    #[test]
    fn minhash_tolerates_single_punctuation_change() {
        let a = "The quick brown fox jumps over the lazy dog. ".repeat(40);
        let b = format!("{}!", "The quick brown fox jumps over the lazy dog. ".repeat(40));
        let ha = minhash_signature(&a, MINHASH_HASHES);
        let hb = minhash_signature(&b, MINHASH_HASHES);
        assert!(minhash_similarity(&ha, &hb) > 0.7);
        let c = "Completely unrelated quarterly tax spreadsheet data. ".repeat(40);
        let hc = minhash_signature(&c, MINHASH_HASHES);
        assert!(minhash_similarity(&ha, &hc) < 0.3);
    }
}
