use std::collections::HashMap;

use crate::util::{is_stopword, tokenize, top_keywords};

pub const EMBEDDING_DIM: usize = 64;
pub const SEMANTIC_TEXT_BYTES: usize = 2048;

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Deterministic, fully local hashed semantic embedding. No model download,
/// no network access, no external service.
pub fn embed_text(text: &str) -> Vec<f32> {
    let mut vec = vec![0.0f32; EMBEDDING_DIM];
    let tokens = tokenize(text);
    if tokens.is_empty() {
        return vec;
    }
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for t in &tokens {
        if is_stopword(t) {
            continue;
        }
        *counts.entry(t.as_str()).or_insert(0) += 1;
    }
    for (tok, count) in counts {
        let h = fnv1a64(tok.as_bytes());
        let dim = (h as usize) % EMBEDDING_DIM;
        let sign = if (h >> 63) & 1 == 0 { 1.0 } else { -1.0 };
        let len_boost = 1.0 + ((tok.chars().count() as f32).ln_1p() * 0.15);
        let tf = 1.0 + (count as f32).ln();
        vec[dim] += sign * tf * len_boost;
    }
    normalize(&mut vec);
    vec
}

fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na <= 1e-12 || nb <= 1e-12 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

pub fn semantic_text(text: &str) -> &str {
    if text.len() <= SEMANTIC_TEXT_BYTES {
        return text;
    }
    let mut end = SEMANTIC_TEXT_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub fn extract_keywords(text: &str, limit: usize) -> Vec<String> {
    top_keywords(text, limit)
}

pub fn embedding_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

pub fn embedding_from_bytes(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn minhash_to_bytes(v: &[u64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 8);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

pub fn minhash_from_bytes(bytes: &[u8]) -> Vec<u64> {
    bytes
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_embedding_groups_related_text() {
        let a = embed_text("neural network training loss curve on imagenet dataset with learning rate schedule");
        let b = embed_text("training loss curve for imagenet neural network learning rate schedule");
        let c = embed_text("quarterly tax invoice and payroll spreadsheet for the accounting department");
        assert!(cosine_similarity(&a, &b) > cosine_similarity(&a, &c));
        assert!(cosine_similarity(&a, &b) > 0.5);
    }

    #[test]
    fn embedding_roundtrip() {
        let v = embed_text("lineagefs optical light table");
        let b = embedding_to_bytes(&v);
        assert_eq!(v, embedding_from_bytes(&b));
    }
}
