use crate::brick_cache::CachedPayload;
use crate::compile::FrameBrickPlan;
use crate::residency::{PublishedPresentation, ResidencyManager, ResidencyStats};
use m4d_format::BrickKey;
use m4d_render::{
    ENTRY_CONSTANT, ENTRY_RESIDENT, ENTRY_RESIDENT_MASKED, ENTRY_VOID, GpuContext, PageTableEntry,
    VolumeRenderer,
};
use std::collections::HashSet;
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

impl ResidencyManager {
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
    ) -> (bool, bool) {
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
        let target_non_const = self.count_non_constant_excluding(
            current_targets,
            self.published.as_ref().map(|p| &p.keys),
        );
        let coarse_non_const = if !is_playing && current.coarse_lod.is_some() {
            self.count_non_constant_excluding(
                &current.coarse_bricks,
                self.published.as_ref().map(|p| &p.keys),
            )
        } else {
            0
        };

        let mut allow_target_upload = true;
        let mut coarse_pinned = false;
        if pub_non_const + target_non_const <= atlas_capacity {
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            if !is_playing
                && !current.coarse_bricks.is_empty()
                && pub_non_const + target_non_const + coarse_non_const <= atlas_capacity
            {
                gpu_pins.extend(current.coarse_bricks.iter().copied());
                coarse_pinned = true;
            }
            gpu_pins.extend(current_targets.iter().copied());
            if !is_playing && fittable_tail > 0 {
                let mut used = self.count_non_constant_set(&gpu_pins);
                for (_, keys) in &current.tail_levels[..fittable_tail] {
                    let extra = self.count_non_constant_excluding(keys, Some(&gpu_pins));
                    if used + extra <= atlas_capacity {
                        gpu_pins.extend(keys.iter().copied());
                        used += extra;
                    } else {
                        break;
                    }
                }
            }
            if gpu_horizon_count > 0 {
                let mut used = self.count_non_constant_set(&gpu_pins);
                for hp in &horizon[..gpu_horizon_count] {
                    let hkeys = hp.target_bricks_dedup();
                    let extra = self.count_non_constant_excluding(&hkeys, Some(&gpu_pins));
                    if used + extra <= atlas_capacity {
                        gpu_pins.extend(hkeys);
                        used += extra;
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
            && pub_non_const + coarse_non_const <= atlas_capacity
        {
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            gpu_pins.extend(current.coarse_bricks.iter().copied());
            coarse_pinned = true;
            allow_target_upload = false;
        } else if self.is_plan_target_ram_ready(current) {
            if self.published.take().is_some() {
                self.published_epoch = self.published_epoch.wrapping_add(1);
                self.last_settled = None;
                renderer.update_page_table(gpu, &[]);
                stats.page_table_rebuilt = true;
            }
            gpu_pins.extend(current_targets.iter().copied());
            if !is_playing && fittable_tail > 0 {
                let mut used = self.count_non_constant_set(&gpu_pins);
                for (_, keys) in &current.tail_levels[..fittable_tail] {
                    let extra = self.count_non_constant_excluding(keys, Some(&gpu_pins));
                    if used + extra <= atlas_capacity {
                        gpu_pins.extend(keys.iter().copied());
                        used += extra;
                    } else {
                        break;
                    }
                }
            }
        } else {
            if let Some(pub_ref) = self.published.as_ref() {
                gpu_pins.extend(pub_ref.keys.iter().copied());
            }
            allow_target_upload = false;
        }

        renderer.atlas_mut().set_pinned(gpu_pins.iter().copied());
        (allow_target_upload, coarse_pinned)
    }

    pub(crate) fn upload_plan(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        plan: &FrameBrickPlan,
        upload_start: Instant,
        upload_budget: Duration,
        stats: &mut ResidencyStats,
    ) -> bool {
        let mut budget_ok = true;
        for (vis, bricks) in plan.slice_visible.iter().zip(plan.slice_bricks.iter()) {
            if *vis && budget_ok {
                budget_ok =
                    self.upload_keys(gpu, renderer, bricks, upload_start, upload_budget, stats);
            }
        }
        if plan.show_3d && budget_ok {
            budget_ok = self.upload_keys(
                gpu,
                renderer,
                &plan.volume_bricks,
                upload_start,
                upload_budget,
                stats,
            );
        }
        budget_ok
    }

    pub(crate) fn upload_keys(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        keys: &[BrickKey],
        upload_start: Instant,
        upload_budget: Duration,
        stats: &mut ResidencyStats,
    ) -> bool {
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
                    return false;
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
                        return false;
                    }
                }
            }
        }
        true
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

    pub(crate) fn is_brick_gpu_ready(&self, renderer: &VolumeRenderer, key: BrickKey) -> bool {
        let Some(cached) = self.cache.get(&key) else {
            return false;
        };
        match cached.payload {
            CachedPayload::Void | CachedPayload::Constant(_) => true,
            CachedPayload::RawBytes { .. } => renderer.atlas().get(key).is_some(),
        }
    }

    pub(crate) fn is_slice_gpu_ready(
        &self,
        renderer: &VolumeRenderer,
        bricks: &[BrickKey],
    ) -> bool {
        bricks.iter().all(|&k| self.is_brick_gpu_ready(renderer, k))
    }

    fn is_published_volume_ready(
        &self,
        renderer: &VolumeRenderer,
        prev: &PublishedPresentation,
    ) -> bool {
        self.is_published_lod_ready(renderer, prev, prev.volume_lod)
    }

    fn is_published_lod_ready(
        &self,
        renderer: &VolumeRenderer,
        prev: &PublishedPresentation,
        lod: u32,
    ) -> bool {
        let mut any = false;
        for &k in &prev.keys {
            if k.lod == lod {
                any = true;
                if !self.is_brick_gpu_ready(renderer, k) {
                    return false;
                }
            }
        }
        any
    }

    pub(crate) fn is_plan_target_gpu_ready(
        &self,
        renderer: &VolumeRenderer,
        plan: &FrameBrickPlan,
    ) -> bool {
        for (vis, bricks) in plan.slice_visible.iter().zip(plan.slice_bricks.iter()) {
            if *vis && !self.is_slice_gpu_ready(renderer, bricks) {
                return false;
            }
        }
        !plan.show_3d || self.is_slice_gpu_ready(renderer, &plan.volume_bricks)
    }

    pub(crate) fn is_plan_target_ram_ready(&self, plan: &FrameBrickPlan) -> bool {
        for (vis, bricks) in plan.slice_visible.iter().zip(plan.slice_bricks.iter()) {
            if *vis && !bricks.iter().all(|&k| self.cache.contains(k)) {
                return false;
            }
        }
        !plan.show_3d || plan.volume_bricks.iter().all(|&k| self.cache.contains(k))
    }

    pub(crate) fn resolve_presentation(
        &self,
        renderer: &VolumeRenderer,
        plan: &FrameBrickPlan,
        allow_coarse_fallback: bool,
    ) -> Option<PublishedPresentation> {
        if plan.visible_channels.is_empty() || !plan.has_any_visible_panel() {
            return Some(PublishedPresentation {
                timepoint: plan.timepoint,
                focus_sig: plan.focus_sig,
                volume_lod: plan.volume_lod,
                slice_lods: plan.slice_lods,
                slice_visible: plan.slice_visible,
                keys: HashSet::new(),
                entries: Vec::new(),
            });
        }

        let coarse_ready = allow_coarse_fallback
            && plan.coarse_lod.is_some()
            && self.is_slice_gpu_ready(renderer, &plan.coarse_bricks);

        let mut resolved_slice_lods = plan.slice_lods;
        let mut resolved_slice_visible = [false; 3];
        let mut publish_keys = Vec::new();
        let mut seen = HashSet::new();
        let mut include_coarse = false;

        for (idx, resolved_lod) in resolved_slice_lods.iter_mut().enumerate() {
            if !plan.slice_visible[idx] {
                continue;
            }
            resolved_slice_visible[idx] = true;
            if self.is_slice_gpu_ready(renderer, &plan.slice_bricks[idx]) {
                *resolved_lod = plan.slice_lods[idx];
                for &k in &plan.slice_bricks[idx] {
                    if seen.insert(k) {
                        publish_keys.push(k);
                    }
                }
            } else if let Some(prev) = self.published.as_ref().filter(|p| {
                p.timepoint == plan.timepoint
                    && p.slice_visible[idx]
                    && plan.coarse_lod.is_none_or(|c| p.slice_lods[idx] < c)
                    && (p.slice_lods[idx] > plan.slice_lods[idx]
                        || plan.slice_bricks[idx].iter().all(|k| p.keys.contains(k)))
                    && self.is_published_lod_ready(renderer, p, p.slice_lods[idx])
            }) {
                *resolved_lod = prev.slice_lods[idx];
                for &k in &prev.keys {
                    if k.lod == prev.slice_lods[idx] && seen.insert(k) {
                        publish_keys.push(k);
                    }
                }
            } else if coarse_ready {
                *resolved_lod = plan.coarse_lod.unwrap();
                include_coarse = true;
            } else {
                return None;
            }
        }

        let mut resolved_volume_lod = plan.volume_lod;
        if plan.show_3d {
            if self.is_slice_gpu_ready(renderer, &plan.volume_bricks) {
                resolved_volume_lod = plan.volume_lod;
                for &k in plan.volume_bricks.iter() {
                    if seen.insert(k) {
                        publish_keys.push(k);
                    }
                }
            } else if let Some((tlod, tkeys)) = plan.tail_levels.iter().rev().find(|(lod, keys)| {
                *lod >= plan.volume_lod && self.is_slice_gpu_ready(renderer, keys)
            }) {
                resolved_volume_lod = *tlod;
                for &k in tkeys.iter() {
                    if seen.insert(k) {
                        publish_keys.push(k);
                    }
                }
            } else if let Some(prev) = self.published.as_ref().filter(|p| {
                p.timepoint == plan.timepoint
                    && p.focus_sig == plan.focus_sig
                    && plan.coarse_lod.is_none_or(|c| p.volume_lod < c)
                    && self.is_published_volume_ready(renderer, p)
            }) {
                resolved_volume_lod = prev.volume_lod;
                for &k in &prev.keys {
                    if k.lod == prev.volume_lod && seen.insert(k) {
                        publish_keys.push(k);
                    }
                }
            } else if coarse_ready {
                resolved_volume_lod = plan.coarse_lod.unwrap();
                include_coarse = true;
            } else {
                return None;
            }
        }

        if allow_coarse_fallback {
            for (_, keys) in &plan.tail_levels {
                if self.is_slice_gpu_ready(renderer, keys) {
                    for &k in keys.iter() {
                        if seen.insert(k) {
                            publish_keys.push(k);
                        }
                    }
                } else {
                    break;
                }
            }
        }

        if include_coarse {
            for &k in plan.coarse_bricks.iter() {
                if seen.insert(k) {
                    publish_keys.push(k);
                }
            }
        }

        let mut entries = Vec::with_capacity(publish_keys.len());
        for &key in &publish_keys {
            let cached = self.cache.get(&key)?;
            match &cached.payload {
                CachedPayload::Void => {
                    entries.push(PageTableEntry {
                        bx: key.bx,
                        by: key.by,
                        bz: key.bz,
                        channel_lod: PageTableEntry::pack_channel_lod(key.c, key.lod),
                        page_slot: 0,
                        min_max: 0,
                        flags: ENTRY_VOID,
                        _pad: 0,
                    });
                }
                CachedPayload::Constant(v) => {
                    entries.push(PageTableEntry {
                        bx: key.bx,
                        by: key.by,
                        bz: key.bz,
                        channel_lod: PageTableEntry::pack_channel_lod(key.c, key.lod),
                        page_slot: 0,
                        min_max: PageTableEntry::pack_min_max(*v, *v),
                        flags: ENTRY_CONSTANT,
                        _pad: 0,
                    });
                }
                CachedPayload::RawBytes { valid_mask, .. } => {
                    let s = renderer.atlas().get(key)?;
                    entries.push(PageTableEntry {
                        bx: key.bx,
                        by: key.by,
                        bz: key.bz,
                        channel_lod: PageTableEntry::pack_channel_lod(key.c, key.lod),
                        page_slot: PageTableEntry::pack_page_slot(s.page, s.local_slot),
                        min_max: PageTableEntry::pack_min_max(s.min_val, s.max_val),
                        flags: if valid_mask.is_some() {
                            ENTRY_RESIDENT_MASKED
                        } else {
                            ENTRY_RESIDENT
                        },
                        _pad: 0,
                    });
                }
            }
        }

        Some(PublishedPresentation {
            timepoint: plan.timepoint,
            focus_sig: plan.focus_sig,
            volume_lod: resolved_volume_lod,
            slice_lods: resolved_slice_lods,
            slice_visible: resolved_slice_visible,
            keys: seen,
            entries,
        })
    }

    pub(crate) fn commit_presentation(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        candidate: PublishedPresentation,
        stats: &mut ResidencyStats,
    ) {
        let entries_same = self
            .published
            .as_ref()
            .is_some_and(|prev| prev.entries == candidate.entries);
        let unchanged = entries_same
            && self.published.as_ref().is_some_and(|prev| {
                prev.timepoint == candidate.timepoint
                    && prev.focus_sig == candidate.focus_sig
                    && prev.volume_lod == candidate.volume_lod
                    && prev.slice_lods == candidate.slice_lods
                    && prev.slice_visible == candidate.slice_visible
            });
        if !unchanged {
            if !entries_same {
                renderer.update_page_table(gpu, &candidate.entries);
            }
            self.published = Some(candidate);
            self.published_epoch = self.published_epoch.wrapping_add(1);
            self.last_pin_key = None;
            self.last_settled = None;
            stats.page_table_rebuilt = true;
        }
    }
}
