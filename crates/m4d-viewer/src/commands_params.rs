use crate::commands::{CommandEffects, ViewerCommand};
use crate::state::{ChannelSelection, MemoryBudgets, PanelKind, ViewerState};
use glam::DVec3;
use m4d_format::Manifest;
use m4d_render::ClipBounds;

pub(crate) fn apply_param_command(
    state: &mut ViewerState,
    manifest: &Manifest,
    extent: DVec3,
    cmd: ViewerCommand,
    effects: &mut CommandEffects,
) {
    match cmd {
        ViewerCommand::SelectChannel(ch) => {
            if ch < state.channels.len() {
                state.active_channel = ch;
                state.selection = ChannelSelection::Intensity(ch);
            }
        }
        ViewerCommand::SetSelection(sel) => {
            if let ChannelSelection::Intensity(ch) = sel {
                if ch >= state.channels.len() {
                    return;
                }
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
            if low.is_finite()
                && high.is_finite()
                && let Some(c) = state.channels.get_mut(ch)
            {
                c.window_low = low;
                c.window_high = high.max(low + 1e-4);
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelGamma { ch, gamma } => {
            if gamma.is_finite()
                && let Some(c) = state.channels.get_mut(ch)
            {
                c.gamma = gamma.clamp(0.1, 10.0);
                state.channels_dirty = true;
                state.mark_all_dirty();
            }
        }
        ViewerCommand::SetChannelOpacity { ch, opacity } => {
            if opacity.is_finite()
                && let Some(c) = state.channels.get_mut(ch)
            {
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
            if color_srgb.iter().all(|v| v.is_finite())
                && let Some(c) = state.channels.get_mut(ch)
            {
                c.color = [
                    color_srgb[0].clamp(0.0, 1.0),
                    color_srgb[1].clamp(0.0, 1.0),
                    color_srgb[2].clamp(0.0, 1.0),
                ];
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
            if density.is_finite()
                && let Some(c) = state.channels.get_mut(ch)
            {
                c.dvr_density = density.clamp(0.001, 100.0);
                state.channels_dirty = true;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetChannelIso { ch, low, high } => {
            if low.is_finite()
                && high.is_finite()
                && let Some(c) = state.channels.get_mut(ch)
            {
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
            state.volume_params.clip = clip.clamped();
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
            if !center_world.is_finite() || !half_extent_norm.iter().all(|v| v.is_finite()) {
                return;
            }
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
            } else if !active
                && (state.focus_roi.active
                    || state.focus_roi.editing
                    || state.focus_roi.draft_bounds.is_some())
            {
                state.focus_roi.active = false;
                state.focus_roi.editing = false;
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
            let valid = lighting.direction_view.iter().all(|v| v.is_finite())
                && lighting.ambient.is_finite()
                && lighting.diffuse.is_finite()
                && lighting.specular.is_finite()
                && lighting
                    .world_direction_override
                    .is_none_or(|d| d.iter().all(|v| v.is_finite()));
            if valid {
                state.volume_params.lighting = lighting;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetSamplingRate(rate) => {
            if rate.is_finite() {
                state.volume_params.samples_per_voxel = rate.clamp(0.125, 4.0);
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetMaxSteps(steps) => {
            state.volume_params.max_steps = steps.clamp(64, 4096);
            state.mark_panel_dirty(PanelKind::Volume3D);
        }
        ViewerCommand::SetResolutionScale(scale) => {
            if scale.is_finite() {
                let clamped = scale.clamp(0.25, 1.0);
                if (state.resolution_scale - clamped).abs() > 1e-4 {
                    state.resolution_scale = clamped;
                    state.mark_panel_dirty(PanelKind::Volume3D);
                }
            }
        }
        ViewerCommand::SetInteractiveResScale(enabled) => {
            if state.interactive_res_scale != enabled {
                state.interactive_res_scale = enabled;
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
        }
        ViewerCommand::SetMovementSpeed(speed) => {
            if speed.is_finite() {
                state.movement_speed = speed.clamp(0.1, 10.0);
            }
        }
        ViewerCommand::SetJitter { mode, strength } => {
            if strength.is_finite() {
                state.volume_params.jitter_mode = mode;
                state.volume_params.jitter_strength = strength.clamp(0.0, 1.0);
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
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
            if radius.is_finite() {
                state.hover_radius_voxels = radius.clamp(1.0, 10.0);
                state.mark_panel_dirty(PanelKind::Volume3D);
            }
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
                if let Some(draft) = state.focus_roi.draft_bounds.take() {
                    state.focus_roi.bounds = draft.clamped();
                }
            }
            state.mark_all_dirty();
        }
        ViewerCommand::SetMeasurementPoint(pt) => {
            if !pt.is_finite() {
                return;
            }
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
        _ => unreachable!(),
    }
}
