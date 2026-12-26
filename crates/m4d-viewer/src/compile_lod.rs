use crate::compile::collect_slice_bricks;
use crate::focus::level_brick_range_for_bounds;
use m4d_format::{
    BrickKey, BrickRecord, IntensityType, Manifest, PackageReader, dataset_physical_extent,
};
use m4d_render::{CameraView, ClipBounds, Projection, SlicePlane};
use std::collections::HashSet;

pub(crate) fn cadence_brick_cap(intensity_type: IntensityType) -> usize {
    match intensity_type {
        IntensityType::U8 => 240,
        IntensityType::U16 => 160,
    }
}

pub(crate) fn frame_slot_budget(
    intensity_type: IntensityType,
    atlas_slot_capacity: usize,
    is_playing: bool,
    quality_preference: bool,
    horizon_frames: usize,
) -> usize {
    if is_playing && !quality_preference {
        let vram_per_frame = ((atlas_slot_capacity * 9) / 10) / horizon_frames.max(2);
        vram_per_frame.min(cadence_brick_cap(intensity_type)).max(1)
    } else {
        atlas_slot_capacity.max(1)
    }
}

pub(crate) struct SharedSliceSelection {
    pub ideal_lod: u32,
    pub lod: u32,
    pub per_plane_bricks: Vec<Vec<BrickKey>>,
    pub unique_non_const_keys: HashSet<BrickKey>,
}

pub fn compute_ideal_2d_lod(manifest: &Manifest, planes: &[SlicePlane]) -> u32 {
    let levels = manifest.levels.len();
    if levels <= 1 || planes.is_empty() {
        return 0;
    }
    let sp0 = manifest.level_spacing_micrometers(0);
    let mut best: Option<u32> = None;
    for plane in planes {
        if plane.viewport[0] == 0 || plane.viewport[1] == 0 {
            continue;
        }
        let um_per_px_u = ((2.0 * plane.half_extent_uv[0] * plane.u_axis.length().max(1e-12))
            / f64::from(plane.viewport[0]))
        .max(1e-9);
        let um_per_px_v = ((2.0 * plane.half_extent_uv[1] * plane.v_axis.length().max(1e-12))
            / f64::from(plane.viewport[1]))
        .max(1e-9);
        let u_dir = plane.u_axis.normalize_or_zero();
        let v_dir = plane.v_axis.normalize_or_zero();
        let dir_rate = |d: glam::DVec3, sp: [f64; 3]| -> f64 {
            let rx = d.x / sp[0].max(1e-9);
            let ry = d.y / sp[1].max(1e-9);
            let rz = d.z / sp[2].max(1e-9);
            (rx * rx + ry * ry + rz * rz).sqrt()
        };
        let r0_u = dir_rate(u_dir, sp0);
        let r0_v = dir_rate(v_dir, sp0);
        let mut plane_ideal = 0u32;
        for lod in (0..levels).rev() {
            let spl = manifest.level_spacing_micrometers(lod);
            let mut ok = true;
            for (dir, r0, um_per_px) in [(u_dir, r0_u, um_per_px_u), (v_dir, r0_v, um_per_px_v)] {
                if r0 <= 1e-12 {
                    continue;
                }
                let rl = dir_rate(dir, spl);
                let unchanged = (r0 - rl).abs() <= 1e-9 * r0;
                let sharp = rl > 1e-12 && 1.0 / (rl * um_per_px) <= 1.1;
                if !unchanged && !sharp {
                    ok = false;
                    break;
                }
            }
            if ok {
                plane_ideal = lod as u32;
                break;
            }
        }
        best = Some(best.map_or(plane_ideal, |b| b.min(plane_ideal)));
    }
    best.unwrap_or(0)
}

pub(crate) struct SharedSliceOptions<'a> {
    pub timepoint: u32,
    pub atlas_slot_capacity: usize,
    pub show_3d: bool,
    pub is_playing: bool,
    pub quality_preference: bool,
    pub horizon_frames: usize,
    pub non_const_per_lod: &'a [usize],
    pub vol_visible_channels: &'a [u32],
    pub focus_bounds: Option<ClipBounds>,
}

pub(crate) fn choose_shared_slice_lod(
    reader: &PackageReader,
    planes: &[SlicePlane],
    visible_channels: &[u32],
    opts: &SharedSliceOptions<'_>,
) -> SharedSliceSelection {
    let manifest = reader.manifest();
    let max_lod = manifest.levels.len().saturating_sub(1) as u32;
    let ideal = compute_ideal_2d_lod(manifest, planes);
    if visible_channels.is_empty() || planes.is_empty() {
        return SharedSliceSelection {
            ideal_lod: ideal,
            lod: ideal,
            per_plane_bricks: vec![Vec::new(); planes.len()],
            unique_non_const_keys: HashSet::new(),
        };
    }

    let total_budget = frame_slot_budget(
        manifest.intensity_type,
        opts.atlas_slot_capacity,
        opts.is_playing,
        opts.quality_preference,
        opts.horizon_frames,
    );
    let coarsest_3d_base = if opts.show_3d {
        opts.non_const_per_lod
            .get(max_lod as usize)
            .copied()
            .unwrap_or(0)
    } else {
        0
    };
    let coarsest_range = if opts.show_3d {
        Some(level_brick_range_for_bounds(
            manifest,
            max_lod,
            opts.focus_bounds,
        ))
    } else {
        None
    };

    for lod in ideal..=max_lod {
        let mut per_plane_bricks = Vec::with_capacity(planes.len());
        let mut unique_non_const_keys = HashSet::new();
        let mut exceeded = false;
        for plane in planes {
            let mut bricks = Vec::new();
            collect_slice_bricks(
                manifest,
                plane,
                opts.timepoint,
                lod,
                visible_channels,
                &mut bricks,
            );
            for &k in &bricks {
                if reader
                    .lookup_brick(k)
                    .is_ok_and(BrickRecord::needs_atlas_slot)
                {
                    unique_non_const_keys.insert(k);
                    if lod < max_lod
                        && unique_non_const_keys.len().saturating_add(coarsest_3d_base)
                            > total_budget
                    {
                        exceeded = true;
                        break;
                    }
                }
            }
            if exceeded {
                break;
            }
            per_plane_bricks.push(bricks);
        }
        if exceeded {
            continue;
        }

        let min_3d_extra = if opts.show_3d {
            if lod == max_lod
                && let Some((bmin, bmax_excl)) = coarsest_range
            {
                let overlap = unique_non_const_keys
                    .iter()
                    .filter(|k| {
                        opts.vol_visible_channels.binary_search(&k.c).is_ok()
                            && k.bx >= bmin[0]
                            && k.bx < bmax_excl[0]
                            && k.by >= bmin[1]
                            && k.by < bmax_excl[1]
                            && k.bz >= bmin[2]
                            && k.bz < bmax_excl[2]
                    })
                    .count();
                coarsest_3d_base.saturating_sub(overlap)
            } else {
                coarsest_3d_base
            }
        } else {
            0
        };

        if unique_non_const_keys.len().saturating_add(min_3d_extra) <= total_budget
            || lod == max_lod
        {
            return SharedSliceSelection {
                ideal_lod: ideal,
                lod,
                per_plane_bricks,
                unique_non_const_keys,
            };
        }
    }

    SharedSliceSelection {
        ideal_lod: ideal,
        lod: max_lod,
        per_plane_bricks: vec![Vec::new(); planes.len()],
        unique_non_const_keys: HashSet::new(),
    }
}

pub(crate) fn choose_coarse_base_lod_for_budget(
    manifest: &Manifest,
    visible_channels: usize,
    atlas_slot_capacity: usize,
) -> u32 {
    let ch_count = visible_channels.max(1);
    let max_bricks = 48usize.min(atlas_slot_capacity.max(1));
    for (lod, level) in manifest.levels.iter().enumerate() {
        let g = level.brick_grid_xyz();
        let bricks = (g[0] as usize)
            .saturating_mul(g[1] as usize)
            .saturating_mul(g[2] as usize)
            .saturating_mul(ch_count);
        if bricks <= max_bricks {
            return lod as u32;
        }
    }
    manifest.levels.len().saturating_sub(1) as u32
}

pub fn choose_resident_tail_floor_with_counts(
    non_const_per_lod: &[usize],
    atlas_slot_capacity: usize,
    is_playing: bool,
) -> Option<u32> {
    if is_playing || non_const_per_lod.is_empty() || atlas_slot_capacity == 0 {
        return None;
    }
    let tail_budget = ((atlas_slot_capacity * 90) / 100).max(1);
    let mut sum = 0usize;
    let mut floor = None;
    for lod in (0..non_const_per_lod.len()).rev() {
        let next = sum.saturating_add(non_const_per_lod[lod]);
        if next <= tail_budget || (floor.is_none() && next <= atlas_slot_capacity) {
            sum = next;
            floor = Some(lod as u32);
        } else {
            break;
        }
    }
    floor
}

pub(crate) fn compute_extra_3d_per_lod(
    manifest: &Manifest,
    base_non_const_per_lod: &[usize],
    slice_lod: Option<u32>,
    slice_non_const_keys: &HashSet<BrickKey>,
    vol_visible_channels: &[u32],
    focus_bounds: Option<ClipBounds>,
) -> Vec<usize> {
    let mut extra = base_non_const_per_lod.to_vec();
    if let Some(slod) = slice_lod
        && !slice_non_const_keys.is_empty()
        && let Some(slot) = extra.get_mut(slod as usize)
    {
        let (bmin, bmax_excl) = level_brick_range_for_bounds(manifest, slod, focus_bounds);
        let overlap = slice_non_const_keys
            .iter()
            .filter(|k| {
                k.lod == slod
                    && vol_visible_channels.binary_search(&k.c).is_ok()
                    && k.bx >= bmin[0]
                    && k.bx < bmax_excl[0]
                    && k.by >= bmin[1]
                    && k.by < bmax_excl[1]
                    && k.bz >= bmin[2]
                    && k.bz < bmax_excl[2]
            })
            .count();
        *slot = slot.saturating_sub(overlap);
    }
    extra
}

pub(crate) fn leftover_3d_slot_budget(
    intensity_type: IntensityType,
    atlas_slot_capacity: usize,
    slice_slots: usize,
    min_3d_extra: usize,
    is_playing: bool,
    quality_preference: bool,
    horizon_frames: usize,
) -> usize {
    if is_playing && !quality_preference {
        let frame_total = frame_slot_budget(
            intensity_type,
            atlas_slot_capacity,
            true,
            false,
            horizon_frames,
        );
        return frame_total.saturating_sub(slice_slots);
    }
    if is_playing {
        return atlas_slot_capacity.saturating_sub(slice_slots);
    }
    let soft_total = ((atlas_slot_capacity * 9) / 10).max(1);
    let total_budget = if slice_slots.saturating_add(min_3d_extra) > soft_total {
        atlas_slot_capacity
    } else {
        soft_total
    };
    total_budget.saturating_sub(slice_slots)
}

fn view_world_per_px(
    manifest: &Manifest,
    view: &CameraView,
    focus_bounds: Option<ClipBounds>,
) -> f64 {
    let vp_w = f64::from(view.viewport[0].max(1));
    let vp_h = f64::from(view.viewport[1].max(1));
    let extent = dataset_physical_extent(manifest);
    let (bmin, bmax) = if let Some(fb) = focus_bounds.map(ClipBounds::clamped) {
        (
            glam::DVec3::new(
                extent.x * fb.min_norm[0],
                extent.y * fb.min_norm[1],
                extent.z * fb.min_norm[2],
            ),
            glam::DVec3::new(
                extent.x * fb.max_norm[0],
                extent.y * fb.max_norm[1],
                extent.z * fb.max_norm[2],
            ),
        )
    } else {
        (glam::DVec3::ZERO, extent)
    };
    match view.projection {
        Projection::Orthographic { half_height } => (2.0 * half_height) / vp_h,
        Projection::Perspective { vertical_fov_rad } => {
            let nearest = glam::DVec3::new(
                view.eye_world.x.clamp(bmin.x, bmax.x),
                view.eye_world.y.clamp(bmin.y, bmax.y),
                view.eye_world.z.clamp(bmin.z, bmax.z),
            );
            let dist = (nearest - view.eye_world)
                .dot(view.forward())
                .max((nearest - view.eye_world).length())
                .max(view.near.max(1e-3));
            (2.0 * dist * (vertical_fov_rad * 0.5).tan()) / vp_h
        }
        Projection::Frustum {
            tan_left,
            tan_right,
            tan_bottom,
            tan_top,
        } => {
            let nearest = glam::DVec3::new(
                view.eye_world.x.clamp(bmin.x, bmax.x),
                view.eye_world.y.clamp(bmin.y, bmax.y),
                view.eye_world.z.clamp(bmin.z, bmax.z),
            );
            let dist = (nearest - view.eye_world)
                .dot(view.forward())
                .max((nearest - view.eye_world).length())
                .max(view.near.max(1e-9));
            let w_per_px = (dist * (tan_right - tan_left).abs()) / vp_w;
            let h_per_px = (dist * (tan_top - tan_bottom).abs()) / vp_h;
            w_per_px.min(h_per_px)
        }
    }
}

fn target_volume_vox_per_px(
    manifest: &Manifest,
    views: &[&CameraView],
    focus_bounds: Option<ClipBounds>,
) -> f64 {
    let world_per_px = views
        .iter()
        .map(|v| view_world_per_px(manifest, v, focus_bounds))
        .fold(f64::INFINITY, f64::min);
    let world_per_px = if world_per_px.is_finite() {
        world_per_px
    } else {
        1.0
    };
    let sp = manifest.effective_spacing_micrometers();
    let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-9);
    (world_per_px / min_sp * 0.65).max(1.0)
}

pub(crate) fn compute_ideal_volume_lod(
    manifest: &Manifest,
    views: &[&CameraView],
    focus_bounds: Option<ClipBounds>,
) -> u32 {
    let max_lod = manifest.levels.len().saturating_sub(1) as u32;
    let target_vox_per_px = target_volume_vox_per_px(manifest, views, focus_bounds);
    let mut chosen = 0u32;
    for lod in 0..=max_lod {
        let lvl = &manifest.levels[lod as usize];
        let scale =
            f64::from(lvl.scale_xyz[0].max(lvl.scale_xyz[1]).max(lvl.scale_xyz[2])).max(1.0);
        if scale <= target_vox_per_px {
            chosen = lod;
        }
    }
    chosen
}

pub(crate) fn choose_volume_lod_for_views_with_budget(
    manifest: &Manifest,
    non_const_per_lod: &[usize],
    views: &[&CameraView],
    usable_slots: usize,
    previous_lod: Option<u32>,
    focus_bounds: Option<ClipBounds>,
) -> u32 {
    let max_lod = manifest.levels.len().saturating_sub(1) as u32;
    let fits = |lod: u32| -> bool {
        non_const_per_lod
            .get(lod as usize)
            .copied()
            .unwrap_or(usize::MAX)
            <= usable_slots
    };
    let mut min_lod = max_lod;
    for lod in 0..=max_lod {
        if fits(lod) {
            min_lod = lod;
            break;
        }
    }

    let target_vox_per_px = target_volume_vox_per_px(manifest, views, focus_bounds);
    let level_scale = |lod: u32| -> f64 {
        let lvl = &manifest.levels[lod as usize];
        f64::from(lvl.scale_xyz[0].max(lvl.scale_xyz[1]).max(lvl.scale_xyz[2])).max(1.0)
    };

    if let Some(prev) = previous_lod {
        let mut lod = prev.clamp(min_lod, max_lod);
        if !fits(lod) {
            lod = (lod..=max_lod)
                .find(|&l| fits(l))
                .or_else(|| (min_lod..lod).rev().find(|&l| fits(l)))
                .unwrap_or(max_lod);
        }
        while lod > min_lod && level_scale(lod) / target_vox_per_px > 1.10 {
            if let Some(finer) = (min_lod..lod).rev().find(|&l| fits(l)) {
                lod = finer;
            } else {
                break;
            }
        }
        while lod < max_lod {
            let Some(coarser) = ((lod + 1)..=max_lod).find(|&l| fits(l)) else {
                break;
            };
            if level_scale(coarser) / target_vox_per_px < 0.90 {
                lod = coarser;
            } else {
                break;
            }
        }
        return lod;
    }

    let mut chosen = min_lod;
    for lod in min_lod..=max_lod {
        if fits(lod) && level_scale(lod) <= target_vox_per_px {
            chosen = lod;
        }
    }
    chosen
}
