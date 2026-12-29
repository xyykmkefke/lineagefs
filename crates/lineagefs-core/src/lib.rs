pub mod analyzer;
pub mod chunking;
pub mod container;
pub mod embedding;
pub mod filter;
pub mod layout;
pub mod lineage;
pub mod model;
pub mod thumbnail;
pub mod util;

pub use analyzer::{analyze_file, analyzer_timings, canonical_display_path, collect_files_pruned, AnalyzeError};
pub use chunking::{
    chunk_hashes, content_overlap, minhash_lsh_keys, minhash_signature, minhash_similarity,
    normalize_stem, stem_similarity, MINHASH_HASHES,
};
pub use container::{unpack_bytes, unpack_file, ContainerError};
pub use embedding::{
    cosine_similarity, embed_text, embedding_from_bytes, embedding_to_bytes, extract_keywords,
};
pub use filter::{is_ignored_dir_name, is_ignored_file_name, should_ignore_path};
pub use layout::{
    allocate_new_island_centroid, best_island_for_file, compute_island_radius, dbscan_islands,
    island_bounds, laguerre_voronoi, layout_files_in_islands, place_one_in_island, resolve_overlaps,
    stress_majorization, update_boundaries, update_boundaries_for, LayoutConfig, CARD_GAP, CARD_H,
    CARD_W, ISLAND_PADDING,
};
pub use lineage::{
    infer_all, infer_explicit_references, infer_semantic_affinity, infer_temporal_derivations,
    infer_version_stacks, resolve_reference, scan_references, InferenceResult, ReferenceHit,
    SEMANTIC_THRESHOLD, TEMPORAL_WINDOW_MS,
};
pub use model::*;
pub use util::{
    blake3_file, blake3_hex, constant_time_eq, extension_lower, file_name, file_stem, now_ms,
    random_token, sha256_file, sha256_hex, truncate_chars, write_atomic,
};
