use crate::background_dilate::dilate_separable;
use crate::background_flood::build_mask_for_volume;
use crate::error::PackagingError;
use crate::source::SourceDataset;
use m4d_format::{BRICK_CORE_DIM, BRICK_MASK_WORDS};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

const MIN_BORDER_RUN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResolvedSeed {
    pub xyz: [u32; 3],
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DetectedPaddingCandidate {
    pub value: f64,
    pub is_nonfinite: bool,
    pub estimated_fraction: f32,
    pub whole_plane: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BackgroundMaskConfig {
    pub values: Vec<f64>,
    pub seeds: Vec<[u32; 3]>,
    pub remove_nonfinite: bool,
    pub dilation_radius: u32,
    pub share_with_other_channels: bool,
}

impl BackgroundMaskConfig {
    pub fn is_active(&self) -> bool {
        self.remove_nonfinite || !self.values.is_empty() || !self.seeds.is_empty()
    }
}

pub fn resolve_background_seeds(
    source: &SourceDataset,
    t: u32,
    c: u32,
    seeds: &[[u32; 3]],
) -> Result<Vec<ResolvedSeed>, PackagingError> {
    let [nx, ny, nz] = source.dimensions_xyz();
    let mut out = Vec::with_capacity(seeds.len());
    for &[x, y, z] in seeds {
        if x >= nx || y >= ny || z >= nz {
            return Err(PackagingError::InvalidConfig(format!(
                "background seed ({x},{y},{z}) out of bounds ({nx},{ny},{nz})"
            )));
        }
        let row = source.read_band_f32(t, c, z, y, y + 1)?;
        let val = f64::from(row[x as usize]);
        out.push(ResolvedSeed {
            xyz: [x, y, z],
            value: val,
        });
    }
    Ok(out)
}

#[inline]
fn canonical_f32_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

fn sample_z_indices(nz: u32) -> Vec<u32> {
    if nz == 0 {
        return Vec::new();
    }
    let mut zs = Vec::with_capacity(16);
    for z in 0..nz.min(2) {
        zs.push(z);
    }
    for z in nz.saturating_sub(2)..nz {
        zs.push(z);
    }
    let interior_samples = 12u32.min(nz);
    for i in 0..interior_samples {
        let z = ((u64::from(i) * u64::from(nz.saturating_sub(1)))
            / u64::from(interior_samples.saturating_sub(1).max(1))) as u32;
        zs.push(z);
    }
    zs.sort_unstable();
    zs.dedup();
    zs
}

struct PlanePaddingStats {
    finite_counts: HashMap<u32, (u64, bool)>,
    nonfinite_count: u64,
    nonfinite_whole: bool,
}

fn scan_plane_border_padding(plane: &[f32], nx: usize, ny: usize) -> PlanePaddingStats {
    let mut stats = PlanePaddingStats {
        finite_counts: HashMap::new(),
        nonfinite_count: 0,
        nonfinite_whole: false,
    };
    let total = nx * ny;
    if total == 0 || plane.len() < total {
        return stats;
    }

    let first = plane[0];
    if !first.is_finite() {
        if plane[..total].iter().all(|v| !v.is_finite()) {
            stats.nonfinite_count = total as u64;
            stats.nonfinite_whole = true;
            return stats;
        }
    } else {
        let first_bits = canonical_f32_bits(first);
        if plane[..total]
            .iter()
            .all(|&v| v.is_finite() && canonical_f32_bits(v) == first_bits)
        {
            stats.finite_counts.insert(first_bits, (total as u64, true));
            return stats;
        }
    }

    let mut visited = vec![false; total];
    let mut nonfinite = 0u64;
    for (idx, &v) in plane[..total].iter().enumerate() {
        if !v.is_finite() {
            visited[idx] = true;
            nonfinite += 1;
        }
    }
    stats.nonfinite_count = nonfinite;

    let min_run_x = MIN_BORDER_RUN.min(nx);
    let min_run_y = MIN_BORDER_RUN.min(ny);

    for y in 0..ny {
        let row_off = y * nx;
        let row = &plane[row_off..row_off + nx];
        if row[0].is_finite() {
            let bits = canonical_f32_bits(row[0]);
            let mut len = 1usize;
            while len < nx && row[len].is_finite() && canonical_f32_bits(row[len]) == bits {
                len += 1;
            }
            if len >= min_run_x {
                let mut added = 0u64;
                for x in 0..len {
                    if !visited[row_off + x] {
                        visited[row_off + x] = true;
                        added += 1;
                    }
                }
                if added > 0 {
                    let entry = stats.finite_counts.entry(bits).or_insert((0, false));
                    entry.0 += added;
                }
            }
        }
        if row[nx - 1].is_finite() {
            let bits = canonical_f32_bits(row[nx - 1]);
            let mut len = 1usize;
            while len < nx
                && row[nx - 1 - len].is_finite()
                && canonical_f32_bits(row[nx - 1 - len]) == bits
            {
                len += 1;
            }
            if len >= min_run_x {
                let mut added = 0u64;
                for x in (nx - len)..nx {
                    if !visited[row_off + x] {
                        visited[row_off + x] = true;
                        added += 1;
                    }
                }
                if added > 0 {
                    let entry = stats.finite_counts.entry(bits).or_insert((0, false));
                    entry.0 += added;
                }
            }
        }
    }

    for x in 0..nx {
        let top = plane[x];
        if top.is_finite() {
            let bits = canonical_f32_bits(top);
            let mut len = 1usize;
            while len < ny {
                let v = plane[len * nx + x];
                if !v.is_finite() || canonical_f32_bits(v) != bits {
                    break;
                }
                len += 1;
            }
            if len >= min_run_y {
                let mut added = 0u64;
                for y in 0..len {
                    let idx = y * nx + x;
                    if !visited[idx] {
                        visited[idx] = true;
                        added += 1;
                    }
                }
                if added > 0 {
                    let entry = stats.finite_counts.entry(bits).or_insert((0, false));
                    entry.0 += added;
                }
            }
        }
        let bot = plane[(ny - 1) * nx + x];
        if bot.is_finite() {
            let bits = canonical_f32_bits(bot);
            let mut len = 1usize;
            while len < ny {
                let v = plane[(ny - 1 - len) * nx + x];
                if !v.is_finite() || canonical_f32_bits(v) != bits {
                    break;
                }
                len += 1;
            }
            if len >= min_run_y {
                let mut added = 0u64;
                for y in (ny - len)..ny {
                    let idx = y * nx + x;
                    if !visited[idx] {
                        visited[idx] = true;
                        added += 1;
                    }
                }
                if added > 0 {
                    let entry = stats.finite_counts.entry(bits).or_insert((0, false));
                    entry.0 += added;
                }
            }
        }
    }

    stats
}

pub fn detect_border_padding(
    source: &SourceDataset,
    channels: &[u32],
) -> Result<Vec<DetectedPaddingCandidate>, PackagingError> {
    let [nx, ny, nz] = source.dimensions_xyz();
    if nx == 0 || ny == 0 || nz == 0 || channels.is_empty() {
        return Ok(Vec::new());
    }
    let zs = sample_z_indices(nz);
    let jobs: Vec<(u32, u32)> = channels
        .iter()
        .flat_map(|&c| zs.iter().map(move |&z| (c, z)))
        .collect();
    let per_plane: Vec<PlanePaddingStats> = jobs
        .par_iter()
        .map(|&(c, z)| -> Result<PlanePaddingStats, PackagingError> {
            let plane = source.read_plane_f32(0, c, z)?;
            Ok(scan_plane_border_padding(&plane, nx as usize, ny as usize))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let total_sampled_voxels = (jobs.len() as u64) * u64::from(nx) * u64::from(ny);
    if total_sampled_voxels == 0 {
        return Ok(Vec::new());
    }

    let mut finite_agg: HashMap<u32, (u64, usize, bool)> = HashMap::new();
    let mut nonfinite_total = 0u64;
    let mut nonfinite_whole = false;

    for st in per_plane {
        nonfinite_total += st.nonfinite_count;
        nonfinite_whole |= st.nonfinite_whole;
        for (bits, (cnt, whole)) in st.finite_counts {
            let e = finite_agg.entry(bits).or_insert((0, 0, false));
            e.0 += cnt;
            e.1 += 1;
            e.2 |= whole;
        }
    }

    let min_planes_required = if zs.len() >= 2 { 2usize } else { 1usize };
    let mut candidates = Vec::new();

    if nonfinite_total > 0 {
        let frac = (nonfinite_total as f64 / total_sampled_voxels as f64) as f32;
        if frac < 0.99 {
            candidates.push(DetectedPaddingCandidate {
                value: f64::NAN,
                is_nonfinite: true,
                estimated_fraction: frac,
                whole_plane: nonfinite_whole,
            });
        }
    }

    for (bits, (cnt, plane_hits, whole_plane)) in finite_agg {
        let frac = (cnt as f64 / total_sampled_voxels as f64) as f32;
        if frac >= 0.99 {
            continue;
        }
        if whole_plane || (plane_hits >= min_planes_required && frac >= 0.0025) {
            candidates.push(DetectedPaddingCandidate {
                value: f64::from(f32::from_bits(bits)),
                is_nonfinite: false,
                estimated_fraction: frac,
                whole_plane,
            });
        }
    }

    candidates.sort_by(|a, b| {
        b.estimated_fraction
            .partial_cmp(&a.estimated_fraction)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(candidates)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskBrickKind {
    AllValid,
    AllMasked,
    Mixed,
}

#[derive(Clone)]
pub(crate) enum MaskBrick {
    AllValid,
    AllMasked,
    Mixed(Box<[u32; BRICK_MASK_WORDS]>),
}

pub struct BrickBackgroundMask {
    pub(crate) dims: [u32; 3],
    pub(crate) grid: [u32; 3],
    pub(crate) bricks: Vec<MaskBrick>,
    pub(crate) any_masked: bool,
}

impl BrickBackgroundMask {
    pub fn empty(dims: [u32; 3]) -> Self {
        let grid = [
            dims[0].div_ceil(BRICK_CORE_DIM),
            dims[1].div_ceil(BRICK_CORE_DIM),
            dims[2].div_ceil(BRICK_CORE_DIM),
        ];
        Self {
            dims,
            grid,
            bricks: Vec::new(),
            any_masked: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.any_masked
    }

    pub fn dims(&self) -> [u32; 3] {
        self.dims
    }

    pub fn grid(&self) -> [u32; 3] {
        self.grid
    }

    #[inline]
    pub fn brick_index(&self, bx: u32, by: u32, bz: u32) -> usize {
        ((bz as usize * self.grid[1] as usize) + by as usize) * self.grid[0] as usize + bx as usize
    }

    #[inline]
    pub fn brick_state(&self, bx: u32, by: u32, bz: u32) -> MaskBrickKind {
        if !self.any_masked {
            return MaskBrickKind::AllValid;
        }
        match &self.bricks[self.brick_index(bx, by, bz)] {
            MaskBrick::AllValid => MaskBrickKind::AllValid,
            MaskBrick::AllMasked => MaskBrickKind::AllMasked,
            MaskBrick::Mixed(_) => MaskBrickKind::Mixed,
        }
    }

    #[inline]
    pub fn is_masked(&self, x: u32, y: u32, z: u32) -> bool {
        if !self.any_masked {
            return false;
        }
        let bx = x / BRICK_CORE_DIM;
        let by = y / BRICK_CORE_DIM;
        let bz = z / BRICK_CORE_DIM;
        match &self.bricks[self.brick_index(bx, by, bz)] {
            MaskBrick::AllValid => false,
            MaskBrick::AllMasked => true,
            MaskBrick::Mixed(words) => {
                let lx = (x % BRICK_CORE_DIM) as usize;
                let ly = (y % BRICK_CORE_DIM) as usize;
                let lz = (z % BRICK_CORE_DIM) as usize;
                let bit = (lz << 12) | (ly << 6) | lx;
                (words[bit >> 5] & (1u32 << (bit & 31))) != 0
            }
        }
    }

    pub fn brick_has_masked_halo_26(&self, bx: u32, by: u32, bz: u32) -> bool {
        if !self.any_masked {
            return false;
        }
        let z0 = bz.saturating_sub(1);
        let z1 = (bz + 1).min(self.grid[2].saturating_sub(1));
        let y0 = by.saturating_sub(1);
        let y1 = (by + 1).min(self.grid[1].saturating_sub(1));
        let x0 = bx.saturating_sub(1);
        let x1 = (bx + 1).min(self.grid[0].saturating_sub(1));
        for nz in z0..=z1 {
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    if self.brick_state(nx, ny, nz) != MaskBrickKind::AllValid {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn slab_all_masked(&self, y_start: u32, y_end: u32, z_start: u32, z_end: u32) -> bool {
        if !self.any_masked || y_start >= y_end || z_start >= z_end {
            return false;
        }
        let bz0 = z_start / BRICK_CORE_DIM;
        let bz1 = (z_end - 1) / BRICK_CORE_DIM;
        let by0 = y_start / BRICK_CORE_DIM;
        let by1 = (y_end - 1) / BRICK_CORE_DIM;
        for bz in bz0..=bz1 {
            for by in by0..=by1 {
                for bx in 0..self.grid[0] {
                    if self.brick_state(bx, by, bz) != MaskBrickKind::AllMasked {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn build_for_volume(
        source: &SourceDataset,
        t: u32,
        c: u32,
        cfg: &BackgroundMaskConfig,
        cancel: &AtomicBool,
    ) -> Result<Self, PackagingError> {
        let mask = build_mask_for_volume(source, t, c, cfg, cancel)?;
        if mask.is_empty() || cfg.dilation_radius == 0 {
            return Ok(mask);
        }
        dilate_separable(&mask, cfg.dilation_radius, cancel)
    }
}
