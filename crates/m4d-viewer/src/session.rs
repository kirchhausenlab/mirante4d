use crate::annotations::AnnotationBridge;
use crate::commands::{ViewerCommand, apply_command};
use crate::compile::PlanBrickCache;
use crate::focus::FocusEstimateCache;
use crate::playback::{PlaybackController, PlaybackPhase};
use crate::residency::{ResidencyManager, ResidencyStats};
use crate::state::{INTERACTIVE_RES_SCALE, MemoryBudgets, PanelKind, ViewerState};
use m4d_format::{FormatError, Manifest, PackageReader, auto_contrast_window};
use m4d_render::{
    HoverAid, OverlayLine, PickResult, pick_slice_voxel_cached, pick_volume_ray_cached,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct FrameReport {
    pub rendered_panels: [bool; 4],
    pub residency: ResidencyStats,
    pub ideal_volume_lod: Option<u32>,
    pub planned_volume_lod: Option<u32>,
    pub volume_lod: u32,
    pub resident_volume_lod: Option<u32>,
    pub ideal_slice_lod: Option<u32>,
    pub planned_slice_lod: Option<u32>,
    pub slice_lods: [u32; 3],
    pub has_published: bool,
    pub seg_label_lods: Option<(Option<u32>, Option<u32>)>,
    pub seg_updating: bool,
    pub active_brick_count: usize,
    pub ready_brick_count: usize,
    pub needs_repaint: bool,
    pub immediate_repaint: bool,
    pub residency_pending: bool,
    pub playback_phase: PlaybackPhase,
    pub is_playing: bool,
    pub displayed_timepoint: u32,
    pub focus_active: bool,
}

pub struct ViewerSession {
    pub(crate) path: PathBuf,
    pub(crate) reader: Arc<PackageReader>,
    pub(crate) state: ViewerState,
    pub(crate) residency: ResidencyManager,
    pub(crate) playback: PlaybackController,
    pub(crate) histograms: Vec<Vec<u64>>,
    pub(crate) auto_contrast_stage: Vec<usize>,
    pub(crate) last_published_volume_lod: u32,
    pub(crate) last_target_volume_lod: Option<u32>,
    pub(crate) last_slice_viewports: [[u32; 2]; 3],
    pub(crate) last_slice_non_const_slots: usize,
    pub(crate) plan_cache: PlanBrickCache,
    pub(crate) focus_estimate_cache: FocusEstimateCache,
    pub(crate) annotations: AnnotationBridge,
    pub(crate) opened_at: Instant,
    pub(crate) last_track_pulse: Instant,
    pub(crate) motion_3d_until: Option<Instant>,
    pub(crate) published_panel_targets: [Option<u64>; 4],
}

impl ViewerSession {
    pub fn open(path: &Path, budgets: MemoryBudgets) -> Result<Self, FormatError> {
        let reader = Arc::new(PackageReader::open(path)?);
        let histograms = reader.histograms().to_vec();
        let state = ViewerState::from_manifest(reader.manifest(), &histograms, budgets);
        let residency = ResidencyManager::new(Arc::clone(&reader), budgets.ram_bytes);
        let annotations =
            AnnotationBridge::for_manifest(path.to_path_buf(), reader.manifest().clone());
        let auto_contrast_stage = vec![0usize; histograms.len()];
        Ok(Self {
            path: path.to_path_buf(),
            reader,
            state,
            residency,
            playback: PlaybackController::default(),
            histograms,
            auto_contrast_stage,
            last_published_volume_lod: 0,
            last_target_volume_lod: None,
            last_slice_viewports: [[0, 0]; 3],
            last_slice_non_const_slots: 0,
            plan_cache: PlanBrickCache::default(),
            focus_estimate_cache: FocusEstimateCache::default(),
            annotations,
            opened_at: Instant::now(),
            last_track_pulse: Instant::now(),
            motion_3d_until: None,
            published_panel_targets: [None; 4],
        })
    }

    pub fn annotations(&self) -> &AnnotationBridge {
        &self.annotations
    }

    pub fn annotations_mut(&mut self) -> &mut AnnotationBridge {
        &mut self.annotations
    }

    pub fn mark_all_dirty(&mut self) {
        self.state.mark_all_dirty();
    }

    pub fn mark_panel_dirty(&mut self, panel: PanelKind) {
        self.state.mark_panel_dirty(panel);
    }

    pub fn is_3d_motion_active(&self, now: Instant) -> bool {
        self.state.is_interacting || self.motion_3d_until.is_some_and(|until| now < until)
    }

    pub fn effective_3d_motion_scale(&self, now: Instant) -> f32 {
        self.effective_3d_motion_scale_for_dpi(now, 1.0)
    }

    pub fn effective_3d_motion_scale_for_dpi(&self, now: Instant, pixels_per_point: f32) -> f32 {
        let ppp = pixels_per_point.clamp(0.5, 8.0);
        let settled_scale = self.state.resolution_scale * ppp;
        if self.state.interactive_res_scale
            && settled_scale > INTERACTIVE_RES_SCALE
            && self.is_3d_motion_active(now)
        {
            (INTERACTIVE_RES_SCALE / settled_scale).clamp(0.25, 1.0)
        } else {
            1.0
        }
    }

    pub fn motion_settle_remaining(&self, now: Instant) -> Option<Duration> {
        if self.state.is_interacting {
            return None;
        }
        let until = self.motion_3d_until?;
        if now < until {
            Some(until.saturating_duration_since(now))
        } else {
            None
        }
    }

    pub fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.residency.set_wakeup(wakeup.clone());
        self.annotations.set_wakeup(wakeup);
    }

    pub fn invalidate_rendered_targets(&mut self) {
        self.published_panel_targets = [None; 4];
    }

    pub fn retry_failed_bricks(&mut self) -> usize {
        let count = self.residency.retry_failed_bricks();
        if count > 0 {
            self.state.mark_all_dirty();
        }
        count
    }

    pub fn motion_settle_wait(&self, now: Instant) -> Option<Duration> {
        if self.state.is_interacting {
            return None;
        }
        let until = self.motion_3d_until?;
        Some(until.saturating_duration_since(now))
    }

    pub fn displayed_timepoint(&self) -> u32 {
        self.residency
            .published()
            .map_or(self.state.timepoint, |p| p.timepoint)
    }

    pub fn start_playback(&mut self, now: Instant) -> bool {
        if self.state.timepoint_count <= 1 || self.state.channels.iter().all(|c| !c.visible) {
            self.playback.pause();
            return false;
        }
        self.playback.play(self.state.timepoint, now);
        true
    }

    pub fn toggle_playback(&mut self, now: Instant) {
        if self.playback.is_playing() {
            self.playback.pause();
        } else {
            self.start_playback(now);
        }
    }

    pub fn close_clean(&mut self) {
        self.annotations.mark_clean_close();
    }

    pub fn has_undo_or_redo(&self) -> bool {
        self.annotations.has_undo_or_redo()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn reader(&self) -> &Arc<PackageReader> {
        &self.reader
    }

    pub fn manifest(&self) -> &Manifest {
        self.reader.manifest()
    }

    pub fn state(&self) -> &ViewerState {
        &self.state
    }

    pub fn playback(&self) -> &PlaybackController {
        &self.playback
    }

    pub fn playback_mut(&mut self) -> &mut PlaybackController {
        &mut self.playback
    }

    pub fn published(&self) -> Option<&crate::residency::PublishedPresentation> {
        self.residency.published()
    }

    pub fn last_published_volume_lod(&self) -> u32 {
        self.last_published_volume_lod
    }

    pub fn ram_used_bytes(&self) -> u64 {
        self.residency.ram_used_bytes()
    }

    pub fn last_decode_error(&self) -> Option<&str> {
        self.residency.last_decode_error()
    }

    pub fn histogram(&self, ch: usize) -> &[u64] {
        self.histograms.get(ch).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn auto_contrast(&mut self, ch: usize) {
        const TAILS: [f64; 5] = [0.0005, 0.002, 0.01, 0.025, 0.05];
        let Some(hist) = self.histograms.get(ch) else {
            return;
        };
        if hist.is_empty() {
            return;
        }
        let mut windows: Vec<[f32; 2]> = Vec::new();
        for &tail in &TAILS {
            let [lo, hi] = auto_contrast_window(hist, tail);
            let pair = [lo as f32, (hi as f32).max(lo as f32 + 1.0)];
            if windows.last().is_none_or(|prev| {
                (prev[0] - pair[0]).abs() > 0.5 || (prev[1] - pair[1]).abs() > 0.5
            }) {
                windows.push(pair);
            }
        }
        if windows.is_empty() {
            return;
        }
        let stage = self.auto_contrast_stage.get(ch).copied().unwrap_or(0);
        let idx = stage.min(windows.len() - 1);
        let [lo, hi] = windows[idx];
        if let Some(slot) = self.auto_contrast_stage.get_mut(ch) {
            *slot = (idx + 1).min(windows.len() - 1);
        }
        if let Some(c) = self.state.channels.get_mut(ch) {
            c.window_low = lo;
            c.window_high = hi;
            self.state.channels_dirty = true;
            self.state.mark_all_dirty();
        }
    }

    pub fn reset_channel_window(&mut self, ch: usize) {
        if let Some(slot) = self.auto_contrast_stage.get_mut(ch) {
            *slot = 0;
        }
        let max_val = f32::from(self.reader.manifest().intensity_type.max_value());
        let (lo, hi) = self
            .reader
            .manifest()
            .channels
            .get(ch)
            .map(|info| {
                let [a, b] = info.valid_observed_range;
                if a.is_finite() && b.is_finite() && b > a {
                    let pa = info.source_to_package(a) as f32;
                    let pb = (info.source_to_package(b) as f32).max(pa + 1.0);
                    (pa, pb)
                } else {
                    (
                        f32::from(info.package_range[0]),
                        f32::from(info.package_range[1]).max(1.0),
                    )
                }
            })
            .unwrap_or((0.0, max_val));
        self.dispatch(ViewerCommand::SetChannelWindow {
            ch,
            low: lo,
            high: hi,
        });
        self.dispatch(ViewerCommand::SetChannelGamma { ch, gamma: 1.0 });
        self.dispatch(ViewerCommand::SetChannelInvert { ch, invert: false });
    }

    pub fn reconcile_selection(&mut self) {
        let next = match self.state.selection {
            crate::state::ChannelSelection::Segmentation(id) => {
                let exists = self.annotations.seg_channels().iter().any(|c| c.id == id);
                if exists {
                    None
                } else {
                    Some(
                        self.annotations
                            .active_seg_channel
                            .map(crate::state::ChannelSelection::Segmentation)
                            .unwrap_or(crate::state::ChannelSelection::Intensity(0)),
                    )
                }
            }
            crate::state::ChannelSelection::Tracks(id) => {
                let exists = self.annotations.track_channels().iter().any(|c| c.id == id);
                if exists {
                    None
                } else {
                    Some(
                        self.annotations
                            .active_track_channel
                            .map(crate::state::ChannelSelection::Tracks)
                            .unwrap_or(crate::state::ChannelSelection::Intensity(0)),
                    )
                }
            }
            crate::state::ChannelSelection::Intensity(_) => None,
        };
        if let Some(sel) = next {
            self.dispatch(ViewerCommand::SetSelection(sel));
        }
    }

    pub fn dispatch(&mut self, cmd: ViewerCommand) {
        if self.annotations.has_active_seg_stroke()
            && matches!(
                cmd,
                ViewerCommand::SetTimepoint(_) | ViewerCommand::StepTimepoint(_)
            )
        {
            return;
        }
        let layout_cmd = matches!(
            cmd,
            ViewerCommand::SetLayout(_)
                | ViewerCommand::ToggleMaximizePanel(_)
                | ViewerCommand::PairPanelWith3D(_)
                | ViewerCommand::FlipFourPanel
        );
        let demand_changing = layout_cmd
            || matches!(
                cmd,
                ViewerCommand::SetChannelVisible { .. }
                    | ViewerCommand::SetFocusRoiActive(_)
                    | ViewerCommand::ClearFocusRoi
                    | ViewerCommand::PanSlice { .. }
                    | ViewerCommand::RotateSliceOblique { .. }
                    | ViewerCommand::ZoomSlice { .. }
                    | ViewerCommand::ScrollSliceDepth { .. }
                    | ViewerCommand::MoveSliceLocal { .. }
                    | ViewerCommand::CenterSlicesOn(_)
                    | ViewerCommand::SetSliceCursor(_)
                    | ViewerCommand::ResetSlices
                    | ViewerCommand::Orbit3D { .. }
                    | ViewerCommand::Roll3D(_)
                    | ViewerCommand::Pan3D { .. }
                    | ViewerCommand::Zoom3D { .. }
                    | ViewerCommand::MoveCameraLocal { .. }
                    | ViewerCommand::Center3DOn(_)
                    | ViewerCommand::Snap3DAxis(_)
                    | ViewerCommand::ResetCamera
                    | ViewerCommand::ResetViewAll
                    | ViewerCommand::SetProjectionOrtho(_)
                    | ViewerCommand::SetClipBounds(_)
                    | ViewerCommand::ResetClipBounds
                    | ViewerCommand::SetShowSlicePlanes3D(_)
                    | ViewerCommand::SetResolutionScale(_)
            )
            || (self.state.focus_roi.active
                && (matches!(
                    cmd,
                    ViewerCommand::SetFocusRoiBounds(_)
                        | ViewerCommand::PlaceFocusRoiAt { .. }
                        | ViewerCommand::CopyClipToFocusRoi
                ) || (matches!(
                    cmd,
                    ViewerCommand::CommitFocusRoiBounds
                        | ViewerCommand::SetFocusRoiEditing(false)
                        | ViewerCommand::ToggleMeasurement
                ) && self.state.focus_roi.draft_bounds.is_some())));
        if let ViewerCommand::SetChannelWindow { ch, .. } = cmd
            && let Some(slot) = self.auto_contrast_stage.get_mut(ch)
        {
            *slot = 0;
        }
        match cmd {
            ViewerCommand::Orbit3D { .. }
            | ViewerCommand::Roll3D(_)
            | ViewerCommand::Pan3D { .. }
            | ViewerCommand::Zoom3D { .. }
            | ViewerCommand::MoveCameraLocal { .. } => {
                self.motion_3d_until = Some(Instant::now() + Duration::from_millis(80));
            }
            ViewerCommand::SetInteracting(false) => {
                self.motion_3d_until = None;
            }
            _ => {}
        }
        let effects = apply_command(&mut self.state, self.reader.manifest(), cmd);
        if layout_cmd {
            self.last_slice_viewports = [[0, 0]; 3];
            self.last_slice_non_const_slots = 0;
        }
        if self.state.channels.iter().all(|c| !c.visible) && self.playback.is_playing() {
            self.playback.pause();
        }
        if effects.timepoint_changed {
            self.residency.cancel_stale_requests();
            self.playback.reprepare();
        } else if demand_changing || effects.vram_budget_changed || effects.ram_budget_changed {
            self.playback.reprepare();
        }
        if effects.ram_budget_changed {
            self.residency
                .resize_ram_budget(self.state.budgets.ram_bytes);
        }
    }

    pub fn set_hover(&mut self, hover: Option<PickResult>) {
        let panel = hover.as_ref().map(|_| self.state.active_panel);
        self.set_hover_on_panel(panel, hover);
    }

    pub fn set_hover_on_panel(&mut self, panel: Option<PanelKind>, hover: Option<PickResult>) {
        let was_3d = self.state.hover_panel == Some(PanelKind::Volume3D);
        let is_3d = panel == Some(PanelKind::Volume3D);
        if self.state.hover != hover || self.state.hover_panel != panel {
            self.state.hover = hover;
            self.state.hover_panel = panel;
            if self.state.show_hover_aid && (was_3d || is_3d) {
                self.state.hover_dirty_3d = true;
            }
        }
    }

    fn is_label_targeting_tool(&self) -> bool {
        matches!(
            self.state.selection,
            crate::state::ChannelSelection::Segmentation(_)
        ) && matches!(
            self.annotations.seg_tool,
            crate::annotations::SegTool::EraseBrush
                | crate::annotations::SegTool::EraseFill
                | crate::annotations::SegTool::PickLabel
                | crate::annotations::SegTool::ExpandShrink
        )
    }

    pub fn pick_panel(&self, kind: PanelKind, px: f64, py: f64, viewport: [u32; 2]) -> PickResult {
        let t = self.displayed_timepoint();
        if kind.is_slice() {
            let plane = self.state.slices.to_slice_plane(kind, viewport);
            pick_slice_voxel_cached(
                self.reader.manifest(),
                &plane,
                [px, py],
                t,
                &self.state.channels,
                |tp, c, xyz| self.residency.sample_cached_voxel(tp, c, 0, xyz),
            )
        } else {
            let view = self.state.camera.to_camera_view(viewport);
            let lod = self.last_published_volume_lod;
            let any_visible_intensity = self.state.channels.iter().any(|c| c.visible);
            let pick_labels = self.is_label_targeting_tool() || !any_visible_intensity;
            let mut section_planes = Vec::new();
            if self.state.show_slice_planes_3d && !self.state.layout.is_single() {
                for sk in [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz] {
                    if !self.state.layout.shows(sk) {
                        continue;
                    }
                    let svp = self.last_slice_viewports[sk.index()];
                    let vp = if svp[0] > 0 && svp[1] > 0 {
                        svp
                    } else {
                        viewport
                    };
                    section_planes.push(self.state.slices.to_slice_plane(sk, vp));
                }
            }
            let effective_clip = self.state.effective_3d_clip();
            let query = m4d_render::VolumePickQuery {
                view: &view,
                pixel: [px, py],
                timepoint: t,
                lod,
                filtering: self.state.volume_params.filtering,
                clip: &effective_clip,
                clip_plane: self.state.volume_params.clip_plane,
                appearances: &self.state.channels,
                pick_labels,
                section_planes: &section_planes,
            };
            pick_volume_ray_cached(
                self.reader.manifest(),
                &query,
                |tp, c, l, lxyz| self.residency.sample_cached_level_voxel(tp, c, l, lxyz),
                |full_xyz| self.annotations.sample_visible_label_cached(t, full_xyz),
            )
        }
    }

    pub(crate) fn build_hover_aid(&self, displayed_t: u32) -> Option<HoverAid> {
        if !self.state.show_hover_aid || self.state.hover_panel != Some(PanelKind::Volume3D) {
            return None;
        }
        let h = self.state.hover.as_ref().filter(|h| h.hit)?;
        let sp = self.reader.manifest().effective_spacing_micrometers();
        let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-9);
        let radius_world = min_sp * f64::from(self.state.hover_radius_voxels);
        let color_srgb = if self.is_label_targeting_tool() {
            let vx = h.voxel_pos.x.floor() as i64;
            let vy = h.voxel_pos.y.floor() as i64;
            let vz = h.voxel_pos.z.floor() as i64;
            if vx < 0 || vy < 0 || vz < 0 {
                return None;
            }
            let lid = self
                .annotations
                .sample_visible_label_cached(displayed_t, [vx as u32, vy as u32, vz as u32]);
            if lid == 0 {
                return None;
            }
            self.annotations
                .label_color_srgb(lid)
                .unwrap_or([1.0, 0.85, 0.2])
        } else {
            self.state
                .channels
                .get(h.winning_channel as usize)
                .map(|c| c.color)
                .unwrap_or([1.0, 0.85, 0.2])
        };
        Some(HoverAid {
            world_pos: h.world_pos,
            radius_world,
            color_srgb,
            tangent_normal: h.surface_normal,
        })
    }

    pub fn overlay_lines_for_3d(&self) -> Vec<OverlayLine> {
        let mut lines = Vec::new();
        if let (Some(a), Some(b)) = (
            self.state.measurement.point_a,
            self.state.measurement.point_b,
        ) {
            lines.push(OverlayLine {
                start_world: a,
                end_world: b,
                color_srgb: [1.0, 0.9, 0.2],
            });
        }
        lines
    }

    pub fn pulse_phase_secs(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.opened_at).as_secs_f32()
    }

    pub fn track_pulse_wait(&self, now: Instant) -> Option<Duration> {
        if !self.annotations.has_visible_selected_track()
            || !self.state.layout.shows(PanelKind::Volume3D)
        {
            return None;
        }
        let period = Duration::from_millis(66);
        let elapsed = now.saturating_duration_since(self.last_track_pulse);
        Some(period.saturating_sub(elapsed))
    }
}
