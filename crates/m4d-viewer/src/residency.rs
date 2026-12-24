use crate::brick_cache::BrickCache;
use crate::compile::FrameBrickPlan;
use crate::residency_gpu::{PinUpdateContext, UploadOutcome};
use m4d_format::{BrickKey, PackageReader};
use m4d_render::{GpuContext, PageTableEntry, VolumeRenderer};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct ReportContext<'a> {
    current: &'a FrameBrickPlan,
    current_targets: &'a [BrickKey],
    current_gpu_ready: bool,
    already_at_target: bool,
    current_published_at_target: bool,
    resident_volume_lod: Option<u32>,
    horizon: &'a [FrameBrickPlan],
    gpu_horizon_count: usize,
    fittable_tail: usize,
    is_playing: bool,
    target_stalled: bool,
    upload_budget_reached: bool,
    defer_tail_upload: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct StageOptions {
    pub is_playing: bool,
    pub defer_tail_upload: bool,
    pub upload_budget: Duration,
}

#[derive(Debug, Clone)]
pub struct PublishedPresentation {
    pub timepoint: u32,
    pub focus_sig: u64,
    pub show_3d: bool,
    pub volume_lod: u32,
    pub slice_lods: [u32; 3],
    pub slice_visible: [bool; 3],
    pub keys: HashSet<BrickKey>,
    pub entries: Vec<PageTableEntry>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ResidencyStats {
    pub decoded_this_tick: usize,
    pub uploaded_this_tick: usize,
    pub page_table_rebuilt: bool,
    pub ram_used_bytes: u64,
    pub in_flight: usize,
    pub missing_active: usize,
    pub failed_bricks: usize,
    pub staged_horizon_frames: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct ResidencyPublishReport {
    pub stats: ResidencyStats,
    pub displayed_timepoint: u32,
    pub published_volume_lod: u32,
    pub resident_volume_lod: Option<u32>,
    pub published_slice_lods: [u32; 3],
    pub has_published: bool,
    pub horizon_ready: bool,
    pub next_ready: bool,
    pub tail_warming: bool,
    pub target_stalled: bool,
    pub more_gpu_work_ready: bool,
    pub target_bricks: usize,
    pub ready_bricks: usize,
}

pub struct ResidencyManager {
    pub(crate) cache: BrickCache,
    pub(crate) published: Option<PublishedPresentation>,
    pub(crate) published_epoch: u64,
    pub(crate) last_published_tail_lod: Option<u32>,
    last_atlas_state: (u64, usize, bool),
    pub(crate) last_pin_key: Option<(u64, u64, u64, usize, bool)>,
    last_allow_target_upload: bool,
    last_coarse_pinned: bool,
    last_target_oversubscribed: bool,
    cached_gpu_horizon_count: usize,
    cached_fittable_tail: usize,
    cached_pinned_gpu_horizon_count: usize,
    cached_pinned_fittable_tail: usize,
    pub(crate) last_settled: Option<(u64, u64, u64, ResidencyPublishReport)>,
}

impl ResidencyManager {
    pub fn new(reader: Arc<PackageReader>, ram_budget_bytes: u64) -> Self {
        Self {
            cache: BrickCache::new(reader, ram_budget_bytes),
            published: None,
            published_epoch: 0,
            last_published_tail_lod: None,
            last_atlas_state: (0, 0, true),
            last_pin_key: None,
            last_allow_target_upload: true,
            last_coarse_pinned: false,
            last_target_oversubscribed: false,
            cached_gpu_horizon_count: 0,
            cached_fittable_tail: 0,
            cached_pinned_gpu_horizon_count: 0,
            cached_pinned_fittable_tail: 0,
            last_settled: None,
        }
    }

    pub fn published(&self) -> Option<&PublishedPresentation> {
        self.published.as_ref()
    }

    pub fn last_decode_error(&self) -> Option<&str> {
        self.cache.last_error()
    }

    pub fn invalidate_gpu_state(&mut self) {
        self.published = None;
        self.published_epoch = self.published_epoch.wrapping_add(1);
        self.last_published_tail_lod = None;
        self.last_pin_key = None;
        self.last_settled = None;
    }

    pub fn resize_ram_budget(&mut self, new_ram_bytes: u64) {
        let pinned = self
            .published
            .as_ref()
            .map(|p| p.keys.clone())
            .unwrap_or_default();
        self.cache.resize_ram_budget(new_ram_bytes, &pinned);
        self.last_pin_key = None;
        self.last_settled = None;
    }

    pub fn cancel_stale_requests(&mut self) {
        self.cache.cancel_stale_requests();
        self.last_pin_key = None;
        self.last_settled = None;
    }

    pub fn has_pending_work(&self) -> bool {
        self.cache.in_flight_len() > 0
    }

    pub fn ram_used_bytes(&self) -> u64 {
        self.cache.ram_used_bytes()
    }

    pub fn sample_cached_voxel(
        &self,
        t: u32,
        c: u32,
        min_lod: u32,
        full_xyz: [u32; 3],
    ) -> Option<f32> {
        self.cache.sample_cached_voxel(t, c, min_lod, full_xyz)
    }

    pub fn sample_cached_level_voxel(
        &self,
        t: u32,
        c: u32,
        target_lod: u32,
        level_xyz: [u32; 3],
    ) -> Option<f32> {
        self.cache
            .sample_cached_level_voxel(t, c, target_lod, level_xyz)
    }

    pub fn submit_plans(&mut self, current: &FrameBrickPlan, horizon: &[FrameBrickPlan]) {
        self.submit_plans_with_tail(current, horizon, 0, true);
    }

    fn submit_plans_with_tail(
        &mut self,
        current: &FrameBrickPlan,
        horizon: &[FrameBrickPlan],
        fittable_tail: usize,
        is_playing: bool,
    ) {
        for (vis, bricks) in current
            .slice_visible
            .iter()
            .zip(current.slice_bricks.iter())
        {
            if *vis {
                self.cache.submit_keys(bricks);
            }
        }
        if !is_playing && !current.coarse_bricks.is_empty() {
            self.cache.submit_keys(&current.coarse_bricks);
        }
        if current.show_3d {
            self.cache.submit_keys(&current.volume_bricks);
        }
        if !is_playing && fittable_tail > 0 && self.is_plan_target_ram_ready(current) {
            for (_, keys) in &current.tail_levels[..fittable_tail] {
                self.cache.submit_keys(keys);
            }
        }
        for hp in horizon {
            for (vis, bricks) in hp.slice_visible.iter().zip(hp.slice_bricks.iter()) {
                if *vis {
                    self.cache.submit_keys(bricks);
                }
            }
            if hp.show_3d {
                self.cache.submit_keys(&hp.volume_bricks);
            }
        }
    }

    pub fn stage_and_publish(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        current: &FrameBrickPlan,
        horizon: &[FrameBrickPlan],
        opts: StageOptions,
    ) -> ResidencyPublishReport {
        let StageOptions {
            is_playing,
            defer_tail_upload,
            upload_budget,
        } = opts;
        let decoded = self.cache.drain_decoded();
        let atlas_state = (
            renderer.atlas().generation(),
            renderer.atlas().layout().capacity(),
            renderer.atlas().resident_count() == 0,
        );
        let plan_sig = current.signature_hash();
        let horizon_sig = horizon_signature_hash(horizon, is_playing);

        if decoded == 0
            && atlas_state == self.last_atlas_state
            && let Some((sp, sh, se, cached_rep)) = self.last_settled
            && sp == plan_sig
            && sh == horizon_sig
            && se == self.published_epoch
        {
            return ResidencyPublishReport {
                stats: ResidencyStats {
                    ram_used_bytes: self.cache.ram_used_bytes(),
                    in_flight: self.cache.in_flight_len(),
                    failed_bricks: cached_rep.stats.failed_bricks,
                    staged_horizon_frames: cached_rep.stats.staged_horizon_frames,
                    ..ResidencyStats::default()
                },
                more_gpu_work_ready: false,
                ..cached_rep
            };
        }

        let mut stats = ResidencyStats {
            decoded_this_tick: decoded,
            ..ResidencyStats::default()
        };

        if atlas_state != self.last_atlas_state {
            self.detect_stale_atlas(gpu, renderer, &mut stats);
        }

        let atlas_capacity = renderer.atlas().layout().capacity();
        let current_targets = current.target_bricks_dedup();

        let pin_key = (
            plan_sig,
            horizon_sig,
            self.published_epoch,
            atlas_capacity,
            is_playing,
        );
        let pin_dirty = self.last_pin_key != Some(pin_key)
            || (!self.last_allow_target_upload && decoded > 0)
            || stats.page_table_rebuilt;
        if pin_dirty {
            self.cached_gpu_horizon_count = if is_playing && !horizon.is_empty() {
                self.compute_gpu_horizon_count(atlas_capacity, &current_targets, horizon)
            } else {
                0
            };
            self.cached_fittable_tail = self.compute_fittable_tail_count(
                current,
                &current_targets,
                atlas_capacity,
                is_playing,
            );
        }
        let gpu_horizon_count = self.cached_gpu_horizon_count;
        let fittable_tail = self.cached_fittable_tail;

        if pin_dirty || decoded > 0 || self.published.is_none() {
            self.submit_plans_with_tail(current, horizon, fittable_tail, is_playing);
        }

        if self.cache.needs_eviction() {
            let mut ram_pinned: HashSet<BrickKey> = HashSet::new();
            if let Some(pub_ref) = self.published.as_ref() {
                ram_pinned.extend(pub_ref.keys.iter().copied());
            }
            if !is_playing {
                ram_pinned.extend(current.coarse_bricks.iter().copied());
                for (_, keys) in &current.tail_levels[..fittable_tail] {
                    ram_pinned.extend(keys.iter().copied());
                }
            }
            ram_pinned.extend(current_targets.iter().copied());
            for hp in horizon {
                ram_pinned.extend(hp.target_bricks_dedup());
            }
            self.cache.evict_ram_to_budget(&ram_pinned);
        }

        if pin_dirty {
            let decision = self.update_gpu_pins(
                gpu,
                renderer,
                &PinUpdateContext {
                    current,
                    current_targets: &current_targets,
                    horizon,
                    gpu_horizon_count,
                    fittable_tail,
                    is_playing,
                    atlas_capacity,
                },
                &mut stats,
            );
            self.last_allow_target_upload = decision.allow_target_upload;
            self.last_coarse_pinned = decision.coarse_pinned;
            self.last_target_oversubscribed = decision.target_oversubscribed;
            self.cached_pinned_fittable_tail = decision.pinned_tail;
            self.cached_pinned_gpu_horizon_count = decision.pinned_horizon;
            self.last_pin_key = Some((
                plan_sig,
                horizon_sig,
                self.published_epoch,
                atlas_capacity,
                is_playing,
            ));
        }
        let allow_target_upload = self.last_allow_target_upload;
        let pinned_fittable_tail = self.cached_pinned_fittable_tail;
        let pinned_gpu_horizon_count = self.cached_pinned_gpu_horizon_count;

        let upload_start = Instant::now();
        let pre_upload_atlas_gen = renderer.atlas().generation();
        let pre_upload_atlas_cap = renderer.atlas().layout().capacity();
        let mut upload_outcome = UploadOutcome::Complete;
        let mut target_gpu_ready = self.is_plan_target_gpu_ready(renderer, current);
        if !is_playing
            && !target_gpu_ready
            && self.last_coarse_pinned
            && !current.coarse_bricks.is_empty()
            && !self.is_slice_gpu_ready(renderer, &current.coarse_bricks)
        {
            upload_outcome = self.upload_keys(
                gpu,
                renderer,
                &current.coarse_bricks,
                upload_start,
                upload_budget,
                &mut stats,
            );
        }
        if allow_target_upload && upload_outcome == UploadOutcome::Complete && !target_gpu_ready {
            upload_outcome = self.upload_plan(
                gpu,
                renderer,
                current,
                upload_start,
                upload_budget,
                &mut stats,
            );
            target_gpu_ready = self.is_plan_target_gpu_ready(renderer, current);
        }
        if !is_playing
            && !defer_tail_upload
            && allow_target_upload
            && upload_outcome == UploadOutcome::Complete
            && pinned_fittable_tail > 0
            && target_gpu_ready
        {
            for (_, keys) in &current.tail_levels[..pinned_fittable_tail] {
                if upload_outcome != UploadOutcome::Complete {
                    break;
                }
                upload_outcome =
                    self.upload_keys(gpu, renderer, keys, upload_start, upload_budget, &mut stats);
            }
        }
        if is_playing
            && allow_target_upload
            && pinned_gpu_horizon_count > 0
            && upload_outcome == UploadOutcome::Complete
        {
            for hp in &horizon[..pinned_gpu_horizon_count] {
                if upload_outcome != UploadOutcome::Complete {
                    break;
                }
                upload_outcome =
                    self.upload_plan(gpu, renderer, hp, upload_start, upload_budget, &mut stats);
            }
        }
        let post_upload_atlas_gen = renderer.atlas().generation();
        let post_upload_atlas_cap = renderer.atlas().layout().capacity();
        if post_upload_atlas_gen != pre_upload_atlas_gen
            || post_upload_atlas_cap != pre_upload_atlas_cap
        {
            self.detect_stale_atlas(gpu, renderer, &mut stats);
        }
        target_gpu_ready = self.is_plan_target_gpu_ready(renderer, current);

        let already_at_target = self.published.as_ref().is_some_and(|p| {
            p.timepoint == current.timepoint
                && p.focus_sig == current.focus_sig
                && p.show_3d == current.show_3d
                && p.volume_lod == current.volume_lod
                && p.slice_lods == current.slice_lods
                && p.slice_visible == current.slice_visible
                && current_targets.iter().all(|k| p.keys.contains(k))
        });
        let cur_res_tail_lod = if !is_playing {
            self.compute_resident_tail_lod(renderer, current)
        } else {
            None
        };
        let tail_lod_advanced = !is_playing && cur_res_tail_lod != self.last_published_tail_lod;
        let should_resolve = if already_at_target && !stats.page_table_rebuilt {
            tail_lod_advanced || pin_dirty
        } else {
            stats.uploaded_this_tick > 0
                || decoded > 0
                || pin_dirty
                || self.published.is_none()
                || stats.page_table_rebuilt
        };
        if should_resolve
            && let Some(candidate) = self.resolve_presentation(renderer, current, !is_playing)
        {
            self.commit_presentation(gpu, renderer, candidate, &mut stats);
            self.last_published_tail_lod = cur_res_tail_lod;
        }

        let new_capacity = renderer.atlas().layout().capacity();
        let coarse_uploading = !is_playing
            && self.last_coarse_pinned
            && !current.coarse_bricks.is_empty()
            && !self.is_slice_gpu_ready(renderer, &current.coarse_bricks)
            && upload_outcome != UploadOutcome::OutOfMemory;
        let target_stalled = (self.last_target_oversubscribed && !coarse_uploading)
            || (upload_outcome == UploadOutcome::OutOfMemory && new_capacity == atlas_capacity);

        self.last_atlas_state = (
            renderer.atlas().generation(),
            new_capacity,
            renderer.atlas().resident_count() == 0,
        );

        let at_target_lods = self.published.as_ref().is_some_and(|p| {
            p.timepoint == current.timepoint
                && p.focus_sig == current.focus_sig
                && p.show_3d == current.show_3d
                && p.volume_lod == current.volume_lod
                && p.slice_lods == current.slice_lods
                && p.slice_visible == current.slice_visible
                && current_targets.iter().all(|k| p.keys.contains(k))
        });
        let current_published_at_target = target_gpu_ready && at_target_lods;

        let report = self.build_report(
            renderer,
            &ReportContext {
                current,
                current_targets: &current_targets,
                current_gpu_ready: target_gpu_ready,
                already_at_target,
                current_published_at_target,
                resident_volume_lod: cur_res_tail_lod,
                horizon,
                gpu_horizon_count,
                fittable_tail,
                is_playing,
                target_stalled,
                upload_budget_reached: upload_outcome == UploadOutcome::BudgetReached,
                defer_tail_upload,
            },
            stats,
        );

        if report.stats.missing_active == 0
            && !report.tail_warming
            && !report.stats.page_table_rebuilt
            && !report.more_gpu_work_ready
            && (!is_playing || (report.horizon_ready && already_at_target))
            && report.has_published
            && at_target_lods
        {
            self.last_settled = Some((plan_sig, horizon_sig, self.published_epoch, report));
        } else {
            self.last_settled = None;
        }
        report
    }

    pub fn try_publish_staged_plan(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        plan: &FrameBrickPlan,
        remaining_horizon: &[FrameBrickPlan],
        mut report: ResidencyPublishReport,
    ) -> ResidencyPublishReport {
        if let Some(candidate) = self.resolve_presentation(renderer, plan, false) {
            let mut pins = candidate.keys.clone();
            let atlas_capacity = renderer.atlas().layout().capacity();
            let horizon_budget = (atlas_capacity * 9) / 10;
            let mut used = self.count_non_constant_set(&pins);
            for hp in remaining_horizon {
                let hkeys = hp.target_bricks_dedup();
                let extra = self.count_non_constant_excluding(&hkeys, Some(&pins));
                if used + extra <= horizon_budget {
                    pins.extend(hkeys);
                    used += extra;
                } else {
                    break;
                }
            }
            renderer.atlas_mut().set_pinned(pins.iter().copied());
            self.commit_presentation(gpu, renderer, candidate, &mut report.stats);
            let target_bricks = plan.target_bricks_dedup();
            report.displayed_timepoint = plan.timepoint;
            report.published_volume_lod = plan.volume_lod;
            report.published_slice_lods = plan.slice_lods;
            report.has_published = true;
            report.target_bricks = target_bricks.len();
            report.ready_bricks = target_bricks.len();
            report.stats.missing_active = 0;
        }
        report
    }

    fn build_report(
        &self,
        renderer: &VolumeRenderer,
        ctx: &ReportContext<'_>,
        mut stats: ResidencyStats,
    ) -> ResidencyPublishReport {
        let ReportContext {
            current,
            current_targets,
            current_gpu_ready,
            already_at_target,
            current_published_at_target,
            resident_volume_lod,
            horizon,
            gpu_horizon_count,
            fittable_tail,
            is_playing,
            target_stalled,
            upload_budget_reached,
            defer_tail_upload,
        } = *ctx;

        let mut staged_horizon_frames = 0usize;
        if is_playing {
            for hp in &horizon[..gpu_horizon_count] {
                if self.is_plan_target_gpu_ready(renderer, hp) {
                    staged_horizon_frames += 1;
                } else {
                    break;
                }
            }
        }
        let target_tail_floor = if !is_playing && fittable_tail > 0 {
            current.tail_levels.get(fittable_tail - 1).map(|(l, _)| *l)
        } else {
            None
        };
        let tail_warming = !target_stalled
            && target_tail_floor.is_some()
            && resident_volume_lod.is_none_or(|r| r > target_tail_floor.unwrap());

        let horizon_ready = if !is_playing {
            current_published_at_target
        } else if gpu_horizon_count > 0 {
            current_published_at_target && staged_horizon_frames >= gpu_horizon_count
        } else if let Some(first) = horizon.first() {
            current_published_at_target && self.is_plan_target_ram_ready(first)
        } else {
            current_published_at_target
        };
        let next_ready = if !is_playing || !already_at_target || !current_published_at_target {
            false
        } else if let Some(first) = horizon.first() {
            if gpu_horizon_count > 0 {
                self.is_plan_target_gpu_ready(renderer, first)
            } else {
                self.is_plan_target_ram_ready(first)
            }
        } else {
            false
        };

        let target_bricks = current_targets.len();
        let ready_bricks = if current_gpu_ready {
            target_bricks
        } else {
            current_targets
                .iter()
                .filter(|&&k| self.is_brick_gpu_ready(renderer, k))
                .count()
        };
        stats.missing_active = target_bricks.saturating_sub(ready_bricks);
        stats.failed_bricks = current_targets
            .iter()
            .filter(|&&k| self.cache.is_failed(k))
            .count();
        stats.ram_used_bytes = self.cache.ram_used_bytes();
        stats.in_flight = self.cache.in_flight_len();
        stats.staged_horizon_frames = staged_horizon_frames;

        let (displayed_timepoint, published_volume_lod, published_slice_lods, has_published) =
            if let Some(p) = self.published.as_ref() {
                (p.timepoint, p.volume_lod, p.slice_lods, true)
            } else {
                (
                    current.timepoint,
                    current.volume_lod,
                    current.slice_lods,
                    false,
                )
            };

        let horizon_gpu_work_ready = is_playing
            && !target_stalled
            && stats.page_table_rebuilt
            && gpu_horizon_count > 0
            && staged_horizon_frames < gpu_horizon_count
            && horizon[..gpu_horizon_count]
                .iter()
                .any(|hp| self.has_uploadable_plan_bricks(renderer, hp));

        let more_gpu_work_ready = upload_budget_reached
            || horizon_gpu_work_ready
            || (stats.page_table_rebuilt
                && !target_stalled
                && (stats.missing_active > 0 || (tail_warming && !defer_tail_upload)));

        ResidencyPublishReport {
            stats,
            displayed_timepoint,
            published_volume_lod,
            resident_volume_lod,
            published_slice_lods,
            has_published,
            horizon_ready,
            next_ready,
            tail_warming,
            target_stalled,
            more_gpu_work_ready,
            target_bricks,
            ready_bricks,
        }
    }
}

fn horizon_signature_hash(horizon: &[FrameBrickPlan], is_playing: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    is_playing.hash(&mut h);
    horizon.len().hash(&mut h);
    for hp in horizon {
        hp.signature_hash().hash(&mut h);
    }
    h.finish()
}
