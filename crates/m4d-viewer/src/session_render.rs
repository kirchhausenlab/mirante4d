use crate::compile::{
    FrameBrickPlan, FramePlanOptions, PanelViewports, compile_frame_plan, compile_frame_plan_cached,
};
use crate::playback::PlaybackPreference;
use crate::residency::StageOptions;
use crate::session::{FrameReport, ViewerSession};
use crate::state::PanelKind;
use m4d_render::{GpuContext, OffscreenTarget, SlicePlane3d, VolumeRenderer};
use std::time::{Duration, Instant};

impl ViewerSession {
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
        if self.playback.is_playing()
            && (self.state.timepoint_count <= 1 || self.state.channels.iter().all(|c| !c.visible))
        {
            self.playback.pause();
        }
        let is_playing = self.playback.is_playing();
        let quality_pref = self.playback.preference() == PlaybackPreference::Quality;
        let atlas_capacity = renderer.atlas().layout().capacity();
        let prefetch_t = self
            .playback
            .prefetch_timepoints(self.state.timepoint, self.state.timepoint_count);
        let budget_horizon_frames = if is_playing {
            (1 + self.playback.cache_ahead() as usize).min(self.state.timepoint_count as usize)
        } else {
            1
        };

        let current_plan = compile_frame_plan_cached(
            &self.reader,
            &self.state,
            FramePlanOptions {
                viewports,
                atlas_slot_capacity: atlas_capacity,
                is_playing,
                quality_preference: quality_pref,
                horizon_frames: budget_horizon_frames,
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
                        horizon_frames: budget_horizon_frames,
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

        let mut timepoint_advanced = false;
        let mut post_advance_gpu_horizon_work = false;
        if is_playing
            && !self.annotations.has_active_seg_stroke()
            && let Some(next_t) = self.playback.advance_ready(
                self.state.timepoint,
                self.state.timepoint_count,
                now,
                pub_report.horizon_ready,
                pub_report.next_ready,
            )
            && next_t != self.state.timepoint
        {
            timepoint_advanced = true;
            self.state.timepoint = next_t;
            let next_plan_ref = horizon_plans.first().filter(|p| p.timepoint == next_t);
            if let Some(next_plan) = next_plan_ref {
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
            let mut tail_plan_opt = None;
            if let Some(&tail_t) = next_prefetch.last() {
                let tail_plan = compile_frame_plan(
                    &self.reader,
                    &self.state,
                    FramePlanOptions {
                        viewports,
                        atlas_slot_capacity: atlas_capacity,
                        is_playing: true,
                        quality_preference: quality_pref,
                        horizon_frames: budget_horizon_frames,
                        timepoint: tail_t,
                        previous_volume_lod: self.last_target_volume_lod,
                    },
                );
                self.residency.submit_plans(&tail_plan, &[]);
                tail_plan_opt = Some(tail_plan);
            }
            if let Some(next_plan) = next_plan_ref
                && pub_report.displayed_timepoint == self.state.timepoint
                && pub_report.has_published
                && !pub_report.target_stalled
            {
                let mut post_horizon: Vec<FrameBrickPlan> = horizon_plans[1..].to_vec();
                if let Some(tail_plan) = tail_plan_opt
                    && !post_horizon
                        .iter()
                        .any(|p| p.timepoint == tail_plan.timepoint)
                {
                    post_horizon.push(tail_plan);
                }
                post_advance_gpu_horizon_work =
                    self.residency
                        .has_uploadable_horizon_work(renderer, next_plan, &post_horizon);
            }
            self.state.mark_all_dirty();
        }

        if pub_report.stats.page_table_rebuilt {
            self.state.mark_all_dirty();
        }
        let displayed_t = pub_report.displayed_timepoint;
        let job_was_running = self.annotations.is_seg_job_running();
        if self.annotations.poll_pending_seg_job() {
            self.state.mark_all_dirty();
        }
        let job_finished = job_was_running && !self.annotations.is_seg_job_running();
        let measure_changed = self.poll_pending_measure_job();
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
        let mut panel_held = [false; 4];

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
                self.published_panel_targets[idx] = None;
                continue;
            }
            let target_id = targets[idx].unique_id();
            let hold =
                !pub_report.has_published && self.published_panel_targets[idx] == Some(target_id);
            let plane = self.state.slices.to_slice_plane(kind, vp);
            if hold {
                panel_held[idx] = true;
            } else if self.state.dirty_panels[idx] {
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
                self.published_panel_targets[idx] = pub_report.has_published.then_some(target_id);
            }
            if show_sections_3d && pub_report.has_published && !panel_held[idx] {
                slice_planes_for_3d.push(SlicePlane3d {
                    plane,
                    texture_view: targets[idx].color_view(),
                    texture_id: targets[idx].unique_id(),
                });
            }
        }

        let vol_idx = PanelKind::Volume3D.index();
        let has_selected_track = self.annotations.has_visible_selected_track();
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
            let target_id = targets[vol_idx].unique_id();
            let hold = !pub_report.has_published
                && self.published_panel_targets[vol_idx] == Some(target_id);
            if hold {
                panel_held[vol_idx] = true;
            } else {
                let target_size = targets[vol_idx].size();
                let view = self.state.camera.to_camera_view(target_size);
                let hover_aid = self.build_hover_aid(displayed_t);
                if self.state.dirty_panels[vol_idx] {
                    let mut lines = self.overlay_lines_for_3d(displayed_t);
                    let (track_lines, track_spheres) = self
                        .annotations
                        .build_track_geometry(displayed_t, self.pulse_phase_secs(now));
                    lines.extend(track_lines);
                    let mut vparams = self.state.volume_params;
                    vparams.clip = self.state.effective_3d_clip();
                    vparams.focus_box = self.state.visible_focus_box();
                    vparams.axes_origin_world = Some(self.state.slices.cursor_world);
                    vparams.axes_rotation = self.state.active_reference_rotation();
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
                    self.published_panel_targets[vol_idx] =
                        pub_report.has_published.then_some(target_id);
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
        } else {
            self.published_panel_targets[vol_idx] = None;
        }

        self.last_published_volume_lod = pub_report.published_volume_lod;

        let any_visible_dirty = [
            PanelKind::Xy,
            PanelKind::Xz,
            PanelKind::Yz,
            PanelKind::Volume3D,
        ]
        .iter()
        .any(|&k| {
            self.state.layout.shows(k)
                && self.state.dirty_panels[k.index()]
                && !panel_held[k.index()]
        });

        let residency_pending = self.residency.has_pending_work()
            || (pub_report.stats.missing_active > 0 && !pub_report.target_stalled)
            || (pub_report.tail_warming && !self.state.is_interacting);

        let immediate_repaint = pub_report.more_gpu_work_ready
            || post_advance_gpu_horizon_work
            || (timepoint_advanced && pub_report.displayed_timepoint != self.state.timepoint)
            || any_visible_dirty
            || (show_3d && !panel_held[vol_idx] && self.state.hover_dirty_3d)
            || job_finished
            || measure_changed;

        let needs_repaint = immediate_repaint
            || residency_pending
            || self.annotations.is_seg_job_running()
            || self.annotations.is_measure_running()
            || self.annotations.is_live_profile_pending();

        FrameReport {
            rendered_panels,
            residency: pub_report.stats,
            ideal_volume_lod: current_plan.ideal_volume_lod,
            planned_volume_lod: current_plan.show_3d.then_some(current_plan.volume_lod),
            volume_lod: pub_report.published_volume_lod,
            resident_volume_lod: pub_report.resident_volume_lod,
            ideal_slice_lod: current_plan.ideal_slice_lod,
            planned_slice_lod: current_plan.planned_slice_lod,
            slice_lods: pub_report.published_slice_lods,
            has_published: pub_report.has_published,
            seg_label_lods: self.annotations.active_label_lods(),
            seg_updating: self.annotations.is_seg_job_running(),
            active_brick_count: pub_report.target_bricks,
            ready_brick_count: pub_report.ready_bricks,
            needs_repaint,
            immediate_repaint,
            residency_pending,
            playback_phase: self.playback.phase(),
            is_playing: self.playback.is_playing(),
            displayed_timepoint: displayed_t,
            focus_active: self.state.focus_roi.active && self.state.focus_roi.has_box,
        }
    }
}
