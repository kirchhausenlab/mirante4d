use crate::commands_params::apply_param_command;
use crate::state::{
    ActiveTool, AxisSnap, BackgroundPreset, ChannelSelection, LayoutMode, PanelKind, ViewerState,
};
use glam::{DQuat, DVec3};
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
    AlignSlicesToFrame {
        center_world: DVec3,
        rotation: DQuat,
    },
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
    CancelFocusRoiDraft,
    PlaceFocusRoiAt {
        center_world: DVec3,
        half_extent_norm: [f64; 3],
    },
    SetActiveTool(ActiveTool),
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
        ViewerCommand::AlignSlicesToFrame {
            center_world,
            rotation,
        } => {
            state.slices.center_on(center_world, manifest);
            state.slices.rotation = rotation.normalize();
            state.camera.target_world = state.slices.cursor_world;
            state.volume_params.axes_origin_world = Some(state.slices.cursor_world);
            state.mark_slices_dirty();
            state.mark_panel_dirty(PanelKind::Volume3D);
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
        other => apply_param_command(state, manifest, extent, other, &mut effects),
    }

    effects
}
