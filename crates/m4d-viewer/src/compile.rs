use crate::compile_lod::{
    SharedSliceOptions, choose_coarse_base_lod_for_budget, choose_resident_tail_floor_with_counts,
    choose_shared_slice_lod, choose_volume_lod_for_views_with_budget, compute_extra_3d_per_lod,
    compute_ideal_volume_lod, leftover_3d_slot_budget,
};
use crate::focus::{focus_bounds_signature, level_brick_range_for_bounds, quantize_focus_bounds};
use crate::state::{PanelKind, ViewerState};
use m4d_format::{BRICK_CORE_DIM, BrickKey, Manifest, PackageReader, physical_to_voxel};
use m4d_render::{ClipBounds, MAX_VOLUME_CHANNELS, SlicePlane};
use std::collections::HashSet;
use std::sync::Arc;

type PlanCacheKey = (u32, Vec<u32>, Option<[u32; 6]>);

#[derive(Debug, Default)]
pub struct PlanBrickCache {
    key: Option<PlanCacheKey>,
    full_key: Option<(u32, Vec<u32>)>,
    non_const_per_lod: Vec<usize>,
    level_bricks: Vec<Option<Arc<Vec<BrickKey>>>>,
    full_level_bricks: Vec<Option<Arc<Vec<BrickKey>>>>,
}

impl PlanBrickCache {
    pub(crate) fn ensure(
        &mut self,
        reader: &PackageReader,
        timepoint: u32,
        visible_channels: &[u32],
        focus_bounds: Option<ClipBounds>,
    ) {
        let manifest = reader.manifest();
        let levels = manifest.levels.len();
        let same_full = self
            .full_key
            .as_ref()
            .is_some_and(|(t, ch)| *t == timepoint && ch.as_slice() == visible_channels);
        if !same_full {
            self.full_level_bricks = vec![None; levels];
            self.full_key = Some((timepoint, visible_channels.to_vec()));
        }
        let fq = quantize_focus_bounds(focus_bounds);
        let same = self.key.as_ref().is_some_and(|(t, ch, prev_f)| {
            *t == timepoint && ch.as_slice() == visible_channels && *prev_f == fq
        });
        if same {
            return;
        }
        self.non_const_per_lod.clear();
        self.non_const_per_lod.reserve(levels);
        for lod in 0..levels {
            let cnt = if visible_channels.is_empty() {
                0
            } else if fq.is_some() {
                let (bmin, bmax_excl) =
                    level_brick_range_for_bounds(manifest, lod as u32, focus_bounds);
                reader.count_non_constant_bricks_in_range(
                    timepoint,
                    lod as u32,
                    visible_channels,
                    bmin,
                    bmax_excl,
                )
            } else {
                reader.count_non_constant_bricks(timepoint, lod as u32, visible_channels)
            };
            self.non_const_per_lod.push(cnt);
        }
        self.level_bricks = vec![None; levels];
        self.key = Some((timepoint, visible_channels.to_vec(), fq));
    }

    pub(crate) fn non_const_counts(&self) -> &[usize] {
        &self.non_const_per_lod
    }

    pub(crate) fn level_bricks(
        &mut self,
        manifest: &Manifest,
        timepoint: u32,
        lod: u32,
        visible_channels: &[u32],
        focus_bounds: Option<ClipBounds>,
    ) -> Arc<Vec<BrickKey>> {
        let idx = lod as usize;
        if let Some(Some(cached)) = self.level_bricks.get(idx) {
            return Arc::clone(cached);
        }
        let mut bricks = Vec::new();
        if !visible_channels.is_empty() && idx < manifest.levels.len() {
            let (bmin, bmax_excl) = level_brick_range_for_bounds(manifest, lod, focus_bounds);
            collect_volume_bricks_in_range(
                timepoint,
                lod,
                visible_channels,
                bmin,
                bmax_excl,
                &mut bricks,
            );
        }
        let arc = Arc::new(bricks);
        if let Some(slot) = self.level_bricks.get_mut(idx) {
            *slot = Some(Arc::clone(&arc));
        }
        arc
    }

    pub(crate) fn full_level_bricks(
        &mut self,
        manifest: &Manifest,
        timepoint: u32,
        lod: u32,
        visible_channels: &[u32],
    ) -> Arc<Vec<BrickKey>> {
        let same_full = self
            .full_key
            .as_ref()
            .is_some_and(|(t, ch)| *t == timepoint && ch.as_slice() == visible_channels);
        if !same_full {
            self.full_level_bricks = vec![None; manifest.levels.len()];
            self.full_key = Some((timepoint, visible_channels.to_vec()));
        }
        let idx = lod as usize;
        if let Some(Some(cached)) = self.full_level_bricks.get(idx) {
            return Arc::clone(cached);
        }
        let mut bricks = Vec::new();
        if !visible_channels.is_empty() && idx < manifest.levels.len() {
            let grid = manifest.levels[idx].brick_grid_xyz();
            collect_volume_bricks_in_range(
                timepoint,
                lod,
                visible_channels,
                [0, 0, 0],
                grid,
                &mut bricks,
            );
        }
        let arc = Arc::new(bricks);
        if let Some(slot) = self.full_level_bricks.get_mut(idx) {
            *slot = Some(Arc::clone(&arc));
        }
        arc
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PanelViewports {
    pub xy: [u32; 2],
    pub xz: [u32; 2],
    pub yz: [u32; 2],
    pub vol3d: [u32; 2],
}

impl Default for PanelViewports {
    fn default() -> Self {
        Self {
            xy: [512, 512],
            xz: [512, 512],
            yz: [512, 512],
            vol3d: [512, 512],
        }
    }
}

#[derive(Debug, Clone)]
pub struct FrameBrickPlan {
    pub timepoint: u32,
    pub visible_channels: Vec<u32>,
    pub focus_sig: u64,
    pub coarse_lod: Option<u32>,
    pub coarse_bricks: Arc<Vec<BrickKey>>,
    pub slice_visible: [bool; 3],
    pub ideal_slice_lod: Option<u32>,
    pub planned_slice_lod: Option<u32>,
    pub slice_lods: [u32; 3],
    pub slice_bricks: [Vec<BrickKey>; 3],
    pub slice_non_const_slots: usize,
    pub show_3d: bool,
    pub ideal_volume_lod: Option<u32>,
    pub volume_lod: u32,
    pub volume_bricks: Arc<Vec<BrickKey>>,
    pub tail_floor: Option<u32>,
    pub tail_levels: Vec<(u32, Arc<Vec<BrickKey>>)>,
}

impl FrameBrickPlan {
    pub fn target_bricks_dedup(&self) -> Vec<BrickKey> {
        let visible_slices = self.slice_visible.iter().filter(|&&v| v).count();
        if self.show_3d && visible_slices == 0 {
            return self.volume_bricks.as_ref().clone();
        }
        if !self.show_3d && visible_slices == 1 {
            for (vis, bricks) in self.slice_visible.iter().zip(self.slice_bricks.iter()) {
                if *vis {
                    return bricks.clone();
                }
            }
        }
        let cap = self.volume_bricks.len() + self.slice_bricks.iter().map(Vec::len).sum::<usize>();
        let mut seen = HashSet::with_capacity(cap);
        let mut out = Vec::with_capacity(cap);
        for (vis, bricks) in self.slice_visible.iter().zip(self.slice_bricks.iter()) {
            if !*vis {
                continue;
            }
            for &k in bricks {
                if seen.insert(k) {
                    out.push(k);
                }
            }
        }
        if self.show_3d {
            for &k in self.volume_bricks.iter() {
                if seen.insert(k) {
                    out.push(k);
                }
            }
        }
        out
    }

    pub fn signature_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.timepoint.hash(&mut h);
        self.visible_channels.hash(&mut h);
        self.focus_sig.hash(&mut h);
        self.coarse_lod.hash(&mut h);
        self.coarse_bricks.hash(&mut h);
        self.tail_floor.hash(&mut h);
        self.slice_visible.hash(&mut h);
        self.slice_lods.hash(&mut h);
        for (vis, bricks) in self.slice_visible.iter().zip(self.slice_bricks.iter()) {
            if *vis {
                bricks.hash(&mut h);
            }
        }
        self.show_3d.hash(&mut h);
        self.volume_lod.hash(&mut h);
        self.volume_bricks.hash(&mut h);
        h.finish()
    }

    pub fn has_any_visible_panel(&self) -> bool {
        self.show_3d || self.slice_visible.iter().any(|&v| v)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FramePlanOptions {
    pub viewports: PanelViewports,
    pub atlas_slot_capacity: usize,
    pub is_playing: bool,
    pub quality_preference: bool,
    pub horizon_frames: usize,
    pub timepoint: u32,
    pub previous_volume_lod: Option<u32>,
}

pub fn compile_frame_plan(
    reader: &PackageReader,
    state: &ViewerState,
    opts: FramePlanOptions,
) -> FrameBrickPlan {
    let mut temp_cache = PlanBrickCache::default();
    compile_frame_plan_cached(reader, state, opts, &mut temp_cache)
}

pub fn compile_frame_plan_cached(
    reader: &PackageReader,
    state: &ViewerState,
    opts: FramePlanOptions,
    brick_cache: &mut PlanBrickCache,
) -> FrameBrickPlan {
    let FramePlanOptions {
        viewports,
        atlas_slot_capacity,
        is_playing,
        quality_preference,
        horizon_frames,
        timepoint,
        previous_volume_lod,
    } = opts;
    let manifest = reader.manifest();
    let visible_channels: Vec<u32> = state
        .channels
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.visible.then_some(i as u32))
        .collect();
    let vol_visible = &visible_channels[..visible_channels.len().min(MAX_VOLUME_CHANNELS)];

    let show_3d =
        state.layout.shows(PanelKind::Volume3D) && viewports.vol3d[0] > 0 && viewports.vol3d[1] > 0;
    let focus_bounds = if show_3d {
        state.active_focus_bounds()
    } else {
        None
    };
    let focus_sig = focus_bounds_signature(manifest, focus_bounds);
    if show_3d {
        brick_cache.ensure(reader, timepoint, vol_visible, focus_bounds);
    }

    let slice_panels = [
        (PanelKind::Xy, viewports.xy),
        (PanelKind::Xz, viewports.xz),
        (PanelKind::Yz, viewports.yz),
    ];

    let mut slice_visible = [false; 3];
    let mut slice_lods = [0u32; 3];
    let mut slice_bricks: [Vec<BrickKey>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut vis_indices = Vec::with_capacity(3);
    let mut vis_planes = Vec::with_capacity(3);

    for (idx, (kind, vp)) in slice_panels.iter().enumerate() {
        if !state.layout.shows(*kind) || vp[0] == 0 || vp[1] == 0 {
            continue;
        }
        slice_visible[idx] = true;
        vis_indices.push(idx);
        vis_planes.push(state.slices.to_slice_plane(*kind, *vp));
    }

    let mut ideal_slice_lod: Option<u32> = None;
    let mut shared_slice_lod: Option<u32> = None;
    let mut slice_non_const_keys = HashSet::new();
    if !vis_planes.is_empty() {
        let non_const_counts = if show_3d {
            brick_cache.non_const_counts()
        } else {
            &[]
        };
        let sel = choose_shared_slice_lod(
            reader,
            &vis_planes,
            &visible_channels,
            &SharedSliceOptions {
                timepoint,
                atlas_slot_capacity,
                show_3d,
                is_playing,
                quality_preference,
                horizon_frames,
                non_const_per_lod: non_const_counts,
                vol_visible_channels: vol_visible,
                focus_bounds,
            },
        );
        ideal_slice_lod = Some(sel.ideal_lod);
        shared_slice_lod = Some(sel.lod);
        slice_non_const_keys = sel.unique_non_const_keys;
        for (&idx, bricks) in vis_indices.iter().zip(sel.per_plane_bricks) {
            slice_lods[idx] = sel.lod;
            slice_bricks[idx] = bricks;
        }
    }
    let slice_non_const_slots = slice_non_const_keys.len();

    let (ideal_volume_lod, volume_lod, volume_bricks, tail_floor, tail_levels) = if show_3d {
        let vol_view = state.camera.to_camera_view(viewports.vol3d);
        let ideal_vlod = compute_ideal_volume_lod(manifest, &[&vol_view], focus_bounds);
        let extra_3d = compute_extra_3d_per_lod(
            manifest,
            brick_cache.non_const_counts(),
            shared_slice_lod,
            &slice_non_const_keys,
            vol_visible,
            focus_bounds,
        );
        let min_3d_extra = extra_3d.last().copied().unwrap_or(0);
        let usable_for_3d = leftover_3d_slot_budget(
            manifest.intensity_type,
            atlas_slot_capacity,
            slice_non_const_slots,
            min_3d_extra,
            is_playing,
            quality_preference,
            horizon_frames,
        );
        let vlod = choose_volume_lod_for_views_with_budget(
            manifest,
            &extra_3d,
            &[&vol_view],
            usable_for_3d,
            previous_volume_lod,
            focus_bounds,
        );
        let vbricks = if !vol_visible.is_empty() {
            brick_cache.level_bricks(manifest, timepoint, vlod, vol_visible, focus_bounds)
        } else {
            Arc::new(Vec::new())
        };
        let leftover_for_tail = atlas_slot_capacity.saturating_sub(slice_non_const_slots);
        let tfloor = if !vol_visible.is_empty() {
            choose_resident_tail_floor_with_counts(&extra_3d, leftover_for_tail, is_playing)
        } else {
            None
        };
        let mut tlevels = Vec::new();
        if let Some(floor) = tfloor {
            let max_lod = manifest.levels.len().saturating_sub(1) as u32;
            for lod in (floor..=max_lod).rev() {
                let bricks =
                    brick_cache.level_bricks(manifest, timepoint, lod, vol_visible, focus_bounds);
                tlevels.push((lod, bricks));
            }
        }
        (Some(ideal_vlod), vlod, vbricks, tfloor, tlevels)
    } else {
        (
            None,
            manifest.levels.len().saturating_sub(1) as u32,
            Arc::new(Vec::new()),
            None,
            Vec::new(),
        )
    };

    let (coarse_lod, coarse_bricks) = if is_playing
        || visible_channels.is_empty()
        || manifest.levels.len() <= 1
    {
        (None, Arc::new(Vec::new()))
    } else if show_3d {
        let coarse_channels = if vis_planes.is_empty() {
            vol_visible
        } else {
            &visible_channels
        };
        let clod =
            choose_coarse_base_lod_for_budget(manifest, coarse_channels.len(), atlas_slot_capacity);
        if clod > volume_lod
            || shared_slice_lod.is_some_and(|slod| slod < clod)
            || focus_bounds.is_some()
        {
            let bricks = brick_cache.full_level_bricks(manifest, timepoint, clod, coarse_channels);
            (Some(clod), bricks)
        } else {
            (None, Arc::new(Vec::new()))
        }
    } else if !vis_planes.is_empty() {
        let clod = choose_coarse_base_lod_for_budget(
            manifest,
            visible_channels.len(),
            atlas_slot_capacity,
        );
        if shared_slice_lod.is_some_and(|slod| slod < clod) {
            let mut seen = HashSet::new();
            let mut cbricks = Vec::new();
            let mut scratch = Vec::new();
            for plane in &vis_planes {
                scratch.clear();
                collect_slice_bricks(
                    manifest,
                    plane,
                    timepoint,
                    clod,
                    &visible_channels,
                    &mut scratch,
                );
                for &k in &scratch {
                    if seen.insert(k) {
                        cbricks.push(k);
                    }
                }
            }
            (Some(clod), Arc::new(cbricks))
        } else {
            (None, Arc::new(Vec::new()))
        }
    } else {
        (None, Arc::new(Vec::new()))
    };

    FrameBrickPlan {
        timepoint,
        visible_channels,
        focus_sig,
        coarse_lod,
        coarse_bricks,
        slice_visible,
        ideal_slice_lod,
        planned_slice_lod: shared_slice_lod,
        slice_lods,
        slice_bricks,
        slice_non_const_slots,
        show_3d,
        ideal_volume_lod,
        volume_lod,
        volume_bricks,
        tail_floor,
        tail_levels,
    }
}

pub fn collect_slice_bricks(
    manifest: &Manifest,
    plane: &SlicePlane,
    t: u32,
    lod: u32,
    visible_channels: &[u32],
    out: &mut Vec<BrickKey>,
) {
    let level = &manifest.levels[lod as usize];
    let grid = level.brick_grid_xyz();
    let corners = [
        plane.pixel_to_world(0.0, 0.0),
        plane.pixel_to_world(f64::from(plane.viewport[0]), 0.0),
        plane.pixel_to_world(0.0, f64::from(plane.viewport[1])),
        plane.pixel_to_world(f64::from(plane.viewport[0]), f64::from(plane.viewport[1])),
    ];
    let mut vmin = [f64::INFINITY; 3];
    let mut vmax = [f64::NEG_INFINITY; 3];
    for c in corners {
        let v = physical_to_voxel(manifest, c);
        vmin[0] = vmin[0].min(v.x);
        vmin[1] = vmin[1].min(v.y);
        vmin[2] = vmin[2].min(v.z);
        vmax[0] = vmax[0].max(v.x);
        vmax[1] = vmax[1].max(v.y);
        vmax[2] = vmax[2].max(v.z);
    }
    let scale = level.scale_xyz;
    let dims = level.dimensions_xyz;
    let mut bmin = [0u32; 3];
    let mut bmax = [0u32; 3];
    for axis in 0..3 {
        let lo = (vmin[axis] / f64::from(scale[axis])).floor() as i64;
        let hi = (vmax[axis] / f64::from(scale[axis])).floor() as i64;
        if hi < 0 || lo >= i64::from(dims[axis]) {
            return;
        }
        let clo = lo.clamp(0, i64::from(dims[axis].saturating_sub(1))) as u32;
        let chi = hi.clamp(0, i64::from(dims[axis].saturating_sub(1))) as u32;
        bmin[axis] = (clo / BRICK_CORE_DIM).min(grid[axis].saturating_sub(1));
        bmax[axis] = (chi / BRICK_CORE_DIM).min(grid[axis].saturating_sub(1));
    }

    let ls = manifest.level_spacing_micrometers(lod as usize);
    let core_f = f64::from(BRICK_CORE_DIM);
    let u_unit = plane.u_axis.normalize_or_zero();
    let v_unit = plane.v_axis.normalize_or_zero();
    let n_unit = plane.normal();
    let u_scale = plane.u_axis.length().max(1e-12);
    let v_scale = plane.v_axis.length().max(1e-12);
    let half_u = plane.half_extent_uv[0] * u_scale;
    let half_v = plane.half_extent_uv[1] * v_scale;

    let mut intersecting = Vec::new();
    for bz in bmin[2]..=bmax[2] {
        let z0 = f64::from(bz * BRICK_CORE_DIM);
        let z1 = f64::from(((bz + 1) * BRICK_CORE_DIM).min(dims[2]));
        let cz = 0.5 * (z0 + z1) * ls[2];
        let hz = (0.5 * (z1 - z0) + 1.0).min(core_f) * ls[2];
        for by in bmin[1]..=bmax[1] {
            let y0 = f64::from(by * BRICK_CORE_DIM);
            let y1 = f64::from(((by + 1) * BRICK_CORE_DIM).min(dims[1]));
            let cy = 0.5 * (y0 + y1) * ls[1];
            let hy = (0.5 * (y1 - y0) + 1.0).min(core_f) * ls[1];
            for bx in bmin[0]..=bmax[0] {
                let x0 = f64::from(bx * BRICK_CORE_DIM);
                let x1 = f64::from(((bx + 1) * BRICK_CORE_DIM).min(dims[0]));
                let cx = 0.5 * (x0 + x1) * ls[0];
                let hx = (0.5 * (x1 - x0) + 1.0).min(core_f) * ls[0];

                let rel = glam::DVec3::new(cx, cy, cz) - plane.origin_world;
                let r_n = n_unit.x.abs() * hx + n_unit.y.abs() * hy + n_unit.z.abs() * hz;
                if rel.dot(n_unit).abs() > r_n {
                    continue;
                }
                let r_u = u_unit.x.abs() * hx + u_unit.y.abs() * hy + u_unit.z.abs() * hz;
                if rel.dot(u_unit).abs() > half_u + r_u {
                    continue;
                }
                let r_v = v_unit.x.abs() * hx + v_unit.y.abs() * hy + v_unit.z.abs() * hz;
                if rel.dot(v_unit).abs() > half_v + r_v {
                    continue;
                }
                intersecting.push((bx, by, bz));
            }
        }
    }

    for &c in visible_channels {
        for &(bx, by, bz) in &intersecting {
            out.push(BrickKey {
                t,
                c,
                lod,
                bx,
                by,
                bz,
            });
        }
    }
}

fn collect_volume_bricks_in_range(
    t: u32,
    lod: u32,
    visible_channels: &[u32],
    bmin: [u32; 3],
    bmax_excl: [u32; 3],
    out: &mut Vec<BrickKey>,
) {
    for &c in visible_channels {
        for bz in bmin[2]..bmax_excl[2] {
            for by in bmin[1]..bmax_excl[1] {
                for bx in bmin[0]..bmax_excl[0] {
                    out.push(BrickKey {
                        t,
                        c,
                        lod,
                        bx,
                        by,
                        bz,
                    });
                }
            }
        }
    }
}
