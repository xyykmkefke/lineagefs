use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use lineagefs_core::chunking::{minhash_lsh_keys, normalize_stem};
use lineagefs_core::embedding::cosine_similarity;
use lineagefs_core::layout::{
    allocate_new_island_centroid, compute_island_radius, dbscan_islands, layout_files_in_islands,
    place_one_in_island, resolve_overlaps, update_boundaries, update_boundaries_for, LayoutConfig,
    CARD_H, CARD_W, ISLAND_PADDING,
};
use lineagefs_core::lineage::{
    infer_all, infer_temporal_derivations, infer_version_stacks, scan_references,
    resolve_reference, TEMPORAL_WINDOW_MS,
};
use lineagefs_core::model::{
    ClusterIsland, FileAnalysis, FileFeatures, FileId, FileMeta, FileNode, GpuCardInstance,
    IslandId, LineageEdge, RelationType, ScanStats, StackId, VersionStack,
};
use lineagefs_core::thumbnail::tile_uv_rect;
use lineagefs_core::filter::should_ignore_path;
use lineagefs_core::util::{
    file_stem, is_reference_source_extension, normalize_path_key, path_components_keywords,
};
use lineagefs_core::{analyze_file, extract_keywords};
use lineagefs_store::Store;

pub const ATLAS_TILE_LIMIT: u32 = 4096;

#[derive(Debug, Clone)]
pub struct ScanOutcome {
    pub files: Vec<FileNode>,
    pub features: Vec<FileFeatures>,
    pub stacks: Vec<VersionStack>,
    pub edges: Vec<LineageEdge>,
    pub islands: Vec<ClusterIsland>,
    pub stats: ScanStats,
}

#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    pub upserted_files: Vec<FileNode>,
    pub removed_file_ids: Vec<FileId>,
    pub upserted_islands: Vec<ClusterIsland>,
    pub removed_island_ids: Vec<IslandId>,
    pub upserted_stacks: Vec<VersionStack>,
    pub removed_stack_ids: Vec<StackId>,
    pub added_edges: Vec<LineageEdge>,
    pub removed_edge_ids: Vec<u64>,
    pub duration_ms: u64,
}

struct StackChanges {
    removed_stack_ids: Vec<StackId>,
    upserted_stacks: Vec<VersionStack>,
    removed_edge_ids: Vec<u64>,
    added_edges: Vec<LineageEdge>,
    changed_file_ids: HashSet<FileId>,
}

struct EdgeChanges {
    removed_edge_ids: Vec<u64>,
    added_edges: Vec<LineageEdge>,
}

struct IslandChanges {
    removed_island_ids: Vec<IslandId>,
    upserted_islands: Vec<ClusterIsland>,
    changed_file_ids: HashSet<FileId>,
}

pub struct GraphEngine {
    pub files: HashMap<FileId, FileNode>,
    pub features: HashMap<FileId, FileFeatures>,
    pub stacks: HashMap<StackId, VersionStack>,
    pub edges: HashMap<u64, LineageEdge>,
    pub islands: HashMap<IslandId, ClusterIsland>,
    pub cfg: LayoutConfig,
    pub next_file_id: FileId,
    pub next_stack_id: StackId,
    pub next_island_id: IslandId,
    pub next_edge_id: u64,
    path_to_id: HashMap<String, FileId>,
    name_to_ids: HashMap<String, Vec<FileId>>,
    stem_index: HashMap<(String, String), Vec<FileId>>,
    chunk_index: HashMap<u64, Vec<FileId>>,
    lsh_index: HashMap<u64, Vec<FileId>>,
    token_index: HashMap<String, Vec<FileId>>,
    file_tokens: HashMap<FileId, Vec<String>>,
    pair_index: HashMap<(FileId, FileId), u64>,
    island_members: HashMap<IslandId, HashSet<FileId>>,
    island_positions: HashMap<IslandId, Vec<(f64, f64)>>,
    ref_name_index: HashMap<String, HashSet<FileId>>,
    source_ref_names: HashMap<FileId, HashSet<String>>,
}

impl GraphEngine {
    pub fn empty(cfg: LayoutConfig) -> Self {
        Self {
            files: HashMap::new(),
            features: HashMap::new(),
            stacks: HashMap::new(),
            edges: HashMap::new(),
            islands: HashMap::new(),
            cfg,
            next_file_id: 1,
            next_stack_id: 1,
            next_island_id: 1,
            next_edge_id: 1,
            path_to_id: HashMap::new(),
            name_to_ids: HashMap::new(),
            stem_index: HashMap::new(),
            chunk_index: HashMap::new(),
            lsh_index: HashMap::new(),
            token_index: HashMap::new(),
            file_tokens: HashMap::new(),
            pair_index: HashMap::new(),
            island_members: HashMap::new(),
            island_positions: HashMap::new(),
            ref_name_index: HashMap::new(),
            source_ref_names: HashMap::new(),
        }
    }

    pub fn from_parts(
        files: Vec<FileNode>,
        features: Vec<FileFeatures>,
        stacks: Vec<VersionStack>,
        edges: Vec<LineageEdge>,
        islands: Vec<ClusterIsland>,
        cfg: LayoutConfig,
    ) -> Self {
        let mut engine = Self::empty(cfg);
        for f in files {
            engine.next_file_id = engine.next_file_id.max(f.id + 1);
            engine.files.insert(f.id, f);
        }
        for feat in features {
            engine.features.insert(feat.file_id, feat);
        }
        for s in stacks {
            engine.next_stack_id = engine.next_stack_id.max(s.id + 1);
            engine.stacks.insert(s.id, s);
        }
        for e in edges {
            engine.next_edge_id = engine.next_edge_id.max(e.edge_id + 1);
            engine.pair_index.insert((e.source_file_id, e.target_file_id), e.edge_id);
            engine.edges.insert(e.edge_id, e);
        }
        for isl in islands {
            engine.next_island_id = engine.next_island_id.max(isl.id + 1);
            engine.island_members.entry(isl.id).or_default();
            engine.island_positions.entry(isl.id).or_default();
            engine.islands.insert(isl.id, isl);
        }
        let file_ids: Vec<FileId> = engine.files.keys().copied().collect();
        for id in file_ids {
            let node = engine.files.get(&id).cloned().unwrap();
            let feat = engine.features.get(&id).cloned().unwrap_or_default();
            engine.add_content_indexes(&node, &feat);
            engine.island_members.entry(node.island_id).or_default().insert(id);
            engine.island_positions.entry(node.island_id).or_default().push((node.pos_x, node.pos_y));
        }
        let source_ids: Vec<FileId> = engine
            .files
            .values()
            .filter(|f| is_reference_source_extension(&f.extension))
            .map(|f| f.id)
            .collect();
        for sid in source_ids {
            engine.update_source_refs(sid);
        }
        engine
    }

    pub fn load_from_store(store: &Store, cfg: LayoutConfig) -> Result<Self> {
        let files = store.list_files()?;
        let features: Vec<FileFeatures> = store.list_features_map()?.into_values().collect();
        let stacks = store.list_stacks()?;
        let edges = store.list_edges()?;
        let islands = store.list_islands()?;
        Ok(Self::from_parts(files, features, stacks, edges, islands, cfg))
    }

    pub fn build_from_analyses(
        analyses: Vec<FileAnalysis>,
        store: &Store,
        cfg: LayoutConfig,
        duration_ms: u64,
        bytes_read: u64,
        errors: usize,
    ) -> Result<ScanOutcome> {
        let mut nodes: Vec<FileNode> = Vec::with_capacity(analyses.len());
        let mut features_vec: Vec<FileFeatures> = Vec::with_capacity(analyses.len());
        let mut features_map: HashMap<FileId, FileFeatures> = HashMap::with_capacity(analyses.len());
        let mut id = 1u64;
        for analysis in analyses {
            let node = analysis.clone().into_node(id, 0, 0.0, 0.0);
            let feat = analysis.into_features(id);
            features_map.insert(id, feat.clone());
            features_vec.push(feat);
            nodes.push(node);
            id += 1;
        }
        let t_infer = Instant::now();
        let inference = infer_all(&nodes, &features_map, 1, 1);
        eprintln!("[engine] infer_all {} ms ({} edges, {} stacks)", t_infer.elapsed().as_millis(), inference.edges.len(), inference.stacks.len());
        for node in &mut nodes {
            node.version_stack_id = inference.stack_assignments.get(&node.id).copied();
        }
        let t_db = Instant::now();
        let (mut islands, assignments) = dbscan_islands(&nodes, &features_map, &inference.edges, 1, cfg);
        eprintln!("[engine] dbscan {} ms ({} islands)", t_db.elapsed().as_millis(), islands.len());
        for node in &mut nodes {
            node.island_id = assignments.get(&node.id).copied().unwrap_or(0);
        }
        let t_layout = Instant::now();
        layout_files_in_islands(&mut nodes, &mut islands, cfg);
        eprintln!("[engine] layout_files {} ms", t_layout.elapsed().as_millis());
        let t_bound = Instant::now();
        update_boundaries(&mut islands);
        eprintln!("[engine] boundaries {} ms", t_bound.elapsed().as_millis());
        let t_store = Instant::now();
        store.replace_graph(&nodes, &features_vec, &inference.stacks, &inference.edges, &islands)?;
        eprintln!("[engine] store.replace_graph {} ms", t_store.elapsed().as_millis());
        let stats = ScanStats {
            files: nodes.len(),
            islands: islands.len(),
            stacks: inference.stacks.len(),
            edges: inference.edges.len(),
            duration_ms,
            bytes_read,
            unpacked_files: nodes
                .iter()
                .filter(|n| matches!(n.kind, lineagefs_core::model::FileKind::Document | lineagefs_core::model::FileKind::Spreadsheet | lineagefs_core::model::FileKind::Presentation | lineagefs_core::model::FileKind::Pdf | lineagefs_core::model::FileKind::Ebook))
                .count(),
            errors,
        };
        Ok(ScanOutcome {
            files: nodes,
            features: features_vec,
            stacks: inference.stacks,
            edges: inference.edges,
            islands,
            stats,
        })
    }

    fn stem_key_of(file: &FileNode) -> (String, String) {
        (
            file.extension.to_ascii_lowercase(),
            normalize_stem(&file_stem(std::path::Path::new(&file.file_name))),
        )
    }

    fn tokens_for(file: &FileNode, feat: &FileFeatures) -> Vec<String> {
        let mut kws = if feat.keywords.is_empty() {
            extract_keywords(&feat.text_excerpt, 10)
        } else {
            feat.keywords.iter().take(10).cloned().collect()
        };
        for k in path_components_keywords(&file.absolute_path).into_iter().take(4) {
            if !kws.contains(&k) {
                kws.push(k);
            }
        }
        kws.truncate(10);
        kws
    }

    fn add_content_indexes(&mut self, node: &FileNode, feat: &FileFeatures) {
        let key = normalize_path_key(&node.absolute_path);
        self.path_to_id.insert(key, node.id);
        self.name_to_ids
            .entry(node.file_name.to_lowercase())
            .or_default()
            .push(node.id);
        self.stem_index
            .entry(Self::stem_key_of(node))
            .or_default()
            .push(node.id);
        let mut seen_chunks: HashSet<u64> = HashSet::new();
        for h in &node.cdc_chunk_hashes {
            if seen_chunks.insert(*h) {
                self.chunk_index.entry(*h).or_default().push(node.id);
            }
        }
        if feat.minhash.len() >= 8 {
            for key in minhash_lsh_keys(&feat.minhash, 8) {
                self.lsh_index.entry(key).or_default().push(node.id);
            }
        }
        let tokens = Self::tokens_for(node, feat);
        for t in &tokens {
            self.token_index.entry(t.clone()).or_default().push(node.id);
        }
        self.file_tokens.insert(node.id, tokens);
    }

    fn remove_content_indexes(&mut self, node: &FileNode, feat: &FileFeatures) {
        let key = normalize_path_key(&node.absolute_path);
        self.path_to_id.remove(&key);
        if let Some(ids) = self.name_to_ids.get_mut(&node.file_name.to_lowercase()) {
            ids.retain(|id| *id != node.id);
            if ids.is_empty() {
                self.name_to_ids.remove(&node.file_name.to_lowercase());
            }
        }
        if let Some(ids) = self.stem_index.get_mut(&Self::stem_key_of(node)) {
            ids.retain(|id| *id != node.id);
        }
        for h in &node.cdc_chunk_hashes {
            if let Some(ids) = self.chunk_index.get_mut(h) {
                ids.retain(|id| *id != node.id);
            }
        }
        if feat.minhash.len() >= 8 {
            for key in minhash_lsh_keys(&feat.minhash, 8) {
                if let Some(ids) = self.lsh_index.get_mut(&key) {
                    ids.retain(|id| *id != node.id);
                }
            }
        }
        if let Some(tokens) = self.file_tokens.remove(&node.id) {
            for t in tokens {
                if let Some(ids) = self.token_index.get_mut(&t) {
                    ids.retain(|id| *id != node.id);
                }
            }
        }
        if let Some(names) = self.source_ref_names.remove(&node.id) {
            for name in names {
                if let Some(sources) = self.ref_name_index.get_mut(&name) {
                    sources.remove(&node.id);
                }
            }
        }
    }

    fn update_source_refs(&mut self, source_id: FileId) {
        if let Some(old) = self.source_ref_names.remove(&source_id) {
            for name in old {
                if let Some(sources) = self.ref_name_index.get_mut(&name) {
                    sources.remove(&source_id);
                }
            }
        }
        let Some(file) = self.files.get(&source_id) else { return };
        if !is_reference_source_extension(&file.extension) {
            return;
        }
        let Some(feat) = self.features.get(&source_id) else { return };
        if feat.text_excerpt.trim().is_empty() {
            return;
        }
        let hits = scan_references(&feat.text_excerpt, &file.extension);
        let mut names: HashSet<String> = HashSet::new();
        for hit in hits {
            let cleaned = hit.raw.replace('\\', "/");
            if let Some(base) = cleaned.rsplit('/').next() {
                let base = base.split(['?', '#']).next().unwrap_or(base).trim().to_lowercase();
                if !base.is_empty() {
                    names.insert(base);
                }
            }
        }
        for name in &names {
            self.ref_name_index.entry(name.clone()).or_default().insert(source_id);
        }
        self.source_ref_names.insert(source_id, names);
    }

    fn add_edge(&mut self, mut edge: LineageEdge) -> Option<LineageEdge> {
        if edge.source_file_id == edge.target_file_id {
            return None;
        }
        let pair = (edge.source_file_id, edge.target_file_id);
        if let Some(existing_id) = self.pair_index.get(&pair).copied() {
            let existing = self.edges.get(&existing_id)?;
            let new_priority = edge_priority(edge.relation_type);
            let old_priority = edge_priority(existing.relation_type);
            let replace = new_priority > old_priority
                || (new_priority == old_priority && edge.confidence > existing.confidence + 1e-4);
            if !replace {
                return None;
            }
            self.remove_edge(existing_id);
        }
        if edge.edge_id == 0 {
            edge.edge_id = self.next_edge_id;
        }
        self.next_edge_id = self.next_edge_id.max(edge.edge_id + 1);
        self.pair_index.insert(pair, edge.edge_id);
        self.edges.insert(edge.edge_id, edge.clone());
        Some(edge)
    }

    fn remove_edge(&mut self, edge_id: u64) -> Option<LineageEdge> {
        let edge = self.edges.remove(&edge_id)?;
        let pair = (edge.source_file_id, edge.target_file_id);
        if self.pair_index.get(&pair) == Some(&edge_id) {
            self.pair_index.remove(&pair);
        }
        Some(edge)
    }

    /// Incremental update for a debounced batch of changed paths.
    pub fn apply_changes(&mut self, store: &Store, paths: &[PathBuf]) -> Result<ChangeSet> {
        let started = Instant::now();
        let mut removed_nodes: Vec<FileNode> = Vec::new();
        let mut new_ids: Vec<FileId> = Vec::new();
        let mut updated_ids: Vec<FileId> = Vec::new();
        let mut changed_names: Vec<String> = Vec::new();
        let mut affected_ids: HashSet<FileId> = HashSet::new();

        for path in paths {
            let canonical = if path.exists() {
                PathBuf::from(lineagefs_core::canonical_display_path(path))
            } else {
                path.clone()
            };
            let key = normalize_path_key(&canonical.to_string_lossy());
            let existing = self.path_to_id.get(&key).copied();
            let exists = canonical.exists() && !should_ignore_path(&canonical);
            if exists {
                match analyze_file(&canonical) {
                    Ok(analysis) => {
                        let id = existing.unwrap_or_else(|| {
                            let id = self.next_file_id;
                            self.next_file_id += 1;
                            id
                        });
                        let old = existing.and_then(|id| self.files.get(&id).cloned());
                        let (island_id, pos_x, pos_y, pinned, stack_id, archived) = old
                            .as_ref()
                            .map(|o| (o.island_id, o.pos_x, o.pos_y, o.is_pinned, o.version_stack_id, o.archived))
                            .unwrap_or((0, 0.0, 0.0, false, None, false));
                        let mut node = analysis.clone().into_node(id, island_id, pos_x, pos_y);
                        node.is_pinned = pinned;
                        node.version_stack_id = stack_id;
                        node.archived = archived;
                        let feat = analysis.into_features(id);
                        if let Some(old_node) = &old {
                            let old_feat = self.features.get(&id).cloned().unwrap_or_default();
                            self.remove_content_indexes(old_node, &old_feat);
                            changed_names.push(old_node.file_name.to_lowercase());
                        }
                        self.add_content_indexes(&node, &feat);
                        self.files.insert(id, node.clone());
                        self.features.insert(id, feat);
                        affected_ids.insert(id);
                        if existing.is_some() {
                            updated_ids.push(id);
                        } else {
                            new_ids.push(id);
                        }
                        changed_names.push(node.file_name.to_lowercase());
                    }
                    Err(_) => {}
                }
            } else if let Some(id) = existing {
                if let Some(old) = self.files.remove(&id) {
                    let old_feat = self.features.remove(&id).unwrap_or_default();
                    self.remove_content_indexes(&old, &old_feat);
                    changed_names.push(old.file_name.to_lowercase());
                    removed_nodes.push(old);
                    affected_ids.insert(id);
                }
            }
        }

        if affected_ids.is_empty() && removed_nodes.is_empty() {
            return Ok(ChangeSet {
                duration_ms: started.elapsed().as_millis() as u64,
                ..Default::default()
            });
        }

        let stack_changes = self.rebuild_stacks_for(&affected_ids, &removed_nodes)?;
        let edge_changes = self.rebuild_edges_for(&affected_ids, &changed_names)?;
        let island_changes = self.update_islands_for(&removed_nodes, &new_ids)?;

        // Persist in a consistent order.
        for node in &removed_nodes {
            store.delete_file(node.id)?;
        }
        for sid in &stack_changes.removed_stack_ids {
            store.delete_stack(*sid)?;
        }
        let mut files_to_upsert: HashSet<FileId> = HashSet::new();
        files_to_upsert.extend(affected_ids.iter().copied());
        files_to_upsert.extend(stack_changes.changed_file_ids.iter().copied());
        files_to_upsert.extend(island_changes.changed_file_ids.iter().copied());
        let mut upserted_files = Vec::new();
        for id in &files_to_upsert {
            if let Some(node) = self.files.get(id) {
                let feat = self.features.get(id).cloned().unwrap_or_default();
                store.upsert_file(node, &feat)?;
                upserted_files.push(node.clone());
            }
        }
        for stack in &stack_changes.upserted_stacks {
            store.upsert_stack(stack)?;
        }
        for eid in &stack_changes.removed_edge_ids {
            store.delete_edge(*eid)?;
        }
        for eid in &edge_changes.removed_edge_ids {
            store.delete_edge(*eid)?;
        }
        for edge in &stack_changes.added_edges {
            store.insert_edge(edge)?;
        }
        for edge in &edge_changes.added_edges {
            store.insert_edge(edge)?;
        }
        for iid in &island_changes.removed_island_ids {
            store.delete_island(*iid)?;
        }
        for isl in &island_changes.upserted_islands {
            store.upsert_island(isl)?;
        }

        let mut removed_file_ids: Vec<FileId> = removed_nodes.iter().map(|n| n.id).collect();
        removed_file_ids.sort_unstable();
        let mut removed_stack_ids = stack_changes.removed_stack_ids.clone();
        removed_stack_ids.sort_unstable();
        let mut removed_edge_ids = edge_changes.removed_edge_ids.clone();
        removed_edge_ids.sort_unstable();
        let mut removed_island_ids = island_changes.removed_island_ids.clone();
        removed_island_ids.sort_unstable();

        Ok(ChangeSet {
            upserted_files,
            removed_file_ids,
            upserted_islands: island_changes.upserted_islands,
            removed_island_ids,
            upserted_stacks: stack_changes.upserted_stacks,
            removed_stack_ids,
            added_edges: edge_changes.added_edges,
            removed_edge_ids,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn rebuild_stacks_for(
        &mut self,
        affected: &HashSet<FileId>,
        removed_nodes: &[FileNode],
    ) -> Result<StackChanges> {
        let mut candidates: HashSet<FileId> = affected.clone();
        let mut stack_ids: HashSet<StackId> = HashSet::new();
        for id in affected {
            if let Some(f) = self.files.get(id) {
                if let Some(sid) = f.version_stack_id {
                    stack_ids.insert(sid);
                }
                if let Some(group) = self.stem_index.get(&Self::stem_key_of(f)) {
                    candidates.extend(group.iter().copied().take(64));
                }
                for h in &f.cdc_chunk_hashes {
                    if let Some(ids) = self.chunk_index.get(h) {
                        candidates.extend(ids.iter().copied().take(64));
                    }
                }
                if let Some(feat) = self.features.get(id) {
                    if feat.minhash.len() >= 8 {
                        for key in minhash_lsh_keys(&feat.minhash, 8) {
                            if let Some(ids) = self.lsh_index.get(&key) {
                                candidates.extend(ids.iter().copied().take(48));
                            }
                        }
                    }
                }
            }
        }
        for old in removed_nodes {
            if let Some(sid) = old.version_stack_id {
                stack_ids.insert(sid);
            }
        }
        // Expand to all members of any stack touched by a candidate.
        let mut expanded = true;
        while expanded {
            expanded = false;
            let current: Vec<FileId> = candidates.iter().copied().collect();
            for id in current {
                if let Some(sid) = self.files.get(&id).and_then(|f| f.version_stack_id) {
                    if stack_ids.insert(sid) {
                        expanded = true;
                    }
                }
            }
            for sid in stack_ids.clone() {
                if let Some(st) = self.stacks.get(&sid) {
                    for mid in &st.member_file_ids {
                        if candidates.insert(*mid) {
                            expanded = true;
                        }
                    }
                }
            }
        }
        let mut removed_stack_ids = Vec::new();
        let mut removed_edge_ids = Vec::new();
        for sid in &stack_ids {
            if let Some(st) = self.stacks.remove(sid) {
                for mid in &st.member_file_ids {
                    if let Some(f) = self.files.get_mut(mid) {
                        f.version_stack_id = None;
                    }
                }
                removed_stack_ids.push(*sid);
            }
        }
        // Remove old version-evolution edges touching candidates.
        let old_version_edges: Vec<u64> = self
            .edges
            .values()
            .filter(|e| {
                e.relation_type == RelationType::VersionEvolution
                    && (candidates.contains(&e.source_file_id) || candidates.contains(&e.target_file_id))
            })
            .map(|e| e.edge_id)
            .collect();
        for eid in old_version_edges {
            if self.remove_edge(eid).is_some() {
                removed_edge_ids.push(eid);
            }
        }
        let subset_files: Vec<FileNode> = candidates
            .iter()
            .filter_map(|id| self.files.get(id).cloned())
            .collect();
        let subset_features: HashMap<FileId, FileFeatures> = candidates
            .iter()
            .filter_map(|id| self.features.get(id).map(|f| (*id, f.clone())))
            .collect();
        let (new_stacks, assignments, version_edges) = infer_version_stacks(
            &subset_files,
            &subset_features,
            self.next_stack_id,
            self.next_edge_id,
        );
        let mut upserted_stacks = Vec::new();
        let mut added_edges = Vec::new();
        for st in &new_stacks {
            self.next_stack_id = self.next_stack_id.max(st.id + 1);
            for mid in &st.member_file_ids {
                if let Some(f) = self.files.get_mut(mid) {
                    f.version_stack_id = Some(st.id);
                }
            }
            self.stacks.insert(st.id, st.clone());
            upserted_stacks.push(st.clone());
        }
        for mut e in version_edges {
            self.next_edge_id = self.next_edge_id.max(e.edge_id + 1);
            if let Some(added) = self.add_edge(e.clone()) {
                added_edges.push(added);
            }
            e.edge_id = 0;
        }
        let mut changed_file_ids: HashSet<FileId> = candidates;
        changed_file_ids.extend(assignments.keys().copied());
        Ok(StackChanges {
            removed_stack_ids,
            upserted_stacks,
            removed_edge_ids,
            added_edges,
            changed_file_ids,
        })
    }

    fn rebuild_edges_for(
        &mut self,
        affected: &HashSet<FileId>,
        changed_names: &[String],
    ) -> Result<EdgeChanges> {
        let mut edge_affected: HashSet<FileId> = affected.clone();
        for name in changed_names {
            if let Some(sources) = self.ref_name_index.get(name) {
                edge_affected.extend(sources.iter().copied());
            }
        }
        let mut removed_edge_ids = Vec::new();
        let to_remove: Vec<u64> = self
            .edges
            .values()
            .filter(|e| {
                e.relation_type != RelationType::VersionEvolution
                    && (edge_affected.contains(&e.source_file_id) || edge_affected.contains(&e.target_file_id))
            })
            .map(|e| e.edge_id)
            .collect();
        for eid in to_remove {
            if self.remove_edge(eid).is_some() {
                removed_edge_ids.push(eid);
            }
        }
        let mut added_edges = Vec::new();

        // Explicit references from affected sources.
        let sources: Vec<FileId> = edge_affected
            .iter()
            .filter(|id| {
                self.files
                    .get(id)
                    .map(|f| is_reference_source_extension(&f.extension))
                    .unwrap_or(false)
            })
            .copied()
            .collect();
        for sid in &sources {
            self.update_source_refs(*sid);
        }
        for sid in &sources {
            let Some(file) = self.files.get(sid).cloned() else { continue };
            let Some(feat) = self.features.get(sid).cloned() else { continue };
            if feat.text_excerpt.trim().is_empty() {
                continue;
            }
            let hits = scan_references(&feat.text_excerpt, &file.extension);
            let mut seen_targets: HashSet<FileId> = HashSet::new();
            for hit in hits {
                let targets = resolve_reference(&file.absolute_path, &hit.raw, &self.path_to_id, &self.name_to_ids);
                for target in targets {
                    if target == *sid || !seen_targets.insert(target) {
                        continue;
                    }
                    let edge = LineageEdge {
                        edge_id: 0,
                        source_file_id: *sid,
                        target_file_id: target,
                        relation_type: RelationType::ExplicitReference,
                        confidence: 0.95,
                        evidence_detail: format!("第 {} 行引用 {}", hit.line, hit.raw),
                    };
                    if let Some(added) = self.add_edge(edge) {
                        added_edges.push(added);
                    }
                    if seen_targets.len() >= 64 {
                        break;
                    }
                }
            }
        }

        // Temporal derivations around affected files.
        let times: Vec<i64> = edge_affected
            .iter()
            .filter_map(|id| self.files.get(id).map(|f| f.modified_at_ms))
            .collect();
        let mut temporal_candidates: HashSet<FileId> = edge_affected.clone();
        if !times.is_empty() {
            for f in self.files.values() {
                if times.iter().any(|t| (f.modified_at_ms - *t).abs() <= TEMPORAL_WINDOW_MS) {
                    temporal_candidates.insert(f.id);
                }
            }
        }
        let subset_files: Vec<FileNode> = temporal_candidates
            .iter()
            .filter_map(|id| self.files.get(id).cloned())
            .collect();
        let existing_pairs: HashSet<(FileId, FileId)> = self.pair_index.keys().copied().collect();
        let temporal_edges = infer_temporal_derivations(&subset_files, 0, &existing_pairs);
        for mut e in temporal_edges {
            e.edge_id = 0;
            if let Some(added) = self.add_edge(e) {
                added_edges.push(added);
            }
        }

        // Semantic affinity for affected files.
        let max_df = (self.files.len() / 20).max(64);
        for id in &edge_affected {
            let Some(file) = self.files.get(id).cloned() else { continue };
            if !lineagefs_core::lineage::is_semantic_document(file.kind) {
                continue;
            }
            let Some(fa) = self.features.get(id).cloned() else { continue };
            if fa.embedding.is_empty() {
                continue;
            }
            let Some(tokens) = self.file_tokens.get(id).cloned() else { continue };
            if tokens.is_empty() {
                continue;
            }
            let mut cand_counts: HashMap<FileId, u32> = HashMap::new();
            for tok in &tokens {
                if let Some(ids) = self.token_index.get(tok) {
                    if ids.len() > max_df {
                        continue;
                    }
                    for &other in ids {
                        if other != *id {
                            *cand_counts.entry(other).or_insert(0) += 1;
                        }
                    }
                }
            }
            let mut cands: Vec<(FileId, u32)> = cand_counts.into_iter().filter(|(_, c)| *c >= 2).collect();
            cands.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            cands.truncate(24);
            let mut added = 0;
            for (other_id, _) in cands {
                let Some(other) = self.files.get(&other_id).cloned() else { continue };
                let Some(fb) = self.features.get(&other_id) else { continue };
                let sim = cosine_similarity(&fa.embedding, &fb.embedding);
                if sim < lineagefs_core::lineage::SEMANTIC_THRESHOLD {
                    continue;
                }
                let (src, dst) = if (file.modified_at_ms, file.id) <= (other.modified_at_ms, other.id) {
                    (file.id, other.id)
                } else {
                    (other.id, file.id)
                };
                let edge = LineageEdge {
                    edge_id: 0,
                    source_file_id: src,
                    target_file_id: dst,
                    relation_type: RelationType::SemanticAffinity,
                    confidence: (sim * 0.9).clamp(0.55, 0.9),
                    evidence_detail: format!("本地语义余弦 {:.2} · 关键词 {}", sim, tokens.iter().take(3).cloned().collect::<Vec<_>>().join(", ")),
                };
                if let Some(added_edge) = self.add_edge(edge) {
                    added_edges.push(added_edge);
                    added += 1;
                    if added >= 3 {
                        break;
                    }
                }
            }
        }

        Ok(EdgeChanges {
            removed_edge_ids,
            added_edges,
        })
    }

    fn update_islands_for(
        &mut self,
        removed_nodes: &[FileNode],
        new_ids: &[FileId],
    ) -> Result<IslandChanges> {
        let mut affected_islands: HashSet<IslandId> = HashSet::new();
        let mut new_island_ids: HashSet<IslandId> = HashSet::new();
        let mut removed_island_ids = Vec::new();
        let mut changed_file_ids: HashSet<FileId> = HashSet::new();

        for old in removed_nodes {
            let iid = old.island_id;
            if let Some(members) = self.island_members.get_mut(&iid) {
                members.remove(&old.id);
            }
            affected_islands.insert(iid);
            if let Some(isl) = self.islands.get_mut(&iid) {
                isl.member_count = isl.member_count.saturating_sub(1);
            }
        }
        // Remove empty islands.
        let empty: Vec<IslandId> = self
            .islands
            .iter()
            .filter(|(id, isl)| isl.member_count == 0 || self.island_members.get(*id).map(|m| m.is_empty()).unwrap_or(true))
            .map(|(id, _)| *id)
            .collect();
        for iid in empty {
            self.islands.remove(&iid);
            self.island_members.remove(&iid);
            self.island_positions.remove(&iid);
            affected_islands.remove(&iid);
            removed_island_ids.push(iid);
        }

        if !new_ids.is_empty() {
            let profiles = self.build_island_profiles();
            for id in new_ids {
                let Some(file) = self.files.get(id).cloned() else { continue };
                let chosen = self
                    .best_island_with_profiles(&file, &profiles)
                    .filter(|iid| self.islands.contains_key(iid));
                let iid = match chosen {
                    Some(iid) => iid,
                    None => {
                        let iid = self.next_island_id;
                        self.next_island_id += 1;
                        new_island_ids.insert(iid);
                        let initial_radius = self.cfg.island_min_radius;
                        let existing: Vec<ClusterIsland> = self.islands.values().cloned().collect();
                        let (cx, cy) = allocate_new_island_centroid(&existing, initial_radius, ISLAND_PADDING);
                        let stem = file_stem(std::path::Path::new(&file.file_name));
                        let keywords = self
                            .features
                            .get(id)
                            .map(|f| f.keywords.iter().take(5).cloned().collect::<Vec<_>>())
                            .unwrap_or_default();
                        let title = if keywords.is_empty() {
                            format!("{} · 1 个文件", stem)
                        } else {
                            format!("{} · 1 个文件", keywords.iter().take(2).cloned().collect::<Vec<_>>().join(" / "))
                        };
                        let isl = ClusterIsland {
                            id: iid,
                            inferred_title: title,
                            centroid_x: cx,
                            centroid_y: cy,
                            bounding_radius: initial_radius,
                            is_pinned: false,
                            boundary_polygon: Vec::new(),
                            member_count: 0,
                            keywords,
                        };
                        self.islands.insert(iid, isl);
                        self.island_members.entry(iid).or_default();
                        self.island_positions.entry(iid).or_default();
                        iid
                    }
                };
                let (cx, cy) = {
                    let isl = self.islands.get(&iid).unwrap();
                    (isl.centroid_x, isl.centroid_y)
                };
                let existing_positions = self.island_positions.get(&iid).cloned().unwrap_or_default();
                let (x, y) = place_one_in_island((cx, cy), &existing_positions, existing_positions.len() + 1, self.cfg);
                if let Some(f) = self.files.get_mut(id) {
                    f.island_id = iid;
                    f.pos_x = x;
                    f.pos_y = y;
                }
                self.island_members.entry(iid).or_default().insert(*id);
                self.island_positions.entry(iid).or_default().push((x, y));
                let positions = self.island_positions.get(&iid).cloned().unwrap_or_default();
                let radius = compute_island_radius((cx, cy), &positions, self.cfg);
                if let Some(isl) = self.islands.get_mut(&iid) {
                    isl.member_count = self.island_members.get(&iid).map(|m| m.len() as u32).unwrap_or(isl.member_count + 1);
                    isl.bounding_radius = isl.bounding_radius.max(radius);
                }
                affected_islands.insert(iid);
                changed_file_ids.insert(*id);
            }
        }

        // Local relaxation if any island circles overlap.
        let mut islands_vec: Vec<ClusterIsland> = self.islands.values().cloned().collect();
        islands_vec.sort_by_key(|i| i.id);
        let overlaps = islands_vec.iter().enumerate().any(|(i, a)| {
            islands_vec[(i + 1)..].iter().any(|b| {
                let d = ((a.centroid_x - b.centroid_x).powi(2) + (a.centroid_y - b.centroid_y).powi(2)).sqrt();
                d < a.bounding_radius + b.bounding_radius + ISLAND_PADDING
            })
        });
        if overlaps && !new_island_ids.is_empty() {
            let original_pinned: HashMap<IslandId, bool> =
                islands_vec.iter().map(|i| (i.id, i.is_pinned)).collect();
            for isl in islands_vec.iter_mut() {
                if !new_island_ids.contains(&isl.id) {
                    isl.is_pinned = true;
                }
            }
            resolve_overlaps(&mut islands_vec, ISLAND_PADDING, self.cfg.relax_iterations);
            for isl in islands_vec.iter_mut() {
                if let Some(p) = original_pinned.get(&isl.id) {
                    isl.is_pinned = *p;
                }
                if let Some(old) = self.islands.get(&isl.id) {
                    if (old.centroid_x - isl.centroid_x).abs() > 1e-9 || (old.centroid_y - isl.centroid_y).abs() > 1e-9 {
                        affected_islands.insert(isl.id);
                    }
                }
                self.islands.insert(isl.id, isl.clone());
            }
        }
        // Recompute power-diagram cells for affected islands and neighbours.
        let mut islands_vec: Vec<ClusterIsland> = self.islands.values().cloned().collect();
        islands_vec.sort_by_key(|i| i.id);
        update_boundaries_for(&mut islands_vec, &affected_islands);
        let mut upserted_islands = Vec::new();
        for isl in islands_vec {
            if affected_islands.contains(&isl.id) {
                self.islands.insert(isl.id, isl.clone());
                upserted_islands.push(isl);
            }
        }
        // Ensure member counts are accurate for affected islands.
        for isl in &mut upserted_islands {
            if let Some(members) = self.island_members.get(&isl.id) {
                isl.member_count = members.len() as u32;
                if let Some(stored) = self.islands.get_mut(&isl.id) {
                    stored.member_count = isl.member_count;
                }
            }
        }
        Ok(IslandChanges {
            removed_island_ids,
            upserted_islands,
            changed_file_ids,
        })
    }

    fn build_island_profiles(&self) -> IslandProfiles {
        let mut profiles = IslandProfiles::default();
        for (fid, file) in &self.files {
            let iid = file.island_id;
            if !self.islands.contains_key(&iid) {
                continue;
            }
            let dir = file
                .absolute_path
                .replace('\\', "/")
                .rsplit_once('/')
                .map(|(d, _)| normalize_path_key(d))
                .unwrap_or_default();
            *profiles.dir_counts.entry(iid).or_default().entry(dir).or_insert(0) += 1;
            if let Some(feat) = self.features.get(fid) {
                if !feat.embedding.is_empty() {
                    let e = profiles.embeddings.entry(iid).or_insert_with(|| vec![0.0; feat.embedding.len()]);
                    if e.len() == feat.embedding.len() {
                        for (a, b) in e.iter_mut().zip(feat.embedding.iter()) {
                            *a += *b;
                        }
                    }
                }
            }
            if let Some(isl) = self.islands.get(&iid) {
                profiles.keywords.entry(iid).or_insert_with(|| isl.keywords.iter().cloned().collect());
            }
        }
        for emb in profiles.embeddings.values_mut() {
            let norm = emb.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
            for x in emb.iter_mut() {
                *x /= norm;
            }
        }
        profiles
    }

    fn best_island_with_profiles(&self, file: &FileNode, profiles: &IslandProfiles) -> Option<IslandId> {
        let mut scores: HashMap<IslandId, f32> = HashMap::new();
        let mut add = |id: IslandId, s: f32| {
            *scores.entry(id).or_insert(0.0) += s;
        };
        for e in self.edges.values() {
            let other = if e.source_file_id == file.id {
                Some(e.target_file_id)
            } else if e.target_file_id == file.id {
                Some(e.source_file_id)
            } else {
                None
            };
            if let Some(oid) = other {
                if let Some(of) = self.files.get(&oid) {
                    if self.islands.contains_key(&of.island_id) {
                        add(of.island_id, e.relation_type.gravity_weight() * e.confidence * 12.0);
                    }
                }
            }
        }
        let file_dir = file
            .absolute_path
            .replace('\\', "/")
            .rsplit_once('/')
            .map(|(d, _)| normalize_path_key(d))
            .unwrap_or_default();
        let file_tokens: HashSet<String> = path_components_keywords(&file.absolute_path).into_iter().collect();
        let file_emb = self.features.get(&file.id).map(|f| f.embedding.as_slice()).unwrap_or(&[]);
        for isl in self.islands.values() {
            if let Some(dirs) = profiles.dir_counts.get(&isl.id) {
                if let Some(count) = dirs.get(&file_dir) {
                    add(isl.id, 4.0 + (*count as f32).min(8.0) * 0.25);
                }
            }
            if !file_emb.is_empty() {
                if let Some(emb) = profiles.embeddings.get(&isl.id) {
                    let sim = cosine_similarity(file_emb, emb);
                    if sim > 0.3 {
                        add(isl.id, sim * 3.0);
                    }
                }
            }
            if let Some(kws) = profiles.keywords.get(&isl.id) {
                let overlap = kws.iter().filter(|k| file_tokens.contains(*k)).count();
                add(isl.id, overlap as f32 * 0.8);
            }
        }
        scores
            .into_iter()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| b.0.cmp(&a.0)))
            .filter(|(_, s)| *s >= 1.0)
            .map(|(id, _)| id)
    }

    pub fn meta_list(&self) -> Vec<FileMeta> {
        let mut out: Vec<FileMeta> = self.files.values().map(FileMeta::from).collect();
        out.sort_by_key(|m| m.id);
        out
    }

    pub fn islands_sorted(&self) -> Vec<ClusterIsland> {
        let mut out: Vec<ClusterIsland> = self.islands.values().cloned().collect();
        out.sort_by_key(|i| i.id);
        out
    }

    pub fn stacks_sorted(&self) -> Vec<VersionStack> {
        let mut out: Vec<VersionStack> = self.stacks.values().cloned().collect();
        out.sort_by_key(|s| s.id);
        out
    }

    pub fn edges_sorted(&self) -> Vec<LineageEdge> {
        let mut out: Vec<LineageEdge> = self.edges.values().cloned().collect();
        out.sort_by_key(|e| e.edge_id);
        out
    }

    pub fn instances(&self, bbox: Option<(f32, f32, f32, f32)>) -> Vec<GpuCardInstance> {
        let mut out = Vec::with_capacity(self.files.len());
        for file in self.files.values() {
            if let Some((min_x, min_y, max_x, max_y)) = bbox {
                if file.pos_x < min_x as f64
                    || file.pos_x > max_x as f64
                    || file.pos_y < min_y as f64
                    || file.pos_y > max_y as f64
                {
                    continue;
                }
            }
            let stack_depth = file
                .version_stack_id
                .and_then(|sid| self.stacks.get(&sid))
                .map(|s| s.member_file_ids.len() as u32)
                .unwrap_or(1);
            let tile = tile_index_for_file(file.id);
            out.push(GpuCardInstance {
                world_pos: [file.pos_x as f32, file.pos_y as f32],
                card_size: [CARD_W as f32, CARD_H as f32],
                atlas_uv_rect: tile_uv_rect(tile),
                stack_depth,
                highlight_state: 0,
                _padding: [file.id as u32, (file.id >> 32) as u32],
            });
        }
        out.sort_by_key(|i| (i._padding[1], i._padding[0]));
        out
    }

    pub fn lineage_for(&self, file_id: FileId) -> Option<LineageView> {
        let node = self.files.get(&file_id)?.clone();
        let mut upstream = Vec::new();
        let mut downstream = Vec::new();
        for e in self.edges.values() {
            if e.target_file_id == file_id {
                if let Some(src) = self.files.get(&e.source_file_id) {
                    upstream.push(LineageNeighbor { edge: e.clone(), file: FileMeta::from(src) });
                }
            }
            if e.source_file_id == file_id {
                if let Some(dst) = self.files.get(&e.target_file_id) {
                    downstream.push(LineageNeighbor { edge: e.clone(), file: FileMeta::from(dst) });
                }
            }
        }
        upstream.sort_by(|a, b| b.edge.confidence.partial_cmp(&a.edge.confidence).unwrap_or(std::cmp::Ordering::Equal));
        downstream.sort_by(|a, b| b.edge.confidence.partial_cmp(&a.edge.confidence).unwrap_or(std::cmp::Ordering::Equal));
        Some(LineageView {
            file: FileMeta::from(&node),
            upstream,
            downstream,
        })
    }

    pub fn stack_detail(&self, stack_id: StackId) -> Option<StackDetail> {
        let stack = self.stacks.get(&stack_id)?.clone();
        let members: Vec<FileMeta> = stack
            .member_file_ids
            .iter()
            .filter_map(|id| self.files.get(id).map(FileMeta::from))
            .collect();
        Some(StackDetail { stack, members })
    }
}

#[derive(Default)]
struct IslandProfiles {
    embeddings: HashMap<IslandId, Vec<f32>>,
    dir_counts: HashMap<IslandId, HashMap<String, u32>>,
    keywords: HashMap<IslandId, HashSet<String>>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LineageNeighbor {
    pub edge: LineageEdge,
    pub file: FileMeta,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LineageView {
    pub file: FileMeta,
    pub upstream: Vec<LineageNeighbor>,
    pub downstream: Vec<LineageNeighbor>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StackDetail {
    pub stack: VersionStack,
    pub members: Vec<FileMeta>,
}

fn edge_priority(r: RelationType) -> u8 {
    match r {
        RelationType::VersionEvolution => 4,
        RelationType::ExplicitReference => 3,
        RelationType::TemporalDerivation => 2,
        RelationType::SemanticAffinity => 1,
    }
}

pub fn tile_index_for_file(id: FileId) -> u32 {
    if id >= 1 && id <= ATLAS_TILE_LIMIT as u64 {
        (id - 1) as u32
    } else {
        0
    }
}

/// Collect paths that need re-indexing during a diff scan.
pub fn diff_scan_paths(roots: &[PathBuf], engine: &GraphEngine) -> Vec<PathBuf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for root in roots {
        for path in lineagefs_core::collect_files_pruned(root) {
            let path = PathBuf::from(lineagefs_core::canonical_display_path(&path));
            let key = normalize_path_key(&path.to_string_lossy());
            seen.insert(key.clone());
            let need = match engine.path_to_id.get(&key).and_then(|id| engine.files.get(id)) {
                Some(existing) => {
                    let meta = std::fs::metadata(&path).ok();
                    match meta {
                        Some(m) => {
                            let mtime = m
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(0);
                            m.len() != existing.size_bytes || mtime != existing.modified_at_ms
                        }
                        None => true,
                    }
                }
                None => true,
            };
            if need {
                out.push(path);
            }
        }
    }
    for (key, id) in &engine.path_to_id {
        if !seen.contains(key) {
            if let Some(f) = engine.files.get(id) {
                out.push(PathBuf::from(&f.absolute_path));
            }
        }
    }
    out
}
