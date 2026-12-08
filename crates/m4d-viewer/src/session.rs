use crate::annotations::AnnotationBridge;
use crate::commands::{ViewerCommand, apply_command};
use crate::compile::{
    FrameBrickPlan, FramePlanOptions, PanelViewports, PlanBrickCache, compile_frame_plan,
    compile_frame_plan_cached,
};
use crate::focus::FocusEstimateCache;
use crate::playback::{PlaybackController, PlaybackPhase, PlaybackPreference};
use crate::residency::{ResidencyManager, ResidencyStats, StageOptions};
use crate::state::{INTERACTIVE_RES_SCALE, MemoryBudgets, PanelKind, ViewerState};
use m4d_format::{FormatError, Manifest, PackageReader, auto_contrast_window};
use m4d_render::{
    GpuContext, HoverAid, OffscreenTarget, OverlayLine, PickResult, SlicePlane3d, VolumeRenderer,
    pick_slice_voxel_cached, pick_volume_ray_cached,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct FrameReport {
    pub rendered_panels: [bool; 4],
    pub residency: ResidencyStats,
    pub volume_lod: u32,
    pub resident_volume_lod: Option<u32>,
    pub slice_lods: [u32; 3],
    pub seg_label_lods: Option<(Option<u32>, Option<u32>)>,
    pub active_brick_count: usize,
    pub ready_brick_count: usize,
    pub needs_repaint: bool,
    pub playback_phase: PlaybackPhase,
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
        if self.state.interactive_res_scale
            && self.state.resolution_scale > INTERACTIVE_RES_SCALE
            && self.is_3d_motion_active(now)
        {
            INTERACTIVE_RES_SCALE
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

    pub fn dispatch(&mut self, cmd: ViewerCommand) {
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
            )
            || (self.state.focus_roi.active
                && (matches!(
                    cmd,
                    ViewerCommand::SetFocusRoiBounds(_)
                        | ViewerCommand::PlaceFocusRoiAt { .. }
                        | ViewerCommand::CopyClipToFocusRoi
                ) || (matches!(
                    cmd,
                    ViewerCommand::CommitFocusRoiBounds | ViewerCommand::SetFocusRoiEditing(false)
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
        } else if demand_changing {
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
        if kind.is_slice() {
            let plane = self.state.slices.to_slice_plane(kind, viewport);
            pick_slice_voxel_cached(
                self.reader.manifest(),
                &plane,
                [px, py],
                self.state.timepoint,
                &self.state.channels,
                |t, c, xyz| self.residency.sample_cached_voxel(t, c, 0, xyz),
            )
        } else {
            let view = self.state.camera.to_camera_view(viewport);
            let lod = self.last_published_volume_lod;
            let t = self.state.timepoint;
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

    fn build_hover_aid(&self, displayed_t: u32) -> Option<HoverAid> {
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

    pub fn update_and_render(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        targets: [&OffscreenTarget; 4],
        viewports: PanelViewports,
        now: Instant,
        upload_budget: Duration,
    ) -> FrameReport {
        self.last_slice_viewports = [
            if self.state.layout.shows(PanelKind::Xy) {
                viewports.xy
            } else {
                [0, 0]
            },
            if self.state.layout.shows(PanelKind::Xz) {
                viewports.xz
            } else {
                [0, 0]
            },
            if self.state.layout.shows(PanelKind::Yz) {
                viewports.yz
            } else {
                [0, 0]
            },
        ];
        let is_playing = self.playback.is_playing();
        let quality_pref = self.playback.preference() == PlaybackPreference::Quality;
        let atlas_capacity = renderer.atlas().layout().capacity();
        let prefetch_t = self
            .playback
            .prefetch_timepoints(self.state.timepoint, self.state.timepoint_count);
        let horizon_frames = 1 + prefetch_t.len();

        let current_plan = compile_frame_plan_cached(
            &self.reader,
            &self.state,
            FramePlanOptions {
                viewports,
                atlas_slot_capacity: atlas_capacity,
                is_playing,
                quality_preference: quality_pref,
                horizon_frames,
                timepoint: self.state.timepoint,
                previous_volume_lod: self.last_target_volume_lod,
            },
            &mut self.plan_cache,
        );
        self.last_slice_non_const_slots = current_plan.slice_non_const_slots;
        if current_plan.show_3d {
            self.last_target_volume_lod = Some(current_plan.volume_lod);
        }
        let horizon_plans: Vec<FrameBrickPlan> = prefetch_t
            .iter()
            .map(|&pt| {
                compile_frame_plan(
                    &self.reader,
                    &self.state,
                    FramePlanOptions {
                        viewports,
                        atlas_slot_capacity: atlas_capacity,
                        is_playing,
                        quality_preference: quality_pref,
                        horizon_frames,
                        timepoint: pt,
                        previous_volume_lod: self.last_target_volume_lod,
                    },
                )
            })
            .collect();

        let mut pub_report = self.residency.stage_and_publish(
            gpu,
            renderer,
            &current_plan,
            &horizon_plans,
            StageOptions {
                is_playing,
                defer_tail_upload: self.state.is_interacting,
                upload_budget,
            },
        );

        if is_playing
            && let Some(next_t) = self.playback.advance_ready(
                self.state.timepoint,
                self.state.timepoint_count,
                now,
                pub_report.horizon_ready,
                pub_report.next_ready,
            )
            && next_t != self.state.timepoint
        {
            self.state.timepoint = next_t;
            if let Some(next_plan) = horizon_plans.first().filter(|p| p.timepoint == next_t) {
                pub_report = self.residency.try_publish_staged_plan(
                    gpu,
                    renderer,
                    next_plan,
                    &horizon_plans[1..],
                    pub_report,
                );
            }
            let next_prefetch = self
                .playback
                .prefetch_timepoints(self.state.timepoint, self.state.timepoint_count);
            if let Some(&tail_t) = next_prefetch.last() {
                let tail_plan = compile_frame_plan(
                    &self.reader,
                    &self.state,
                    FramePlanOptions {
                        viewports,
                        atlas_slot_capacity: atlas_capacity,
                        is_playing: true,
                        quality_preference: quality_pref,
                        horizon_frames: 1 + next_prefetch.len(),
                        timepoint: tail_t,
                        previous_volume_lod: self.last_target_volume_lod,
                    },
                );
                self.residency.submit_plans(&tail_plan, &[]);
            }
            self.state.mark_all_dirty();
        }

        if pub_report.stats.page_table_rebuilt {
            self.state.mark_all_dirty();
        }
        let displayed_t = pub_report.displayed_timepoint;
        if self.annotations.poll_pending_fill() {
            self.state.mark_all_dirty();
        }
        let desired_seg_2d = pub_report
            .published_slice_lods
            .iter()
            .enumerate()
            .filter(|&(i, _)| current_plan.slice_visible[i])
            .map(|(_, &lod)| lod)
            .min();
        let desired_seg_3d = current_plan
            .show_3d
            .then_some(pub_report.published_volume_lod);
        if self.annotations.sync_labels_to_gpu(
            gpu,
            renderer,
            displayed_t,
            desired_seg_2d,
            desired_seg_3d,
        ) {
            self.state.mark_all_dirty();
        }

        if self.state.channels_dirty {
            renderer.update_channels(
                gpu,
                &self.state.channels,
                self.reader.manifest().intensity_type,
            );
            self.state.channels_dirty = false;
        }

        let ch_count = self.state.channels.len() as u32;
        let mut rendered_panels = [false; 4];

        let slice_specs = [
            (
                PanelKind::Xy,
                viewports.xy,
                pub_report.published_slice_lods[0],
            ),
            (
                PanelKind::Xz,
                viewports.xz,
                pub_report.published_slice_lods[1],
            ),
            (
                PanelKind::Yz,
                viewports.yz,
                pub_report.published_slice_lods[2],
            ),
        ];
        let show_sections_3d = self.state.show_slice_planes_3d
            && self.state.layout.shows(PanelKind::Volume3D)
            && !self.state.layout.is_single();
        let mut slice_planes_for_3d = Vec::new();
        for (kind, vp, lod) in slice_specs {
            let idx = kind.index();
            if !self.state.layout.shows(kind) || vp[0] == 0 || vp[1] == 0 {
                continue;
            }
            let plane = self.state.slices.to_slice_plane(kind, vp);
            if self.state.dirty_panels[idx] {
                renderer.render_slice(
                    gpu,
                    &m4d_render::SliceRenderArgs {
                        manifest: self.reader.manifest(),
                        plane: &plane,
                        lod,
                        channel_count: ch_count,
                        filtering: self.state.slice_filtering,
                        bg_srgb: [0.04, 0.045, 0.055],
                    },
                    targets[idx],
                );
                self.state.dirty_panels[idx] = false;
                rendered_panels[idx] = true;
            }
            if show_sections_3d {
                slice_planes_for_3d.push(SlicePlane3d {
                    plane,
                    texture_view: targets[idx].color_view(),
                    texture_id: targets[idx].unique_id(),
                });
            }
        }

        let vol_idx = PanelKind::Volume3D.index();
        let has_selected_track = self.annotations.active_track_id.is_some()
            && self.annotations.track_channels().iter().any(|c| c.visible);
        if has_selected_track
            && self.state.layout.shows(PanelKind::Volume3D)
            && now.saturating_duration_since(self.last_track_pulse) >= Duration::from_millis(66)
        {
            self.state.dirty_panels[vol_idx] = true;
            self.last_track_pulse = now;
        }
        if self.motion_3d_until.is_some_and(|until| now >= until) {
            self.motion_3d_until = None;
            if !self.state.is_interacting {
                self.state.dirty_panels[vol_idx] = true;
            }
        }
        let show_3d = self.state.layout.shows(PanelKind::Volume3D)
            && viewports.vol3d[0] > 0
            && viewports.vol3d[1] > 0;
        if show_3d {
            let target_size = targets[vol_idx].size();
            let view = self.state.camera.to_camera_view(target_size);
            let hover_aid = self.build_hover_aid(displayed_t);
            if self.state.dirty_panels[vol_idx] {
                let mut lines = self.overlay_lines_for_3d();
                let (track_lines, track_spheres) = self
                    .annotations
                    .build_track_geometry(displayed_t, self.pulse_phase_secs(now));
                lines.extend(track_lines);
                let mut vparams = self.state.volume_params;
                vparams.clip = self.state.effective_3d_clip();
                vparams.focus_box = self.state.visible_focus_box();
                vparams.axes_origin_world = Some(self.state.slices.cursor_world);
                renderer.render_volume(
                    gpu,
                    &m4d_render::VolumeRenderArgs {
                        manifest: self.reader.manifest(),
                        view: &view,
                        lod: pub_report.published_volume_lod,
                        channel_count: ch_count,
                        params: &vparams,
                        extra_lines: &lines,
                        opaque_triangles: &[],
                        track_spheres: &track_spheres,
                        slice_planes_3d: &slice_planes_for_3d,
                        hover: hover_aid.as_ref(),
                    },
                    targets[vol_idx],
                );
                self.state.dirty_panels[vol_idx] = false;
                self.state.hover_dirty_3d = false;
                rendered_panels[vol_idx] = true;
            } else if self.state.hover_dirty_3d {
                renderer.present_volume_hover_only(
                    gpu,
                    &view,
                    hover_aid.as_ref(),
                    targets[vol_idx],
                );
                self.state.hover_dirty_3d = false;
            }
        }

        self.last_published_volume_lod = pub_report.published_volume_lod;

        let any_visible_dirty = [
            PanelKind::Xy,
            PanelKind::Xz,
            PanelKind::Yz,
            PanelKind::Volume3D,
        ]
        .iter()
        .any(|&k| self.state.layout.shows(k) && self.state.dirty_panels[k.index()]);

        let needs_repaint = self.playback.is_playing()
            || self.residency.has_pending_work()
            || (pub_report.stats.missing_active > 0 && !pub_report.target_stalled)
            || pub_report.tail_warming
            || any_visible_dirty
            || (show_3d && (self.state.hover_dirty_3d || has_selected_track))
            || self.annotations.is_fill_running();

        FrameReport {
            rendered_panels,
            residency: pub_report.stats,
            volume_lod: pub_report.published_volume_lod,
            resident_volume_lod: pub_report.resident_volume_lod,
            slice_lods: pub_report.published_slice_lods,
            seg_label_lods: self.annotations.active_label_lods(),
            active_brick_count: pub_report.target_bricks,
            ready_brick_count: pub_report.ready_bricks,
            needs_repaint,
            playback_phase: self.playback.phase(),
            displayed_timepoint: displayed_t,
            focus_active: self.state.focus_roi.active && self.state.focus_roi.has_box,
        }
    }
}
