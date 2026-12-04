use crate::focus::{focus_bounds_signature, level_brick_range_for_bounds, quantize_focus_bounds};
use crate::state::{PanelKind, ViewerState};
use m4d_format::{
    BRICK_CORE_DIM, BrickKey, Manifest, PackageReader, dataset_physical_extent, physical_to_voxel,
};
use m4d_render::{CameraView, ClipBounds, Projection, SlicePlane};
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
    pub slice_lods: [u32; 3],
    pub slice_bricks: [Vec<BrickKey>; 3],
    pub show_3d: bool,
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
        self.tail_floor.hash(&mut h);
        self.slice_visible.hash(&mut h);
        self.slice_lods.hash(&mut h);
        for (vis, bricks) in self.slice_visible.iter().zip(self.slice_bricks.iter()) {
            if *vis {
                bricks.len().hash(&mut h);
                bricks.first().hash(&mut h);
                bricks.last().hash(&mut h);
            }
        }
        self.show_3d.hash(&mut h);
        self.volume_lod.hash(&mut h);
        self.volume_bricks.len().hash(&mut h);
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

#[derive(Debug, Clone, Copy)]
pub struct SliceLodOptions {
    pub timepoint: u32,
    pub atlas_slot_capacity: usize,
    pub show_3d: bool,
    pub is_playing: bool,
    pub horizon_frames: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct VolumeLodOptions {
    pub atlas_slot_capacity: usize,
    pub timepoint: u32,
    pub is_playing: bool,
    pub quality_preference: bool,
    pub horizon_frames: usize,
    pub previous_lod: Option<u32>,
}

pub fn choose_slice_lod(
    reader: &PackageReader,
    plane: &SlicePlane,
    visible_channels: &[u32],
    opts: SliceLodOptions,
) -> u32 {
    let manifest = reader.manifest();
    let max_non_const = if opts.is_playing {
        (opts.atlas_slot_capacity / (opts.horizon_frames.max(2) * 4)).clamp(16, 256)
    } else if opts.show_3d {
        (opts.atlas_slot_capacity / 6).clamp(64, 1536)
    } else {
        ((opts.atlas_slot_capacity * 3) / 4).clamp(64, 4096)
    };
    let mut scratch = Vec::new();
    for lod in 0..manifest.levels.len() {
        scratch.clear();
        collect_slice_bricks(
            manifest,
            plane,
            opts.timepoint,
            lod as u32,
            visible_channels,
            &mut scratch,
        );
        let non_const = scratch
            .iter()
            .filter(|&&k| reader.lookup_brick(k).is_ok_and(|r| !r.is_constant()))
            .count();
        if non_const <= max_non_const {
            return lod as u32;
        }
    }
    manifest.levels.len().saturating_sub(1) as u32
}

pub fn choose_coarse_base_lod(manifest: &Manifest, visible_channels: usize) -> u32 {
    let ch_count = visible_channels.max(1);
    for (lod, level) in manifest.levels.iter().enumerate() {
        let g = level.brick_grid_xyz();
        let bricks = (g[0] as usize)
            .saturating_mul(g[1] as usize)
            .saturating_mul(g[2] as usize)
            .saturating_mul(ch_count);
        if bricks <= 48 {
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

pub fn choose_volume_lod(
    reader: &PackageReader,
    view: &CameraView,
    visible_channels: &[u32],
    opts: VolumeLodOptions,
) -> u32 {
    let manifest = reader.manifest();
    let counts: Vec<usize> = (0..manifest.levels.len())
        .map(|lod| {
            if visible_channels.is_empty() {
                0
            } else {
                reader.count_non_constant_bricks(opts.timepoint, lod as u32, visible_channels)
            }
        })
        .collect();
    choose_volume_lod_with_counts(manifest, &counts, view, opts, None)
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

fn choose_volume_lod_with_counts(
    manifest: &Manifest,
    non_const_per_lod: &[usize],
    view: &CameraView,
    opts: VolumeLodOptions,
    focus_bounds: Option<ClipBounds>,
) -> u32 {
    choose_volume_lod_for_views(manifest, non_const_per_lod, &[view], opts, focus_bounds)
}

pub(crate) fn choose_volume_lod_for_views(
    manifest: &Manifest,
    non_const_per_lod: &[usize],
    views: &[&CameraView],
    opts: VolumeLodOptions,
    focus_bounds: Option<ClipBounds>,
) -> u32 {
    let usable_slots = if opts.is_playing && !opts.quality_preference {
        (((opts.atlas_slot_capacity * 3) / 4) / opts.horizon_frames.max(2)).clamp(1, 160)
    } else {
        ((opts.atlas_slot_capacity * 9) / 10).max(1)
    };
    let mut min_lod = manifest.levels.len().saturating_sub(1) as u32;
    for (lod, &non_const) in non_const_per_lod.iter().enumerate() {
        if non_const <= usable_slots {
            min_lod = lod as u32;
            break;
        }
    }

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
    let target_vox_per_px = (world_per_px / min_sp * 0.65).max(1.0);
    let max_lod = manifest.levels.len().saturating_sub(1) as u32;
    let level_scale = |lod: u32| -> f64 {
        let lvl = &manifest.levels[lod as usize];
        f64::from(lvl.scale_xyz[0].max(lvl.scale_xyz[1]).max(lvl.scale_xyz[2])).max(1.0)
    };

    if let Some(prev) = opts.previous_lod {
        let mut lod = prev.clamp(min_lod, max_lod);
        while lod > min_lod && level_scale(lod) / target_vox_per_px > 1.10 {
            lod -= 1;
        }
        while lod < max_lod && level_scale(lod + 1) / target_vox_per_px < 0.90 {
            lod += 1;
        }
        return lod;
    }

    let mut chosen = min_lod;
    for (lod, _) in manifest.levels.iter().enumerate().skip(min_lod as usize) {
        if level_scale(lod as u32) <= target_vox_per_px {
            chosen = lod as u32;
        }
    }
    chosen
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

    let focus_bounds = state.active_focus_bounds();
    let focus_sig = focus_bounds_signature(manifest, focus_bounds);
    brick_cache.ensure(reader, timepoint, &visible_channels, focus_bounds);

    let (coarse_lod, coarse_bricks) = if !visible_channels.is_empty() && manifest.levels.len() > 1 {
        let clod = choose_coarse_base_lod(manifest, visible_channels.len());
        let bricks = brick_cache.full_level_bricks(manifest, timepoint, clod, &visible_channels);
        (Some(clod), bricks)
    } else {
        (None, Arc::new(Vec::new()))
    };

    let show_3d =
        state.layout.shows(PanelKind::Volume3D) && viewports.vol3d[0] > 0 && viewports.vol3d[1] > 0;

    let slice_panels = [
        (PanelKind::Xy, viewports.xy),
        (PanelKind::Xz, viewports.xz),
        (PanelKind::Yz, viewports.yz),
    ];
    let needed_slices_for_3d = state.show_slice_planes_3d
        && state.layout.shows(PanelKind::Volume3D)
        && !state.layout.is_single();

    let mut slice_visible = [false; 3];
    let mut slice_lods = [0u32; 3];
    let mut slice_bricks: [Vec<BrickKey>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for (idx, (kind, vp)) in slice_panels.iter().enumerate() {
        if (!state.layout.shows(*kind) && !needed_slices_for_3d) || vp[0] == 0 || vp[1] == 0 {
            continue;
        }
        slice_visible[idx] = true;
        let plane = state.slices.to_slice_plane(*kind, *vp);
        let lod = choose_slice_lod(
            reader,
            &plane,
            &visible_channels,
            SliceLodOptions {
                timepoint,
                atlas_slot_capacity,
                show_3d,
                is_playing,
                horizon_frames,
            },
        );
        slice_lods[idx] = lod;
        if !visible_channels.is_empty() {
            collect_slice_bricks(
                manifest,
                &plane,
                timepoint,
                lod,
                &visible_channels,
                &mut slice_bricks[idx],
            );
        }
    }

    let vol_view = state.camera.to_camera_view(viewports.vol3d);
    let volume_lod = if show_3d {
        choose_volume_lod_with_counts(
            manifest,
            brick_cache.non_const_counts(),
            &vol_view,
            VolumeLodOptions {
                atlas_slot_capacity,
                timepoint,
                is_playing,
                quality_preference,
                horizon_frames,
                previous_lod: previous_volume_lod,
            },
            focus_bounds,
        )
    } else {
        manifest.levels.len().saturating_sub(1) as u32
    };

    let volume_bricks = if show_3d && !visible_channels.is_empty() {
        brick_cache.level_bricks(
            manifest,
            timepoint,
            volume_lod,
            &visible_channels,
            focus_bounds,
        )
    } else {
        Arc::new(Vec::new())
    };

    let tail_floor = if !visible_channels.is_empty() {
        choose_resident_tail_floor_with_counts(
            brick_cache.non_const_counts(),
            atlas_slot_capacity,
            is_playing,
        )
    } else {
        None
    };

    let mut tail_levels = Vec::new();
    if let Some(floor) = tail_floor {
        let max_lod = manifest.levels.len().saturating_sub(1) as u32;
        for lod in (floor..=max_lod).rev() {
            let bricks =
                brick_cache.level_bricks(manifest, timepoint, lod, &visible_channels, focus_bounds);
            tail_levels.push((lod, bricks));
        }
    }

    FrameBrickPlan {
        timepoint,
        visible_channels,
        focus_sig,
        coarse_lod,
        coarse_bricks,
        slice_visible,
        slice_lods,
        slice_bricks,
        show_3d,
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
