use m4d_format::{BRICK_CORE_DIM, Manifest, PackageReader};
use m4d_render::ClipBounds;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusRoiEstimate {
    pub target_lod: u32,
    pub brick_count: usize,
    pub estimated_bytes: u64,
    pub fits_l0: bool,
}

type FocusEstimateKey = (u32, Vec<u32>, Option<[u32; 6]>, usize);

#[derive(Debug, Default)]
pub(crate) struct FocusEstimateCache {
    key: Option<FocusEstimateKey>,
    value: Option<FocusRoiEstimate>,
}

impl FocusEstimateCache {
    pub(crate) fn get_or_compute(
        &mut self,
        reader: &PackageReader,
        timepoint: u32,
        visible_channels: &[u32],
        bounds: ClipBounds,
        usable_slots: usize,
    ) -> FocusRoiEstimate {
        let bq = quantize_focus_bounds(Some(bounds));
        if let (Some((t, ch, prev_b, cap)), Some(val)) = (&self.key, self.value)
            && *t == timepoint
            && ch.as_slice() == visible_channels
            && *prev_b == bq
            && *cap == usable_slots
        {
            return val;
        }
        let est = estimate_focus_roi_with_budget(
            reader,
            timepoint,
            visible_channels,
            bounds,
            usable_slots,
        );
        self.key = Some((timepoint, visible_channels.to_vec(), bq, usable_slots));
        self.value = Some(est);
        est
    }
}

pub fn level_brick_range_for_bounds(
    manifest: &Manifest,
    lod: u32,
    bounds: Option<ClipBounds>,
) -> ([u32; 3], [u32; 3]) {
    let level = &manifest.levels[lod as usize];
    let grid = level.brick_grid_xyz();
    let Some(raw) = bounds else {
        return ([0, 0, 0], grid);
    };
    let clip = raw.clamped();
    if clip.is_full() {
        return ([0, 0, 0], grid);
    }
    let mut bmin = [0u32; 3];
    let mut bmax_excl = [0u32; 3];
    for i in 0..3 {
        let dim = level.dimensions_xyz[i].max(1);
        let g = grid[i].max(1);
        let vlo = ((clip.min_norm[i] * f64::from(dim)).floor() as i64).clamp(0, i64::from(dim - 1))
            as u32;
        let vhi = ((clip.max_norm[i] * f64::from(dim)).ceil() as i64 - 1)
            .clamp(i64::from(vlo), i64::from(dim - 1)) as u32;
        let blo = (vlo / BRICK_CORE_DIM).min(g - 1);
        let bhi = (vhi / BRICK_CORE_DIM).min(g - 1);
        bmin[i] = blo;
        bmax_excl[i] = bhi + 1;
    }
    (bmin, bmax_excl)
}

pub(crate) fn quantize_focus_bounds(bounds: Option<ClipBounds>) -> Option<[u32; 6]> {
    let b = bounds?.clamped();
    if b.is_full() {
        return None;
    }
    Some([
        (b.min_norm[0] * 1_000_000.0).round() as u32,
        (b.min_norm[1] * 1_000_000.0).round() as u32,
        (b.min_norm[2] * 1_000_000.0).round() as u32,
        (b.max_norm[0] * 1_000_000.0).round() as u32,
        (b.max_norm[1] * 1_000_000.0).round() as u32,
        (b.max_norm[2] * 1_000_000.0).round() as u32,
    ])
}

pub(crate) fn focus_bounds_signature(manifest: &Manifest, bounds: Option<ClipBounds>) -> u64 {
    use std::hash::{Hash, Hasher};
    let Some(b) = bounds.map(ClipBounds::clamped).filter(|b| !b.is_full()) else {
        return 0;
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    1u8.hash(&mut h);
    for lod in 0..manifest.levels.len() {
        level_brick_range_for_bounds(manifest, lod as u32, Some(b)).hash(&mut h);
    }
    h.finish()
}

pub fn estimate_focus_roi(
    reader: &PackageReader,
    timepoint: u32,
    visible_channels: &[u32],
    bounds: ClipBounds,
    atlas_slot_capacity: usize,
) -> FocusRoiEstimate {
    let usable_slots = ((atlas_slot_capacity * 9) / 10).max(1);
    estimate_focus_roi_with_budget(reader, timepoint, visible_channels, bounds, usable_slots)
}

pub(crate) fn estimate_focus_roi_with_budget(
    reader: &PackageReader,
    timepoint: u32,
    visible_channels: &[u32],
    bounds: ClipBounds,
    usable_slots: usize,
) -> FocusRoiEstimate {
    let manifest = reader.manifest();
    let payload_bytes = manifest.intensity_type.payload_bytes() as u64;
    if visible_channels.is_empty() || manifest.levels.is_empty() {
        return FocusRoiEstimate {
            target_lod: 0,
            brick_count: 0,
            estimated_bytes: 0,
            fits_l0: true,
        };
    }
    let usable_slots = usable_slots.max(1);
    let mut l0_count = 0usize;
    let mut chosen_lod = manifest.levels.len().saturating_sub(1) as u32;
    let mut chosen_count = 0usize;
    for lod in 0..manifest.levels.len() {
        let (bmin, bmax_excl) = level_brick_range_for_bounds(manifest, lod as u32, Some(bounds));
        let cnt = reader.count_non_constant_bricks_in_range(
            timepoint,
            lod as u32,
            visible_channels,
            bmin,
            bmax_excl,
        );
        if lod == 0 {
            l0_count = cnt;
        }
        chosen_lod = lod as u32;
        chosen_count = cnt;
        if cnt <= usable_slots {
            break;
        }
    }
    FocusRoiEstimate {
        target_lod: chosen_lod,
        brick_count: chosen_count,
        estimated_bytes: (chosen_count as u64).saturating_mul(payload_bytes),
        fits_l0: l0_count <= usable_slots,
    }
}

pub fn default_focus_half_extent_norm(
    manifest: &Manifest,
    visible_channel_count: usize,
    atlas_slot_capacity: usize,
) -> [f64; 3] {
    let dims = manifest.dimensions_xyz;
    let ch = visible_channel_count.max(1) as f64;
    let target_l0_bricks = ((atlas_slot_capacity as f64 * 0.35) / ch).clamp(8.0, 512.0);
    let side_bricks = target_l0_bricks.cbrt();
    let side_voxels = (side_bricks * f64::from(BRICK_CORE_DIM)).clamp(64.0, 512.0);
    let mut out = [0.25; 3];
    for i in 0..3 {
        let dim = f64::from(dims[i].max(1));
        let half = ((side_voxels * 0.5) / dim).clamp(0.05, 0.35);
        out[i] = half;
    }
    out
}
