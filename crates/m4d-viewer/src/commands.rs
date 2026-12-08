use crate::state::{
    AxisSnap, BackgroundPreset, ChannelSelection, LayoutMode, MemoryBudgets, PanelKind, ViewerState,
};
use glam::DVec3;
use m4d_format::{Manifest, PhysicalUnit, dataset_physical_extent};
use m4d_render::{ClipBounds, Colormap, Filtering, JitterMode, LightingParams, RenderMode};

#[derive(Debug, Clone)]
pub enum ViewerCommand {
    SetLayout(LayoutMode),
    ToggleMaximizePanel(PanelKind),
    PairPanelWith3D(PanelKind),
    FlipFourPanel,
    SetActivePanel(PanelKind),
    SetTimepoint(u32),
    StepTimepoint(i32),
    Orbit3D {
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
    },
    Roll3D(f64),
    Pan3D {
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
    },
    Zoom3D {
        factor: f64,
    },
    MoveCameraLocal {
        local_xyz: DVec3,
        dt: f64,
    },
    Center3DOn(DVec3),
    Snap3DAxis(AxisSnap),
    ResetCamera,
    ResetViewAll,
    SetProjectionOrtho(bool),
    PanSlice {
        kind: PanelKind,
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
    },
    RotateSliceOblique {
        kind: PanelKind,
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
        anchor_px: Option<[f64; 2]>,
    },
    ZoomSlice {
        kind: PanelKind,
        factor: f64,
        anchor_px: Option<[f64; 2]>,
        viewport: [u32; 2],
    },
    ScrollSliceDepth {
        kind: PanelKind,
        delta_voxels: f64,
    },
    MoveSliceLocal {
        kind: PanelKind,
        local_xyz: DVec3,
        dt: f64,
    },
    CenterSlicesOn(DVec3),
    SetSliceCursor(DVec3),
    ResetSlices,
    SelectChannel(usize),
    SetSelection(ChannelSelection),
    SetChannelVisible {
        ch: usize,
        visible: bool,
    },
    SetChannelWindow {
        ch: usize,
        low: f32,
        high: f32,
    },
    SetChannelGamma {
        ch: usize,
        gamma: f32,
    },
    SetChannelOpacity {
        ch: usize,
        opacity: f32,
    },
    SetChannelInvert {
        ch: usize,
        invert: bool,
    },
    SetChannelColormap {
        ch: usize,
        colormap: Colormap,
    },
    SetChannelColor {
        ch: usize,
        color_srgb: [f32; 3],
    },
    SetChannelMode {
        ch: usize,
        mode: RenderMode,
    },
    SetChannelDvrDensity {
        ch: usize,
        density: f32,
    },
    SetChannelIso {
        ch: usize,
        low: f32,
        high: f32,
    },
    SetFiltering(Filtering),
    SetSliceFiltering(Filtering),
    SetBackground(BackgroundPreset),
    SetClipBounds(ClipBounds),
    ResetClipBounds,
    SetFocusRoiBounds(ClipBounds),
    SetFocusRoiDraftBounds(ClipBounds),
    CommitFocusRoiBounds,
    PlaceFocusRoiAt {
        center_world: DVec3,
        half_extent_norm: [f64; 3],
    },
    SetFocusRoiEditing(bool),
    SetFocusRoiActive(bool),
    SetFocusRoiShowBox(bool),
    CopyClipToFocusRoi,
    ClearFocusRoi,
    SetLighting(LightingParams),
    SetSamplingRate(f32),
    SetMaxSteps(u32),
    SetResolutionScale(f32),
    SetInteractiveResScale(bool),
    SetMovementSpeed(f32),
    SetJitter {
        mode: JitterMode,
        strength: f32,
    },
    SetShowBoundingBox(bool),
    SetShowClippingBox(bool),
    SetShowAxes(bool),
    SetShowCrosshairs(bool),
    SetShowSlicePlanes3D(bool),
    SetShowScaleBar(bool),
    SetShowHoverAid(bool),
    SetHoverRadius(f32),
    SetHistogramLogScale(bool),
    SetRescaleSliders(bool),
    SetPhysicalUnit(Option<PhysicalUnit>),
    SetInteracting(bool),
    ToggleMeasurement,
    SetMeasurementPoint(DVec3),
    ClearMeasurement,
    SetBudgets {
        ram_bytes: u64,
        vram_bytes: u64,
    },
}

pub struct CommandEffects {
    pub timepoint_changed: bool,
    pub ram_budget_changed: bool,
    pub vram_budget_changed: bool,
}

pub fn apply_command(
    state: &mut ViewerState,
    manifest: &Manifest,
    cmd: ViewerCommand,
) -> CommandEffects {
    let mut effects = CommandEffects {
        timepoint_changed: false,
        ram_budget_changed: false,
        vram_budget_changed: false,
    };
    let extent = dataset_physical_extent(manifest);
    let diag = extent.length().max(1.0);

    match cmd {
        ViewerCommand::SetLayout(layout) => {
            if state.layout != layout {
                if !layout.is_single() {
                    state.previous_multi_layout = layout;
                }
                state.layout = layout;
                if !layout.shows(state.active_panel) {
                    state.active_panel = layout.first_visible_panel();
                }
                state.mark_all_dirty();
            }
        }
        ViewerCommand::ToggleMaximizePanel(panel) => {
            let single = LayoutMode::single_for(panel);
            if state.layout == single {
                state.layout = state.previous_multi_layout;
            } else {
                if !state.layout.is_single() {
                    state.previous_multi_layout = state.layout;
                }
                state.layout = single;
            }
            state.active_panel = if state.layout.shows(panel) {
                panel
            } else {
                state.layout.first_visible_panel()
            };
            state.mark_all_dirty();
        }
        ViewerCommand::PairPanelWith3D(panel) => {
            let paired = LayoutMode::paired_with_3d(panel);
            if state.layout == paired {
                state.layout = LayoutMode::FourPanelRight;
            } else {
                state.layout = paired;
                state.previous_multi_layout = paired;
            }
            state.active_panel = panel;
            state.mark_all_dirty();
        }
        ViewerCommand::FlipFourPanel => {
            state.layout = match state.layout {
                LayoutMode::FourPanelRight => LayoutMode::FourPanelLeft,
                _ => LayoutMode::FourPanelRight,
            };
            state.previous_multi_layout = state.layout;
            state.mark_all_dirty();
        }
        ViewerCommand::SetActivePanel(p) => {
            if state.layout.shows(p) {
                state.active_panel = p;
            }
        }
        ViewerCommand::SetTimepoint(t) => {
            let clamped = t.min(state.timepoint_count.saturating_sub(1));
            if state.timepoint != clamped {
                state.timepoint = clamped;
                state.mark_all_dirty();
                effects.timepoint_changed = true;
            }
        }
        ViewerCommand::StepTimepoint(delta) => {
            let n = state.timepoint_count as i64;
            if n > 0 {
                let next = ((state.timepoint as i64 + i64::from(delta)).rem_euclid(n)) as u32;
                if state.timepoint != next {
                    state.timepoint = next;
                    state.mark_all_dirty();
                    effects.timepoint_changed = true;
                }
            }
        }
        ViewerCommand::Orbit3D {
            dx_px,
            dy_px,
            viewport,
        } => {
            state.camera.orbit(dx_px, dy_px, viewport);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::Roll3D(rad) => {
            state.camera.roll(rad);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::Pan3D {
            dx_px,
            dy_px,
            viewport,
        } => {
            state.camera.pan(dx_px, dy_px, viewport);
            state
                .slices
                .set_cursor_world(state.camera.target_world, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_all_dirty();
        }
        ViewerCommand::Zoom3D { factor } => {
            let active_diag = if let Some(fb) = state.active_focus_bounds() {
                let fext = DVec3::new(
                    extent.x * (fb.max_norm[0] - fb.min_norm[0]).max(1e-4),
                    extent.y * (fb.max_norm[1] - fb.min_norm[1]).max(1e-4),
                    extent.z * (fb.max_norm[2] - fb.min_norm[2]).max(1e-4),
                );
                fext.length().max(1e-3)
            } else {
                diag
            };
            state
                .camera
                .zoom(factor, active_diag * 0.02, diag.max(active_diag) * 25.0);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::MoveCameraLocal { local_xyz, dt } => {
            let max_ext = extent.max_element().max(1.0);
            let speed = max_ext * 0.1 * f64::from(state.movement_speed);
            state.camera.move_local(local_xyz, speed, dt);
            state
                .slices
                .set_cursor_world(state.camera.target_world, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_all_dirty();
        }
        ViewerCommand::Center3DOn(world) => {
            state.camera.center_on(world);
            state.slices.center_on(world, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_all_dirty();
        }
        ViewerCommand::Snap3DAxis(axis) => {
            state.camera.snap_axis(axis, manifest);
            if let Some(fb) = state.active_focus_bounds() {
                let bmin = DVec3::new(
                    extent.x * fb.min_norm[0],
                    extent.y * fb.min_norm[1],
                    extent.z * fb.min_norm[2],
                );
                let bmax = DVec3::new(
                    extent.x * fb.max_norm[0],
                    extent.y * fb.max_norm[1],
                    extent.z * fb.max_norm[2],
                );
                state.camera.center_on((bmin + bmax) * 0.5);
            }
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::ResetCamera => {
            state.camera = crate::state::OrbitCameraState::for_manifest(manifest);
            if let Some(fb) = state.active_focus_bounds() {
                let bmin = DVec3::new(
                    extent.x * fb.min_norm[0],
                    extent.y * fb.min_norm[1],
                    extent.z * fb.min_norm[2],
                );
                let bmax = DVec3::new(
                    extent.x * fb.max_norm[0],
                    extent.y * fb.max_norm[1],
                    extent.z * fb.max_norm[2],
                );
                state.camera.frame_bounds(bmin, bmax);
            }
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::ResetViewAll => {
            state.camera = crate::state::OrbitCameraState::for_manifest(manifest);
            state.slices = crate::state::SliceGroupState::for_manifest(manifest);
            if let Some(fb) = state.active_focus_bounds() {
                let bmin = DVec3::new(
                    extent.x * fb.min_norm[0],
                    extent.y * fb.min_norm[1],
                    extent.z * fb.min_norm[2],
                );
                let bmax = DVec3::new(
                    extent.x * fb.max_norm[0],
                    extent.y * fb.max_norm[1],
                    extent.z * fb.max_norm[2],
                );
                state.camera.frame_bounds(bmin, bmax);
                state.slices.center_on((bmin + bmax) * 0.5, manifest);
            }
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_all_dirty();
        }
        ViewerCommand::SetProjectionOrtho(ortho) => {
            if state.camera.orthographic != ortho {
                state.camera.orthographic = ortho;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::PanSlice {
            kind,
            dx_px,
            dy_px,
            viewport,
        } => {
            let prev_target = state.camera.target_world;
            state.slices.pan(kind, dx_px, dy_px, viewport, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_slices_dirty();
            if state.show_slice_planes_3d
                || state.volume_params.show_axes
                || state.camera.target_world != prev_target
            {
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::RotateSliceOblique {
            kind,
            dx_px,
            dy_px,
            viewport,
            anchor_px,
        } => {
            state
                .slices
                .rotate_oblique(kind, dx_px, dy_px, viewport, anchor_px);
            state.mark_slices_dirty();
            if state.show_slice_planes_3d {
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::ZoomSlice {
            kind,
            factor,
            anchor_px,
            viewport,
        } => {
            let prev_target = state.camera.target_world;
            state
                .slices
                .zoom(kind, factor, anchor_px, viewport, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_slices_dirty();
            if state.show_slice_planes_3d
                || state.volume_params.show_axes
                || state.camera.target_world != prev_target
            {
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::ScrollSliceDepth { kind, delta_voxels } => {
            let prev_target = state.camera.target_world;
            state.slices.scroll_depth(kind, delta_voxels, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_slices_dirty();
            if state.show_slice_planes_3d
                || state.volume_params.show_axes
                || state.camera.target_world != prev_target
            {
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::MoveSliceLocal {
            kind,
            local_xyz,
            dt,
        } => {
            let max_ext = extent.max_element().max(1.0);
            let speed = max_ext * 0.1 * f64::from(state.movement_speed);
            state
                .slices
                .move_local(kind, local_xyz, speed, dt, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_all_dirty();
        }
        ViewerCommand::CenterSlicesOn(world) => {
            state.slices.center_on(world, manifest);
            state.camera.center_on(state.slices.cursor_world);
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_all_dirty();
        }
        ViewerCommand::SetSliceCursor(world) => {
            state.slices.set_cursor_world(world, manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_slices_dirty();
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::ResetSlices => {
            state.slices = crate::state::SliceGroupState::for_manifest(manifest);
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_slices_dirty();
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SelectChannel(ch) => {
            if ch < state.channels.len() {
                state.active_channel = ch;
                state.selection = ChannelSelection::Intensity(ch);
            }
        }
        ViewerCommand::SetSelection(sel) => {
            if let ChannelSelection::Intensity(ch) = sel
                && ch < state.channels.len()
            {
                state.active_channel = ch;
            }
            state.selection = sel;
        }
        ViewerCommand::SetChannelVisible { ch, visible } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.visible = visible;
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelWindow { ch, low, high } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.window_low = low;
                c.window_high = high.max(low + 1e-4);
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelGamma { ch, gamma } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.gamma = gamma.clamp(0.1, 10.0);
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelOpacity { ch, opacity } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.opacity = opacity.clamp(0.0, 1.0);
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelInvert { ch, invert } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.invert = invert;
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelColormap { ch, colormap } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.colormap = colormap;
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelColor { ch, color_srgb } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.color = color_srgb;
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelMode { ch, mode } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.mode = mode;
                state.channels_dirty = true;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetChannelDvrDensity { ch, density } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.dvr_density = density.clamp(0.001, 100.0);
                state.channels_dirty = true;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetChannelIso { ch, low, high } => {
            if let Some(c) = state.channels.get_mut(ch) {
                c.iso_low = low;
                c.iso_high = high.max(low);
                state.channels_dirty = true;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetFiltering(f) => {
            if state.volume_params.filtering != f {
                state.volume_params.filtering = f;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetSliceFiltering(f) => {
            if state.slice_filtering != f {
                state.slice_filtering = f;
                state.mark_slices_dirty();
            }
        }
        ViewerCommand::SetBackground(bg) => {
            if state.background != bg {
                state.background = bg;
                state.volume_params.background_srgb = bg.srgb();
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetClipBounds(clip) => {
            state.volume_params.clip = clip;
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::ResetClipBounds => {
            state.volume_params.clip = ClipBounds::default();
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetFocusRoiBounds(bounds) => {
            state.focus_roi.bounds = bounds.clamped();
            state.focus_roi.draft_bounds = None;
            state.focus_roi.has_box = true;
            state.mark_all_dirty();
        }
        ViewerCommand::SetFocusRoiDraftBounds(bounds) => {
            state.focus_roi.draft_bounds = Some(bounds.clamped());
            state.focus_roi.has_box = true;
            state.mark_all_dirty();
        }
        ViewerCommand::CommitFocusRoiBounds => {
            if let Some(draft) = state.focus_roi.draft_bounds.take() {
                state.focus_roi.bounds = draft.clamped();
                state.focus_roi.has_box = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::PlaceFocusRoiAt {
            center_world,
            half_extent_norm,
        } => {
            let mut min_norm = [0.0; 3];
            let mut max_norm = [1.0; 3];
            let ext_arr = [extent.x.max(1e-9), extent.y.max(1e-9), extent.z.max(1e-9)];
            let c_arr = [center_world.x, center_world.y, center_world.z];
            for i in 0..3 {
                let half = half_extent_norm[i].clamp(0.01, 0.5);
                let span = (half * 2.0).min(1.0);
                let cn = (c_arr[i] / ext_arr[i]).clamp(0.0, 1.0);
                let mut lo = (cn - half).clamp(0.0, 1.0 - span);
                let hi = (lo + span).min(1.0);
                lo = (hi - span).max(0.0);
                min_norm[i] = lo;
                max_norm[i] = hi;
            }
            state.focus_roi.bounds = ClipBounds { min_norm, max_norm };
            state.focus_roi.draft_bounds = None;
            state.focus_roi.has_box = true;
            state.focus_roi.show_box = true;
            state.mark_all_dirty();
        }
        ViewerCommand::SetFocusRoiEditing(editing) => {
            if state.focus_roi.editing != editing {
                state.focus_roi.editing = editing;
                if editing {
                    state.measurement.active = false;
                } else if let Some(draft) = state.focus_roi.draft_bounds.take() {
                    state.focus_roi.bounds = draft.clamped();
                }
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetFocusRoiActive(active) => {
            if active && state.focus_roi.has_box {
                if let Some(draft) = state.focus_roi.draft_bounds.take() {
                    state.focus_roi.bounds = draft.clamped();
                }
                state.focus_roi.active = true;
                state.focus_roi.editing = false;
                let fb = state.focus_roi.bounds.clamped();
                let bmin = DVec3::new(
                    extent.x * fb.min_norm[0],
                    extent.y * fb.min_norm[1],
                    extent.z * fb.min_norm[2],
                );
                let bmax = DVec3::new(
                    extent.x * fb.max_norm[0],
                    extent.y * fb.max_norm[1],
                    extent.z * fb.max_norm[2],
                );
                state.camera.frame_bounds(bmin, bmax);
                state.slices.center_on((bmin + bmax) * 0.5, manifest);
                state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
                state.mark_all_dirty();
            } else if !active && state.focus_roi.active {
                state.focus_roi.active = false;
                state.focus_roi.draft_bounds = None;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetFocusRoiShowBox(show) => {
            if state.focus_roi.show_box != show {
                state.focus_roi.show_box = show;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::CopyClipToFocusRoi => {
            state.focus_roi.bounds = state.volume_params.clip.clamped();
            state.focus_roi.draft_bounds = None;
            state.focus_roi.has_box = true;
            state.focus_roi.show_box = true;
            state.mark_all_dirty();
        }
        ViewerCommand::ClearFocusRoi => {
            state.focus_roi.has_box = false;
            state.focus_roi.active = false;
            state.focus_roi.editing = false;
            state.focus_roi.draft_bounds = None;
            state.focus_roi.bounds = ClipBounds::default();
            state.mark_all_dirty();
        }
        ViewerCommand::SetLighting(lighting) => {
            state.volume_params.lighting = lighting;
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetSamplingRate(rate) => {
            state.volume_params.samples_per_voxel = rate.clamp(0.125, 4.0);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetMaxSteps(steps) => {
            state.volume_params.max_steps = steps.clamp(64, 4096);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetResolutionScale(scale) => {
            let clamped = scale.clamp(0.25, 1.0);
            if (state.resolution_scale - clamped).abs() > 1e-4 {
                state.resolution_scale = clamped;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetInteractiveResScale(enabled) => {
            if state.interactive_res_scale != enabled {
                state.interactive_res_scale = enabled;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetMovementSpeed(speed) => {
            state.movement_speed = speed.clamp(0.1, 10.0);
        }
        ViewerCommand::SetJitter { mode, strength } => {
            state.volume_params.jitter_mode = mode;
            state.volume_params.jitter_strength = strength.clamp(0.0, 1.0);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetShowBoundingBox(show) => {
            state.volume_params.show_bounding_box = show;
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetShowClippingBox(show) => {
            state.volume_params.show_clipping_box = show;
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetShowAxes(show) => {
            state.volume_params.show_axes = show;
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetShowCrosshairs(show) => {
            state.show_crosshairs = show;
            state.mark_slices_dirty();
        }
        ViewerCommand::SetShowSlicePlanes3D(show) => {
            if state.show_slice_planes_3d != show {
                state.show_slice_planes_3d = show;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetShowScaleBar(show) => {
            state.show_scale_bar = show;
        }
        ViewerCommand::SetShowHoverAid(show) => {
            state.show_hover_aid = show;
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetHoverRadius(radius) => {
            state.hover_radius_voxels = radius.clamp(1.0, 10.0);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetHistogramLogScale(log_scale) => {
            state.histogram_log_scale = log_scale;
        }
        ViewerCommand::SetRescaleSliders(rescale) => {
            state.rescale_sliders = rescale;
        }
        ViewerCommand::SetPhysicalUnit(unit) => {
            state.physical_unit_override = unit;
        }
        ViewerCommand::SetInteracting(interacting) => {
            if state.is_interacting != interacting {
                state.is_interacting = interacting;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::ToggleMeasurement => {
            state.measurement.active = !state.measurement.active;
            if state.measurement.active {
                state.focus_roi.editing = false;
            }
            state.mark_all_dirty();
        }
        ViewerCommand::SetMeasurementPoint(pt) => {
            if state.measurement.point_a.is_none() || state.measurement.point_b.is_some() {
                state.measurement.point_a = Some(pt);
                state.measurement.point_b = None;
            } else {
                state.measurement.point_b = Some(pt);
            }
            state.mark_all_dirty();
        }
        ViewerCommand::ClearMeasurement => {
            state.measurement.point_a = None;
            state.measurement.point_b = None;
            state.mark_all_dirty();
        }
        ViewerCommand::SetBudgets {
            ram_bytes,
            vram_bytes,
        } => {
            let ram = ram_bytes.max(MemoryBudgets::MIN_RAM_BYTES);
            let vram = vram_bytes.max(MemoryBudgets::MIN_VRAM_BYTES);
            if state.budgets.ram_bytes != ram {
                state.budgets.ram_bytes = ram;
                effects.ram_budget_changed = true;
            }
            if state.budgets.vram_bytes != vram {
                state.budgets.vram_bytes = vram;
                effects.vram_budget_changed = true;
                state.mark_all_dirty();
            }
        }
    }

    effects
}
