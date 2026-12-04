use crate::compile::{
    FrameBrickPlan, PlanBrickCache, SliceLodOptions, VolumeLodOptions, choose_coarse_base_lod,
    choose_resident_tail_floor_with_counts, choose_slice_lod, choose_volume_lod_for_views,
    collect_slice_bricks,
};
use crate::focus::focus_bounds_signature;
use crate::playback::{PlaybackPhase, PlaybackPreference};
use crate::residency::{ResidencyStats, StageOptions};
use crate::session::ViewerSession;
use crate::state::ViewerState;
use m4d_format::{BrickKey, PackageReader};
use m4d_render::{CameraView, GpuContext, SlicePlane, VolumeRenderer};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct StereoFramePlanOptions<'a> {
    pub eye_views: [&'a CameraView; 2],
    pub slice_plane: Option<&'a SlicePlane>,
    pub atlas_slot_capacity: usize,
    pub is_playing: bool,
    pub quality_preference: bool,
    pub horizon_frames: usize,
    pub timepoint: u32,
    pub previous_volume_lod: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct StereoResidencyReport {
    pub residency: ResidencyStats,
    pub volume_lod: u32,
    pub resident_volume_lod: Option<u32>,
    pub slice_lod: Option<u32>,
    pub seg_label_lods: Option<(u32, u32)>,
    pub displayed_timepoint: u32,
    pub playback_phase: PlaybackPhase,
    pub page_table_rebuilt: bool,
    pub needs_redraw: bool,
    pub has_pending_work: bool,
}

pub fn compile_stereo_frame_plan(
    reader: &PackageReader,
    state: &ViewerState,
    opts: &StereoFramePlanOptions<'_>,
) -> FrameBrickPlan {
    let mut temp_cache = PlanBrickCache::default();
    compile_stereo_frame_plan_cached(reader, state, opts, &mut temp_cache)
}

pub fn compile_stereo_frame_plan_cached(
    reader: &PackageReader,
    state: &ViewerState,
    opts: &StereoFramePlanOptions<'_>,
    brick_cache: &mut PlanBrickCache,
) -> FrameBrickPlan {
    let manifest = reader.manifest();
    let visible_channels: Vec<u32> = state
        .channels
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.visible.then_some(i as u32))
        .collect();

    let focus_bounds = state.active_focus_bounds();
    let focus_sig = focus_bounds_signature(manifest, focus_bounds);
    brick_cache.ensure(reader, opts.timepoint, &visible_channels, focus_bounds);

    let (coarse_lod, coarse_bricks) = if !visible_channels.is_empty() && manifest.levels.len() > 1 {
        let clod = choose_coarse_base_lod(manifest, visible_channels.len());
        let bricks =
            brick_cache.full_level_bricks(manifest, opts.timepoint, clod, &visible_channels);
        (Some(clod), bricks)
    } else {
        (None, Arc::new(Vec::new()))
    };

    let mut slice_visible = [false; 3];
    let mut slice_lods = [0u32; 3];
    let mut slice_bricks: [Vec<BrickKey>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    if let Some(plane) = opts.slice_plane
        && plane.viewport[0] > 0
        && plane.viewport[1] > 0
    {
        slice_visible[0] = true;
        let lod = choose_slice_lod(
            reader,
            plane,
            &visible_channels,
            SliceLodOptions {
                timepoint: opts.timepoint,
                atlas_slot_capacity: opts.atlas_slot_capacity,
                show_3d: true,
                is_playing: opts.is_playing,
                horizon_frames: opts.horizon_frames,
            },
        );
        slice_lods[0] = lod;
        if !visible_channels.is_empty() {
            collect_slice_bricks(
                manifest,
                plane,
                opts.timepoint,
                lod,
                &visible_channels,
                &mut slice_bricks[0],
            );
        }
    }

    let volume_lod = choose_volume_lod_for_views(
        manifest,
        brick_cache.non_const_counts(),
        &opts.eye_views,
        VolumeLodOptions {
            atlas_slot_capacity: opts.atlas_slot_capacity,
            timepoint: opts.timepoint,
            is_playing: opts.is_playing,
            quality_preference: opts.quality_preference,
            horizon_frames: opts.horizon_frames,
            previous_lod: opts.previous_volume_lod,
        },
        focus_bounds,
    );

    let volume_bricks = if !visible_channels.is_empty() {
        brick_cache.level_bricks(
            manifest,
            opts.timepoint,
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
            opts.atlas_slot_capacity,
            opts.is_playing,
        )
    } else {
        None
    };

    let mut tail_levels = Vec::new();
    if let Some(floor) = tail_floor {
        let max_lod = manifest.levels.len().saturating_sub(1) as u32;
        for lod in (floor..=max_lod).rev() {
            let bricks = brick_cache.level_bricks(
                manifest,
                opts.timepoint,
                lod,
                &visible_channels,
                focus_bounds,
            );
            tail_levels.push((lod, bricks));
        }
    }

    FrameBrickPlan {
        timepoint: opts.timepoint,
        visible_channels,
        focus_sig,
        coarse_lod,
        coarse_bricks,
        slice_visible,
        slice_lods,
        slice_bricks,
        show_3d: true,
        volume_lod,
        volume_bricks,
        tail_floor,
        tail_levels,
    }
}

pub struct StereoResidencyInput<'a> {
    pub eye_views: [&'a CameraView; 2],
    pub vr_slice_plane: Option<&'a SlicePlane>,
    pub defer_tail_upload: bool,
    pub now: Instant,
    pub upload_budget: Duration,
}

impl ViewerSession {
    pub fn step_stereo_residency(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        input: &StereoResidencyInput<'_>,
    ) -> StereoResidencyReport {
        let StereoResidencyInput {
            eye_views,
            vr_slice_plane,
            defer_tail_upload,
            now,
            upload_budget,
        } = *input;
        let is_playing = self.playback.is_playing();
        let quality_pref = self.playback.preference() == PlaybackPreference::Quality;
        let atlas_capacity = renderer.atlas().layout().capacity();
        let prefetch_t = self
            .playback
            .prefetch_timepoints(self.state.timepoint, self.state.timepoint_count);
        let horizon_frames = 1 + prefetch_t.len();

        let current_plan = compile_stereo_frame_plan_cached(
            &self.reader,
            &self.state,
            &StereoFramePlanOptions {
                eye_views,
                slice_plane: vr_slice_plane,
                atlas_slot_capacity: atlas_capacity,
                is_playing,
                quality_preference: quality_pref,
                horizon_frames,
                timepoint: self.state.timepoint,
                previous_volume_lod: self.last_target_volume_lod,
            },
            &mut self.plan_cache,
        );
        self.last_target_volume_lod = Some(current_plan.volume_lod);

        let horizon_plans: Vec<FrameBrickPlan> = prefetch_t
            .iter()
            .map(|&pt| {
                compile_stereo_frame_plan(
                    &self.reader,
                    &self.state,
                    &StereoFramePlanOptions {
                        eye_views,
                        slice_plane: vr_slice_plane,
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
                defer_tail_upload,
                upload_budget,
            },
        );

        let mut needs_redraw = pub_report.stats.page_table_rebuilt;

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
                let tail_plan = compile_stereo_frame_plan(
                    &self.reader,
                    &self.state,
                    &StereoFramePlanOptions {
                        eye_views,
                        slice_plane: vr_slice_plane,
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
            needs_redraw = true;
        }

        let displayed_t = pub_report.displayed_timepoint;
        if self.annotations.poll_pending_fill() {
            self.state.mark_all_dirty();
            needs_redraw = true;
        }
        let desired_seg_2d = if vr_slice_plane.is_some() {
            pub_report.published_slice_lods[0]
        } else {
            pub_report.published_volume_lod
        };
        if self.annotations.sync_labels_to_gpu(
            gpu,
            renderer,
            displayed_t,
            desired_seg_2d,
            pub_report.published_volume_lod,
        ) {
            self.state.mark_all_dirty();
            needs_redraw = true;
        }
        if self.state.channels_dirty {
            renderer.update_channels(
                gpu,
                &self.state.channels,
                self.reader.manifest().intensity_type,
            );
            self.state.channels_dirty = false;
            needs_redraw = true;
        }

        self.last_published_volume_lod = pub_report.published_volume_lod;

        let has_pending_work = self.playback.is_playing()
            || self.residency.has_pending_work()
            || pub_report.stats.missing_active > 0
            || pub_report.tail_warming
            || self.annotations.is_fill_running();

        StereoResidencyReport {
            residency: pub_report.stats,
            volume_lod: pub_report.published_volume_lod,
            resident_volume_lod: pub_report.resident_volume_lod,
            slice_lod: vr_slice_plane.map(|_| pub_report.published_slice_lods[0]),
            seg_label_lods: self.annotations.active_label_lods(),
            displayed_timepoint: displayed_t,
            playback_phase: self.playback.phase(),
            page_table_rebuilt: pub_report.stats.page_table_rebuilt,
            needs_redraw,
            has_pending_work,
        }
    }
}
