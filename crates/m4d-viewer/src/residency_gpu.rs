use crate::brick_cache::CachedPayload;
use crate::compile::FrameBrickPlan;
use crate::residency::{ResidencyManager, ResidencyStats};
use m4d_format::BrickKey;
use m4d_render::{ENTRY_RESIDENT, ENTRY_RESIDENT_MASKED, GpuContext, VolumeRenderer};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) struct PinUpdateContext<'a> {
    pub current: &'a FrameBrickPlan,
    pub current_targets: &'a [BrickKey],
    pub horizon: &'a [FrameBrickPlan],
    pub gpu_horizon_count: usize,
    pub fittable_tail: usize,
    pub is_playing: bool,
    pub atlas_capacity: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PinDecision {
    pub allow_target_upload: bool,
    pub coarse_pinned: bool,
    pub pinned_tail: usize,
    pub pinned_horizon: usize,
    pub target_oversubscribed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UploadOutcome {
    Complete,
    BudgetReached,
    OutOfMemory,
}

impl ResidencyManager {
    pub fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.cache.set_wakeup(wakeup);
    }

    pub fn retry_failed_bricks(&mut self) -> usize {
        let failed_keys = self.cache.retry_failed();
        if !failed_keys.is_empty() {
            if let Some(pub_ref) = self.published.as_mut() {
                for key in &failed_keys {
                    pub_ref.keys.remove(key);
                }
            }
            self.last_pin_key = None;
            self.last_settled = None;
        }
        failed_keys.len()
    }

    pub(crate) fn detect_stale_atlas(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        stats: &mut ResidencyStats,
    ) {
        let Some(pub_ref) = self.published.as_ref() else {
            return;
        };
        let stale_atlas = pub_ref.entries.iter().any(|e| {
            if e.flags != ENTRY_RESIDENT && e.flags != ENTRY_RESIDENT_MASKED {
                return false;
            }
            let key = BrickKey {
                t: pub_ref.timepoint,
                c: e.channel(),
                lod: e.lod(),
                bx: e.bx,
                by: e.by,
                bz: e.bz,
            };
            renderer.atlas().get(key).is_none()
        });
        if stale_atlas {
            self.published = None;
            self.published_epoch = self.published_epoch.wrapping_add(1);
            self.last_published_tail_lod = None;
            self.last_pin_key = None;
            self.last_settled = None;
            renderer.update_page_table(gpu, &[]);
            stats.page_table_rebuilt = true;
        }
    }

    pub(crate) fn update_gpu_pins(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        ctx: &PinUpdateContext<'_>,
        stats: &mut ResidencyStats,
    ) -> PinDecision {
        let PinUpdateContext {
            current,
            current_targets,
            horizon,
            gpu_horizon_count,
            fittable_tail,
            is_playing,
            atlas_capacity,
        } = *ctx;

        let mut gpu_pins: HashSet<BrickKey> = HashSet::new();
        let pub_non_const = self
            .published
            .as_ref()
            .map(|p| self.count_non_constant_set(&p.keys))
            .unwrap_or(0);
        let target_extra_non_const = self.count_non_constant_excluding(
            current_targets,
            self.published.as_ref().map(|p| &p.keys),
        );
        let target_total_non_const = self.count_non_constant_excluding(current_targets, None);
        let target_oversubscribed = target_total_non_const > atlas_capacity;
        let coarse_extra_non_const = if !is_playing && current.coarse_lod.is_some() {
            self.count_non_constant_excluding(
                &current.coarse_bricks,
                self.published.as_ref().map(|p| &p.keys),
            )
        } else {
            0
        };
        let coarse_total_non_const = if !is_playing && current.coarse_lod.is_some() {
            self.count_non_constant_excluding(&current.coarse_bricks, None)
        } else {
            0
        };

        let mut allow_target_upload = true;
        let mut coarse_pinned = false;
        let mut pinned_tail = 0usize;
        let mut pinned_horizon = 0usize;
        let horizon_budget = (atlas_capacity * 9) / 10;

        if !target_oversubscribed && pub_non_const + target_extra_non_const <= atlas_capacity {
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            gpu_pins.extend(current_targets.iter().copied());
            let mut used = self.count_non_constant_set(&gpu_pins);
            if !is_playing && !current.coarse_bricks.is_empty() {
                let extra =
                    self.count_non_constant_excluding(&current.coarse_bricks, Some(&gpu_pins));
                if used + extra <= atlas_capacity {
                    gpu_pins.extend(current.coarse_bricks.iter().copied());
                    used += extra;
                    coarse_pinned = true;
                }
            }
            if !is_playing && fittable_tail > 0 {
                for (_, keys) in &current.tail_levels[..fittable_tail] {
                    let extra = self.count_non_constant_excluding(keys, Some(&gpu_pins));
                    if used + extra <= atlas_capacity {
                        gpu_pins.extend(keys.iter().copied());
                        used += extra;
                        pinned_tail += 1;
                    } else {
                        break;
                    }
                }
            }
            if is_playing && gpu_horizon_count > 0 {
                for hp in &horizon[..gpu_horizon_count] {
                    let hkeys = hp.target_bricks_dedup();
                    let extra = self.count_non_constant_excluding(&hkeys, Some(&gpu_pins));
                    if used + extra <= horizon_budget {
                        gpu_pins.extend(hkeys);
                        used += extra;
                        pinned_horizon += 1;
                    } else {
                        break;
                    }
                }
            }
        } else if !is_playing
            && let Some(clod) = current.coarse_lod
            && self.published.as_ref().is_none_or(|p| {
                p.timepoint != current.timepoint
                    || (current.show_3d && p.focus_sig != current.focus_sig)
            })
            && !self.published.as_ref().is_some_and(|p| {
                p.timepoint == current.timepoint
                    && if current.show_3d {
                        p.volume_lod == clod
                    } else {
                        current.slice_visible.iter().enumerate().all(|(i, &vis)| {
                            !vis || (p.slice_visible[i] && p.slice_lods[i] == clod)
                        }) && current.coarse_bricks.iter().all(|k| p.keys.contains(k))
                    }
            })
            && pub_non_const + coarse_extra_non_const <= atlas_capacity
        {
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            gpu_pins.extend(current.coarse_bricks.iter().copied());
            coarse_pinned = true;
            allow_target_upload = false;
        } else if !target_oversubscribed && self.is_plan_target_ram_ready(current) {
            if self.published.take().is_some() {
                self.published_epoch = self.published_epoch.wrapping_add(1);
                self.last_settled = None;
                renderer.update_page_table(gpu, &[]);
                stats.page_table_rebuilt = true;
            }
            gpu_pins.extend(current_targets.iter().copied());
            let mut used = self.count_non_constant_set(&gpu_pins);
            if !is_playing && fittable_tail > 0 {
                for (_, keys) in &current.tail_levels[..fittable_tail] {
                    let extra = self.count_non_constant_excluding(keys, Some(&gpu_pins));
                    if used + extra <= atlas_capacity {
                        gpu_pins.extend(keys.iter().copied());
                        used += extra;
                        pinned_tail += 1;
                    } else {
                        break;
                    }
                }
            }
            if is_playing && gpu_horizon_count > 0 {
                for hp in &horizon[..gpu_horizon_count] {
                    let hkeys = hp.target_bricks_dedup();
                    let extra = self.count_non_constant_excluding(&hkeys, Some(&gpu_pins));
                    if used + extra <= horizon_budget {
                        gpu_pins.extend(hkeys);
                        used += extra;
                        pinned_horizon += 1;
                    } else {
                        break;
                    }
                }
            }
        } else if target_oversubscribed
            && !is_playing
            && current.coarse_lod.is_some()
            && coarse_total_non_const <= atlas_capacity
            && current
                .coarse_bricks
                .iter()
                .all(|k| self.cache.contains(*k))
            && !self.published.as_ref().is_some_and(|p| {
                p.timepoint == current.timepoint
                    && current.coarse_bricks.iter().all(|k| p.keys.contains(k))
            })
        {
            if pub_non_const + coarse_extra_non_const > atlas_capacity
                && self.published.take().is_some()
            {
                self.published_epoch = self.published_epoch.wrapping_add(1);
                self.last_settled = None;
                renderer.update_page_table(gpu, &[]);
                stats.page_table_rebuilt = true;
            }
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            gpu_pins.extend(current.coarse_bricks.iter().copied());
            coarse_pinned = true;
            allow_target_upload = false;
        } else {
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            allow_target_upload = false;
        }

        renderer.atlas_mut().set_pinned(gpu_pins.iter().copied());
        PinDecision {
            allow_target_upload,
            coarse_pinned,
            pinned_tail,
            pinned_horizon,
            target_oversubscribed,
        }
    }

    pub(crate) fn upload_plan(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        plan: &FrameBrickPlan,
        upload_start: Instant,
        upload_budget: Duration,
        stats: &mut ResidencyStats,
    ) -> UploadOutcome {
        let mut outcome = UploadOutcome::Complete;
        for (vis, bricks) in plan.slice_visible.iter().zip(plan.slice_bricks.iter()) {
            if *vis && outcome == UploadOutcome::Complete {
                outcome =
                    self.upload_keys(gpu, renderer, bricks, upload_start, upload_budget, stats);
            }
        }
        if plan.show_3d && outcome == UploadOutcome::Complete {
            outcome = self.upload_keys(
                gpu,
                renderer,
                &plan.volume_bricks,
                upload_start,
                upload_budget,
                stats,
            );
        }
        outcome
    }

    pub(crate) fn upload_keys(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        keys: &[BrickKey],
        upload_start: Instant,
        upload_budget: Duration,
        stats: &mut ResidencyStats,
    ) -> UploadOutcome {
        for &key in keys {
            if renderer.atlas().get(key).is_some() {
                continue;
            }
            let Some(cached) = self.cache.get(&key) else {
                continue;
            };
            let min_val = cached.min_val;
            let max_val = cached.max_val;
            if let CachedPayload::RawBytes { scalar, valid_mask } = &cached.payload {
                if upload_start.elapsed() > upload_budget && stats.uploaded_this_tick > 0 {
                    return UploadOutcome::BudgetReached;
                }
                match renderer.atlas_mut().upload_brick(
                    gpu,
                    key,
                    scalar,
                    valid_mask.as_deref(),
                    min_val,
                    max_val,
                ) {
                    Ok(_) => {
                        stats.uploaded_this_tick += 1;
                    }
                    Err(_) => {
                        return UploadOutcome::OutOfMemory;
                    }
                }
            }
        }
        UploadOutcome::Complete
    }

    pub(crate) fn count_non_constant_set(&self, keys: &HashSet<BrickKey>) -> usize {
        keys.iter()
            .filter(|&&k| self.cache.is_non_constant_key(k))
            .count()
    }

    pub(crate) fn count_non_constant_excluding(
        &self,
        keys: &[BrickKey],
        exclude: Option<&HashSet<BrickKey>>,
    ) -> usize {
        let mut seen = HashSet::new();
        let mut count = 0usize;
        for &k in keys {
            if exclude.is_some_and(|ex| ex.contains(&k)) {
                continue;
            }
            if seen.insert(k) && self.cache.is_non_constant_key(k) {
                count += 1;
            }
        }
        count
    }

    pub(crate) fn compute_resident_tail_lod(
        &self,
        renderer: &VolumeRenderer,
        current: &FrameBrickPlan,
    ) -> Option<u32> {
        let mut res = None;
        for (lod, keys) in &current.tail_levels {
            if self.is_slice_gpu_ready(renderer, keys) {
                res = Some(*lod);
            } else {
                break;
            }
        }
        res
    }

    pub(crate) fn compute_fittable_tail_count(
        &self,
        current: &FrameBrickPlan,
        current_targets: &[BrickKey],
        atlas_capacity: usize,
        is_playing: bool,
    ) -> usize {
        if is_playing || current.tail_levels.is_empty() || atlas_capacity == 0 {
            return 0;
        }
        let mut used_keys: HashSet<BrickKey> = HashSet::new();
        for &k in current_targets {
            if self.cache.is_non_constant_key(k) {
                used_keys.insert(k);
            }
        }
        if !current.coarse_bricks.is_empty() {
            let coarse_extra =
                self.count_non_constant_excluding(&current.coarse_bricks, Some(&used_keys));
            if used_keys.len() + coarse_extra <= atlas_capacity {
                for &k in current.coarse_bricks.iter() {
                    if self.cache.is_non_constant_key(k) {
                        used_keys.insert(k);
                    }
                }
            }
        }
        let mut count = 0usize;
        for (_, keys) in &current.tail_levels {
            let extra = self.count_non_constant_excluding(keys, Some(&used_keys));
            if used_keys.len() + extra <= atlas_capacity {
                for &k in keys.iter() {
                    if self.cache.is_non_constant_key(k) {
                        used_keys.insert(k);
                    }
                }
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    pub(crate) fn compute_gpu_horizon_count(
        &self,
        atlas_capacity: usize,
        current_targets: &[BrickKey],
        horizon: &[FrameBrickPlan],
    ) -> usize {
        let budget = (atlas_capacity * 9) / 10;
        let mut used_keys: HashSet<BrickKey> = HashSet::new();
        for &k in current_targets {
            if self.cache.is_non_constant_key(k) {
                used_keys.insert(k);
            }
        }
        let mut count = 0usize;
        for hp in horizon {
            let hkeys = hp.target_bricks_dedup();
            let extra = self.count_non_constant_excluding(&hkeys, Some(&used_keys));
            if used_keys.len() + extra <= budget {
                for k in hkeys {
                    if self.cache.is_non_constant_key(k) {
                        used_keys.insert(k);
                    }
                }
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    pub(crate) fn has_uploadable_horizon_work(
        &self,
        renderer: &VolumeRenderer,
        current: &FrameBrickPlan,
        horizon: &[FrameBrickPlan],
    ) -> bool {
        if horizon.is_empty() {
            return false;
        }
        let current_targets = current.target_bricks_dedup();
        let gpu_count = self.compute_gpu_horizon_count(
            renderer.atlas().layout().capacity(),
            &current_targets,
            horizon,
        );
        horizon[..gpu_count]
            .iter()
            .any(|hp| self.has_uploadable_plan_bricks(renderer, hp))
    }
}
