use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::embedding::cosine_similarity;
use crate::lineage::{build_gravity_adjacency, infer_island_title};
use crate::model::{ClusterIsland, FileFeatures, FileId, FileNode, IslandId, LineageEdge};
use crate::util::{normalize_path_key, path_components_keywords};

pub const CARD_W: f64 = 96.0;
pub const CARD_H: f64 = 72.0;
pub const CARD_GAP: f64 = 14.0;
pub const ISLAND_PADDING: f64 = 96.0;
pub const ISLAND_MIN_RADIUS: f64 = 140.0;
pub const GOLDEN_ANGLE: f64 = 2.399963229728653;

#[derive(Debug, Clone, Copy)]
pub struct LayoutConfig {
    pub card_w: f64,
    pub card_h: f64,
    pub card_gap: f64,
    pub island_padding: f64,
    pub island_min_radius: f64,
    pub stress_iterations: usize,
    pub relax_iterations: usize,
    pub dbscan_min_pts: usize,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            card_w: CARD_W,
            card_h: CARD_H,
            card_gap: CARD_GAP,
            island_padding: ISLAND_PADDING,
            island_min_radius: ISLAND_MIN_RADIUS,
            stress_iterations: 80,
            relax_iterations: 24,
            dbscan_min_pts: 3,
        }
    }
}

/// Spatial hash for fast card collision checks inside one island.
pub struct SpatialHash {
    cell: f64,
    map: HashMap<(i64, i64), Vec<(f64, f64)>>,
}

impl SpatialHash {
    pub fn new(cell: f64) -> Self {
        Self {
            cell: cell.max(1.0),
            map: HashMap::new(),
        }
    }

    fn cell_of(&self, x: f64, y: f64) -> (i64, i64) {
        ((x / self.cell).floor() as i64, (y / self.cell).floor() as i64)
    }

    pub fn insert(&mut self, x: f64, y: f64) {
        let c = self.cell_of(x, y);
        self.map.entry(c).or_default().push((x, y));
    }

    pub fn is_free(&self, x: f64, y: f64, w: f64, h: f64, gap: f64) -> bool {
        let min_x = x - w / 2.0 - gap;
        let max_x = x + w / 2.0 + gap;
        let min_y = y - h / 2.0 - gap;
        let max_y = y + h / 2.0 + gap;
        let (cx0, cy0) = self.cell_of(min_x, min_y);
        let (cx1, cy1) = self.cell_of(max_x, max_y);
        for cx in cx0..=cx1 {
            for cy in cy0..=cy1 {
                if let Some(points) = self.map.get(&(cx, cy)) {
                    for (px, py) in points {
                        if (px - x).abs() < w + gap && (py - y).abs() < h + gap {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
}

pub fn phyllotaxis(centroid: (f64, f64), index: usize, spacing: f64) -> (f64, f64) {
    if index == 0 {
        return centroid;
    }
    let r = spacing * (index as f64).sqrt();
    let theta = index as f64 * GOLDEN_ANGLE;
    (centroid.0 + r * theta.cos(), centroid.1 + r * theta.sin())
}

/// Place one new card in the first free phyllotaxis slot around the island centroid.
pub fn place_one_in_island(
    centroid: (f64, f64),
    existing: &[(f64, f64)],
    start_index: usize,
    cfg: LayoutConfig,
) -> (f64, f64) {
    let spacing = cfg.card_w.max(cfg.card_h) + cfg.card_gap;
    let mut hash = SpatialHash::new(spacing);
    for (x, y) in existing {
        hash.insert(*x, *y);
    }
    let mut idx = start_index.max(1);
    for _ in 0..(existing.len() * 4 + 4096) {
        let (x, y) = phyllotaxis(centroid, idx, spacing);
        if hash.is_free(x, y, cfg.card_w, cfg.card_h, cfg.card_gap * 0.5) {
            return (x, y);
        }
        idx += 1;
    }
    phyllotaxis(centroid, idx, spacing)
}

pub fn compute_island_radius(centroid: (f64, f64), positions: &[(f64, f64)], cfg: LayoutConfig) -> f64 {
    let half_diag = (cfg.card_w * cfg.card_w + cfg.card_h * cfg.card_h).sqrt() / 2.0;
    let mut max_d = 0.0f64;
    for (x, y) in positions {
        let d = ((x - centroid.0).powi(2) + (y - centroid.1).powi(2)).sqrt();
        if d > max_d {
            max_d = d;
        }
    }
    (max_d + half_diag + cfg.island_padding * 0.35).max(cfg.island_min_radius)
}

/// Initial stress majorization for island centroids. Pinned islands never move.
pub fn stress_majorization(
    centroids: &mut [(f64, f64)],
    radii: &[f64],
    pinned: &[bool],
    padding: f64,
    iterations: usize,
) {
    let n = centroids.len();
    if n <= 1 {
        return;
    }
    // Deterministic circle initialization if all centroids coincide.
    let all_zero = centroids.iter().all(|(x, y)| x.abs() < 1e-9 && y.abs() < 1e-9);
    if all_zero {
        let max_r = radii.iter().cloned().fold(0.0f64, f64::max).max(100.0);
        let ring = (n as f64).sqrt() * (max_r * 2.0 + padding);
        for (i, c) in centroids.iter_mut().enumerate() {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            *c = (ring * a.cos(), ring * a.sin());
        }
    }
    let mut next = centroids.to_vec();
    let iterations = if n > 1200 { iterations.min(24) } else { iterations };
    for _ in 0..iterations {
        for i in 0..n {
            if pinned.get(i).copied().unwrap_or(false) {
                next[i] = centroids[i];
                continue;
            }
            let mut sx = 0.0;
            let mut sy = 0.0;
            let mut sw = 0.0;
            for j in 0..n {
                if i == j {
                    continue;
                }
                let dx = centroids[i].0 - centroids[j].0;
                let dy = centroids[i].1 - centroids[j].1;
                let d = (dx * dx + dy * dy).sqrt().max(1.0);
                let target = (radii[i] + radii[j] + padding).max(1.0);
                let w = 1.0 / (target * target);
                sx += w * (centroids[j].0 + target * dx / d);
                sy += w * (centroids[j].1 + target * dy / d);
                sw += w;
            }
            if sw > 0.0 {
                next[i] = (sx / sw, sy / sw);
            }
        }
        centroids.copy_from_slice(&next);
    }
}

fn sign(v: f64) -> i8 {
    if v > 1e-6 {
        1
    } else if v < -1e-6 {
        -1
    } else {
        0
    }
}

/// Topology-preserving local relaxation. Only unpinned islands move, and a
/// move is rejected if it would flip the left/right or above/below relation
/// with any other island.
pub fn resolve_overlaps(islands: &mut [ClusterIsland], padding: f64, iterations: usize) {
    let n = islands.len();
    if n <= 1 {
        return;
    }
    let initial: Vec<(f64, f64)> = islands.iter().map(|i| (i.centroid_x, i.centroid_y)).collect();
    let mut pos: Vec<(f64, f64)> = initial.clone();
    let radii: Vec<f64> = islands.iter().map(|i| i.bounding_radius).collect();
    let pinned: Vec<bool> = islands.iter().map(|i| i.is_pinned).collect();
    let iterations = if n > 1200 { iterations.min(8) } else { iterations };

    let can_move = |idx: usize, dx: f64, dy: f64, pos: &[(f64, f64)]| -> (f64, f64) {
        let mut ax = dx;
        let mut ay = dy;
        for k in 0..n {
            if k == idx {
                continue;
            }
            let old_dx = pos[idx].0 - pos[k].0;
            let old_dy = pos[idx].1 - pos[k].1;
            let new_dx = old_dx + ax;
            let new_dy = old_dy + ay;
            let sx0 = sign(old_dx);
            let sy0 = sign(old_dy);
            if sx0 != 0 && sign(new_dx) != sx0 {
                ax = 0.0;
            }
            if sy0 != 0 && sign(new_dy) != sy0 {
                ay = 0.0;
            }
        }
        (ax, ay)
    };

    for _ in 0..iterations {
        let mut moved = false;
        for i in 0..n {
            for j in (i + 1)..n {
                let dx = pos[j].0 - pos[i].0;
                let dy = pos[j].1 - pos[i].1;
                let d = (dx * dx + dy * dy).sqrt();
                let min_d = radii[i] + radii[j] + padding;
                if d >= min_d {
                    continue;
                }
                let overlap = min_d - d;
                let (ux, uy) = if d > 1e-6 {
                    (dx / d, dy / d)
                } else {
                    let a = ((i * 131 + j * 17) as f64) * GOLDEN_ANGLE;
                    (a.cos(), a.sin())
                };
                let pi = pinned[i];
                let pj = pinned[j];
                if pi && pj {
                    continue;
                }
                let (mi, mj) = if pi {
                    (0.0, overlap)
                } else if pj {
                    (-overlap, 0.0)
                } else {
                    (-overlap * 0.5, overlap * 0.5)
                };
                if mi != 0.0 {
                    let (ax, ay) = can_move(i, ux * mi, uy * mi, &pos);
                    if ax != 0.0 || ay != 0.0 {
                        pos[i].0 += ax;
                        pos[i].1 += ay;
                        moved = true;
                    }
                }
                if mj != 0.0 {
                    let (ax, ay) = can_move(j, ux * mj, uy * mj, &pos);
                    if ax != 0.0 || ay != 0.0 {
                        pos[j].0 += ax;
                        pos[j].1 += ay;
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }
    for (i, isl) in islands.iter_mut().enumerate() {
        isl.centroid_x = pos[i].0;
        isl.centroid_y = pos[i].1;
    }
}

/// Allocate a fresh island centroid in the nearest free quadrant. Existing
/// island centroids are never touched.
pub fn allocate_new_island_centroid(
    existing: &[ClusterIsland],
    radius: f64,
    padding: f64,
) -> (f64, f64) {
    if existing.is_empty() {
        return (0.0, 0.0);
    }
    let step = (radius * 2.0 + padding).max(480.0);
    let mut idx = 0usize;
    loop {
        let (x, y) = phyllotaxis((0.0, 0.0), idx, step);
        let free = existing.iter().all(|isl| {
            let d = ((x - isl.centroid_x).powi(2) + (y - isl.centroid_y).powi(2)).sqrt();
            d >= radius + isl.bounding_radius + padding
        });
        if free {
            return (x, y);
        }
        idx += 1;
        if idx > 100_000 {
            return (step * 1000.0, step * 1000.0);
        }
    }
}

/// Weighted Laguerre-Voronoi (power diagram) cells using R_i^2 as weights.
/// Each cell is the intersection of half-planes:
///   2 (p_j - p_i) . x <= |p_j|^2 - |p_i|^2 + w_i - w_j
pub fn laguerre_voronoi(
    islands: &[ClusterIsland],
    bounds: (f64, f64, f64, f64),
) -> Vec<Vec<(f64, f64)>> {
    (0..islands.len())
        .map(|i| power_cell(i, islands, bounds))
        .collect()
}

fn power_cell(i: usize, islands: &[ClusterIsland], bounds: (f64, f64, f64, f64)) -> Vec<(f64, f64)> {
    let (min_x, min_y, max_x, max_y) = bounds;
    let mut poly = vec![
        (min_x, min_y),
        (max_x, min_y),
        (max_x, max_y),
        (min_x, max_y),
    ];
    let pi = (islands[i].centroid_x, islands[i].centroid_y);
    let wi = islands[i].bounding_radius * islands[i].bounding_radius;
    for j in 0..islands.len() {
        if i == j {
            continue;
        }
        let pj = (islands[j].centroid_x, islands[j].centroid_y);
        let wj = islands[j].bounding_radius * islands[j].bounding_radius;
        let a = 2.0 * (pj.0 - pi.0);
        let b = 2.0 * (pj.1 - pi.1);
        let c = pj.0 * pj.0 + pj.1 * pj.1 - pi.0 * pi.0 - pi.1 * pi.1 + wi - wj;
        if a.abs() < 1e-12 && b.abs() < 1e-12 {
            continue;
        }
        poly = clip_half_plane(&poly, a, b, c);
        if poly.len() < 3 {
            break;
        }
    }
    poly
}

/// Recompute power-diagram cells only for affected islands and their nearby
/// neighbours. Far-away cells are unaffected by a local radius change.
pub fn update_boundaries_for(islands: &mut [ClusterIsland], affected: &HashSet<IslandId>) {
    if islands.is_empty() {
        return;
    }
    let bounds = island_bounds(islands, 1200.0);
    let mut selected: HashSet<usize> = HashSet::new();
    for (i, isl) in islands.iter().enumerate() {
        if affected.contains(&isl.id) {
            selected.insert(i);
        }
    }
    for i in 0..islands.len() {
        for &a in &selected.clone() {
            let d = ((islands[i].centroid_x - islands[a].centroid_x).powi(2)
                + (islands[i].centroid_y - islands[a].centroid_y).powi(2))
            .sqrt();
            if d <= 4.0 * (islands[i].bounding_radius + islands[a].bounding_radius) + 600.0 {
                selected.insert(i);
                break;
            }
        }
    }
    for i in selected {
        islands[i].boundary_polygon = power_cell(i, islands, bounds);
    }
}

fn clip_half_plane(poly: &[(f64, f64)], a: f64, b: f64, c: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(poly.len() + 2);
    if poly.is_empty() {
        return out;
    }
    let eps = 1e-9;
    let eval = |p: (f64, f64)| a * p.0 + b * p.1 - c;
    for i in 0..poly.len() {
        let p = poly[i];
        let q = poly[(i + 1) % poly.len()];
        let fp = eval(p);
        let fq = eval(q);
        let pin = fp <= eps;
        let qin = fq <= eps;
        if pin {
            out.push(p);
        }
        if pin != qin {
            let denom = fp - fq;
            if denom.abs() > 1e-15 {
                let t = (fp / denom).clamp(0.0, 1.0);
                out.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
    }
    out
}

pub fn island_bounds(islands: &[ClusterIsland], margin: f64) -> (f64, f64, f64, f64) {
    if islands.is_empty() {
        return (-1000.0, -1000.0, 1000.0, 1000.0);
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for isl in islands {
        min_x = min_x.min(isl.centroid_x - isl.bounding_radius);
        min_y = min_y.min(isl.centroid_y - isl.bounding_radius);
        max_x = max_x.max(isl.centroid_x + isl.bounding_radius);
        max_y = max_y.max(isl.centroid_y + isl.bounding_radius);
    }
    let span = (max_x - min_x).max(max_y - min_y).max(1000.0);
    let m = margin.max(span * 0.35);
    (min_x - m, min_y - m, max_x + m, max_y + m)
}

pub fn update_boundaries(islands: &mut [ClusterIsland]) {
    if islands.is_empty() {
        return;
    }
    let bounds = island_bounds(islands, 1200.0);
    let cells = laguerre_voronoi(islands, bounds);
    for (isl, cell) in islands.iter_mut().zip(cells.into_iter()) {
        isl.boundary_polygon = cell;
    }
}

/// Place all files around their island centroids using deterministic
/// phyllotaxis + spatial-hash collision checks. Pinned files keep coordinates.
pub fn layout_files_in_islands(
    files: &mut [FileNode],
    islands: &mut [ClusterIsland],
    cfg: LayoutConfig,
) {
    let mut by_island: HashMap<IslandId, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        by_island.entry(f.island_id).or_default().push(i);
    }
    let spacing = cfg.card_w.max(cfg.card_h) + cfg.card_gap;
    for isl in islands.iter_mut() {
        let Some(indices) = by_island.get(&isl.id) else {
            isl.member_count = 0;
            isl.bounding_radius = cfg.island_min_radius;
            continue;
        };
        let mut hash = SpatialHash::new(spacing);
        let mut positions: Vec<(f64, f64)> = Vec::with_capacity(indices.len());
        let mut placed: Vec<usize> = Vec::with_capacity(indices.len());
        // Pinned files first.
        for &idx in indices {
            if files[idx].is_pinned {
                let p = (files[idx].pos_x, files[idx].pos_y);
                hash.insert(p.0, p.1);
                positions.push(p);
                placed.push(idx);
            }
        }
        let mut slot = 1usize;
        for &idx in indices {
            if files[idx].is_pinned {
                continue;
            }
            let mut found = None;
            for _ in 0..(indices.len() * 4 + 4096) {
                let (x, y) = phyllotaxis((isl.centroid_x, isl.centroid_y), slot, spacing);
                slot += 1;
                if hash.is_free(x, y, cfg.card_w, cfg.card_h, cfg.card_gap * 0.5) {
                    found = Some((x, y));
                    break;
                }
            }
            let p = found.unwrap_or_else(|| phyllotaxis((isl.centroid_x, isl.centroid_y), slot, spacing));
            hash.insert(p.0, p.1);
            files[idx].pos_x = p.0;
            files[idx].pos_y = p.1;
            positions.push(p);
            placed.push(idx);
        }
        isl.member_count = indices.len() as u32;
        isl.bounding_radius = compute_island_radius((isl.centroid_x, isl.centroid_y), &positions, cfg);
    }
}

/// Graph DBSCAN over the four-dimensional gravity adjacency, with a
/// directory fallback for noise points so 100k files do not become 100k islands.
pub fn dbscan_islands(
    files: &[FileNode],
    features: &HashMap<FileId, FileFeatures>,
    edges: &[LineageEdge],
    start_island_id: IslandId,
    cfg: LayoutConfig,
) -> (Vec<ClusterIsland>, HashMap<FileId, IslandId>) {
    let n = files.len();
    if n == 0 {
        return (Vec::new(), HashMap::new());
    }
    let id_to_idx: HashMap<FileId, usize> = files.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in edges {
        let w = e.relation_type.gravity_weight() * e.confidence;
        if w < 0.25 {
            continue;
        }
        let (Some(&i), Some(&j)) = (id_to_idx.get(&e.source_file_id), id_to_idx.get(&e.target_file_id)) else {
            continue;
        };
        if i != j {
            adj[i].push(j);
            adj[j].push(i);
        }
    }
    // Directory neighbors (capped) provide density for files without lineage edges.
    let mut dir_groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let p = f.absolute_path.replace('\\', "/");
        let dir = p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        dir_groups.entry(normalize_path_key(&dir)).or_default().push(i);
    }
    for group in dir_groups.values() {
        if group.len() < 2 {
            continue;
        }
        let cap = 8usize;
        for (pos, &i) in group.iter().enumerate() {
            for k in 1..=cap.min(group.len() - 1) {
                let j = group[(pos + k) % group.len()];
                if i != j {
                    adj[i].push(j);
                    adj[j].push(i);
                }
            }
        }
    }
    for neighbors in &mut adj {
        neighbors.sort_unstable();
        neighbors.dedup();
    }

    let min_pts = cfg.dbscan_min_pts.max(1);
    let is_core: Vec<bool> = adj.iter().map(|s| s.len() >= min_pts).collect();
    let mut uf = UnionFind::new(n);
    for i in 0..n {
        if !is_core[i] {
            continue;
        }
        for &j in &adj[i] {
            if is_core[j] {
                uf.union(i, j);
            }
        }
    }
    // Border points attach to the first core neighbor's cluster.
    let mut cluster_of: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        if is_core[i] {
            cluster_of[i] = Some(uf.find(i));
        }
    }
    for i in 0..n {
        if cluster_of[i].is_some() {
            continue;
        }
        let mut core_neighbors: Vec<usize> = adj[i].iter().copied().filter(|j| is_core[*j]).collect();
        core_neighbors.sort_unstable();
        if let Some(&j) = core_neighbors.first() {
            cluster_of[i] = Some(uf.find(j));
        }
    }
    // Noise points: group by directory, otherwise singleton.
    let mut noise_dirs: HashMap<String, Vec<usize>> = HashMap::new();
    for i in 0..n {
        if cluster_of[i].is_none() {
            let p = files[i].absolute_path.replace('\\', "/");
            let dir = p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
            noise_dirs.entry(normalize_path_key(&dir)).or_default().push(i);
        }
    }
    let mut next_cluster = n + 1;
    for (_dir, members) in noise_dirs {
        if members.len() == 1 {
            cluster_of[members[0]] = Some(next_cluster);
            next_cluster += 1;
        } else {
            let root = next_cluster;
            next_cluster += 1;
            for i in members {
                cluster_of[i] = Some(root);
            }
        }
    }

    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        if let Some(c) = cluster_of[i] {
            comps.entry(c).or_default().push(i);
        }
    }
    let mut comp_list: Vec<Vec<usize>> = comps.into_values().collect();
    comp_list.sort_by_key(|c| c.iter().map(|i| files[*i].id).min().unwrap_or(0));

    // Global document frequency for TF-IDF island titles.
    let mut global_df: HashMap<String, u32> = HashMap::new();
    for f in files {
        if let Some(feat) = features.get(&f.id) {
            let mut seen: HashSet<String> = HashSet::new();
            for kw in path_components_keywords(&f.absolute_path) {
                if seen.insert(kw.clone()) {
                    *global_df.entry(kw).or_insert(0) += 1;
                }
            }
            let kws: Vec<String> = if feat.keywords.is_empty() {
                crate::embedding::extract_keywords(&feat.text_excerpt, 8)
            } else {
                feat.keywords.iter().take(8).cloned().collect()
            };
            for kw in kws {
                if seen.insert(kw.clone()) {
                    *global_df.entry(kw).or_insert(0) += 1;
                }
            }
        }
    }

    let built: Vec<(ClusterIsland, Vec<FileId>)> = comp_list
        .par_iter()
        .enumerate()
        .map(|(offset, comp)| {
            let member_refs: Vec<&FileNode> = comp.iter().map(|i| &files[*i]).collect();
            let (title, keywords) = infer_island_title(&member_refs, features, &global_df, n);
            let isl = ClusterIsland {
                id: start_island_id + offset as u64,
                inferred_title: title,
                centroid_x: 0.0,
                centroid_y: 0.0,
                bounding_radius: cfg.island_min_radius,
                is_pinned: false,
                boundary_polygon: Vec::new(),
                member_count: comp.len() as u32,
                keywords,
            };
            let ids: Vec<FileId> = comp.iter().map(|i| files[*i].id).collect();
            (isl, ids)
        })
        .collect();
    let mut islands = Vec::with_capacity(built.len());
    let mut assignments = HashMap::new();
    for (isl, ids) in built {
        let island_id = isl.id;
        for id in ids {
            assignments.insert(id, island_id);
        }
        islands.push(isl);
    }

    // Initial radii from member counts (actual card placement refines them).
    let spacing = cfg.card_w.max(cfg.card_h) + cfg.card_gap;
    for isl in islands.iter_mut() {
        let n = isl.member_count as f64;
        isl.bounding_radius = (spacing * n.sqrt() + cfg.island_padding).max(cfg.island_min_radius);
    }
    let mut centroids: Vec<(f64, f64)> = islands.iter().map(|i| (i.centroid_x, i.centroid_y)).collect();
    let radii: Vec<f64> = islands.iter().map(|i| i.bounding_radius).collect();
    let pinned: Vec<bool> = islands.iter().map(|i| i.is_pinned).collect();
    stress_majorization(&mut centroids, &radii, &pinned, cfg.island_padding, cfg.stress_iterations);
    for (i, isl) in islands.iter_mut().enumerate() {
        isl.centroid_x = centroids[i].0;
        isl.centroid_y = centroids[i].1;
    }
    resolve_overlaps(&mut islands, cfg.island_padding, cfg.relax_iterations);
    update_boundaries(&mut islands);
    (islands, assignments)
}

/// Score existing islands for a newly added file. Returns None when the file
/// should seed a new island.
pub fn best_island_for_file(
    file: &FileNode,
    features: &HashMap<FileId, FileFeatures>,
    islands: &[ClusterIsland],
    files: &HashMap<FileId, FileNode>,
    edges: &[LineageEdge],
) -> Option<IslandId> {
    if islands.is_empty() {
        return None;
    }
    let mut scores: HashMap<IslandId, f32> = HashMap::new();
    let mut add = |id: IslandId, s: f32| {
        *scores.entry(id).or_insert(0.0) += s;
    };
    // Lineage edges to existing members.
    for e in edges {
        let other = if e.source_file_id == file.id {
            Some(e.target_file_id)
        } else if e.target_file_id == file.id {
            Some(e.source_file_id)
        } else {
            None
        };
        if let Some(oid) = other {
            if let Some(of) = files.get(&oid) {
                add(of.island_id, e.relation_type.gravity_weight() * e.confidence * 12.0);
            }
        }
    }
    // Same directory prefix.
    let file_dir = file
        .absolute_path
        .replace('\\', "/")
        .rsplit_once('/')
        .map(|(d, _)| normalize_path_key(d))
        .unwrap_or_default();
    let file_tokens: HashSet<String> = path_components_keywords(&file.absolute_path).into_iter().collect();
    let file_emb = features.get(&file.id).map(|f| f.embedding.as_slice()).unwrap_or(&[]);
    let mut island_emb: HashMap<IslandId, Vec<f32>> = HashMap::new();
    let mut island_dirs: HashMap<IslandId, Vec<String>> = HashMap::new();
    for (fid, f) in files {
        if *fid == file.id {
            continue;
        }
        if let Some(feat) = features.get(fid) {
            if !feat.embedding.is_empty() {
                let e = island_emb.entry(f.island_id).or_insert_with(|| vec![0.0; feat.embedding.len()]);
                if e.len() == feat.embedding.len() {
                    for (a, b) in e.iter_mut().zip(feat.embedding.iter()) {
                        *a += *b;
                    }
                }
            }
        }
        let d = f
            .absolute_path
            .replace('\\', "/")
            .rsplit_once('/')
            .map(|(d, _)| normalize_path_key(d))
            .unwrap_or_default();
        island_dirs.entry(f.island_id).or_default().push(d);
    }
    for isl in islands {
        if let Some(dirs) = island_dirs.get(&isl.id) {
            let same_dir = dirs.iter().filter(|d| **d == file_dir).count();
            if same_dir > 0 {
                add(isl.id, 4.0 + (same_dir as f32).min(8.0) * 0.25);
            }
        }
        if !file_emb.is_empty() {
            if let Some(emb) = island_emb.get(&isl.id) {
                let norm = emb.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
                let normalized: Vec<f32> = emb.iter().map(|x| x / norm).collect();
                let sim = cosine_similarity(file_emb, &normalized);
                if sim > 0.3 {
                    add(isl.id, sim * 3.0);
                }
            }
        }
        let overlap = isl.keywords.iter().filter(|k| file_tokens.contains(*k)).count();
        add(isl.id, overlap as f32 * 0.8);
    }
    scores
        .into_iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| b.0.cmp(&a.0)))
        .filter(|(_, s)| *s >= 1.0)
        .map(|(id, _)| id)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lineage::make_test_node;

    fn island(id: u64, x: f64, y: f64, r: f64) -> ClusterIsland {
        ClusterIsland {
            id,
            inferred_title: format!("island {id}"),
            centroid_x: x,
            centroid_y: y,
            bounding_radius: r,
            is_pinned: false,
            boundary_polygon: Vec::new(),
            member_count: 1,
            keywords: Vec::new(),
        }
    }

    #[test]
    fn laguerre_boundary_moves_toward_smaller_site() {
        let mut islands = vec![island(1, 0.0, 0.0, 100.0), island(2, 400.0, 0.0, 50.0)];
        update_boundaries(&mut islands);
        let c1 = &islands[0].boundary_polygon;
        let c2 = &islands[1].boundary_polygon;
        assert!(!c1.is_empty() && !c2.is_empty());
        let max_x1 = c1.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let min_x2 = c2.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        // Larger weight (100^2) wins more space, so the boundary shifts right of midpoint 200.
        assert!(max_x1 > 200.0, "boundary at {max_x1}");
        assert!((max_x1 - min_x2).abs() < 1e-6);
    }

    #[test]
    fn pinned_island_never_moves_during_relaxation() {
        let mut islands = vec![island(1, 0.0, 0.0, 200.0), island(2, 100.0, 0.0, 200.0)];
        islands[0].is_pinned = true;
        resolve_overlaps(&mut islands, 50.0, 32);
        assert_eq!((islands[0].centroid_x, islands[0].centroid_y), (0.0, 0.0));
        assert!(islands[1].centroid_x > 100.0);
    }

    #[test]
    fn relaxation_preserves_relative_orientation() {
        let mut islands = vec![
            island(1, 0.0, 0.0, 200.0),
            island(2, 100.0, 0.0, 200.0),
            island(3, 50.0, 300.0, 200.0),
        ];
        let before: Vec<(f64, f64)> = islands.iter().map(|i| (i.centroid_x, i.centroid_y)).collect();
        resolve_overlaps(&mut islands, 40.0, 32);
        for i in 0..islands.len() {
            for j in 0..islands.len() {
                if i == j {
                    continue;
                }
                let ox = before[i].0 - before[j].0;
                let oy = before[i].1 - before[j].1;
                let nx = islands[i].centroid_x - islands[j].centroid_x;
                let ny = islands[i].centroid_y - islands[j].centroid_y;
                if ox.abs() > 1e-6 {
                    assert_eq!(ox.signum(), nx.signum(), "x orientation flipped for {i},{j}");
                }
                if oy.abs() > 1e-6 {
                    assert_eq!(oy.signum(), ny.signum(), "y orientation flipped for {i},{j}");
                }
            }
        }
    }

    #[test]
    fn new_island_centroid_does_not_move_existing() {
        let existing = vec![island(1, 0.0, 0.0, 300.0), island(2, 900.0, 0.0, 300.0)];
        let before: Vec<(f64, f64)> = existing.iter().map(|i| (i.centroid_x, i.centroid_y)).collect();
        let (x, y) = allocate_new_island_centroid(&existing, 200.0, 100.0);
        for (i, isl) in existing.iter().enumerate() {
            assert_eq!(before[i], (isl.centroid_x, isl.centroid_y));
            let d = ((x - isl.centroid_x).powi(2) + (y - isl.centroid_y).powi(2)).sqrt();
            assert!(d >= 200.0 + isl.bounding_radius + 100.0 - 1e-6);
        }
    }

    #[test]
    fn card_placement_has_no_overlap_and_is_deterministic() {
        let mut files: Vec<FileNode> = (1..=200)
            .map(|i| make_test_node(i, &format!("f{i}.txt"), i as i64, vec![i]))
            .collect();
        for f in &mut files {
            f.island_id = 1;
        }
        let mut islands = vec![island(1, 0.0, 0.0, 100.0)];
        let cfg = LayoutConfig::default();
        layout_files_in_islands(&mut files, &mut islands, cfg);
        let a: Vec<(f64, f64)> = files.iter().map(|f| (f.pos_x, f.pos_y)).collect();
        for i in 0..a.len() {
            for j in (i + 1)..a.len() {
                let overlap_x = (a[i].0 - a[j].0).abs() < cfg.card_w + cfg.card_gap * 0.5 - 1e-6;
                let overlap_y = (a[i].1 - a[j].1).abs() < cfg.card_h + cfg.card_gap * 0.5 - 1e-6;
                assert!(!(overlap_x && overlap_y), "cards {i} and {j} overlap");
            }
        }
        let mut files2 = files.clone();
        for f in &mut files2 {
            f.pos_x = 0.0;
            f.pos_y = 0.0;
        }
        let mut islands2 = vec![island(1, 0.0, 0.0, 100.0)];
        layout_files_in_islands(&mut files2, &mut islands2, cfg);
        let b: Vec<(f64, f64)> = files2.iter().map(|f| (f.pos_x, f.pos_y)).collect();
        assert_eq!(a, b);
    }
}
