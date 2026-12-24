use crate::brick_cache::CachedPayload;
use crate::compile::FrameBrickPlan;
use crate::residency::{PublishedPresentation, ResidencyManager, ResidencyStats};
use m4d_format::{BRICK_CORE_DIM, BrickKey, Manifest};
use m4d_render::{
    ENTRY_CONSTANT, ENTRY_RESIDENT, ENTRY_RESIDENT_MASKED, ENTRY_VOID, GpuContext, PageTableEntry,
    VolumeRenderer,
};
use std::collections::HashSet;

impl ResidencyManager {
    pub(crate) fn is_brick_gpu_ready(&self, renderer: &VolumeRenderer, key: BrickKey) -> bool {
        let Some(cached) = self.cache.get(&key) else {
            return false;
        };
        match cached.payload {
            CachedPayload::Void | CachedPayload::Constant(_) | CachedPayload::Failed => true,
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

    pub(crate) fn has_uploadable_plan_bricks(
        &self,
        renderer: &VolumeRenderer,
        plan: &FrameBrickPlan,
    ) -> bool {
        let is_uploadable = |&key: &BrickKey| {
            renderer.atlas().get(key).is_none()
                && self
                    .cache
                    .get(&key)
                    .is_some_and(|c| matches!(c.payload, CachedPayload::RawBytes { .. }))
        };
        for (vis, bricks) in plan.slice_visible.iter().zip(plan.slice_bricks.iter()) {
            if *vis && bricks.iter().any(is_uploadable) {
                return true;
            }
        }
        plan.show_3d && plan.volume_bricks.iter().any(is_uploadable)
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
                show_3d: plan.show_3d,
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
                    && p.slice_lods[idx] >= plan.slice_lods[idx]
                    && published_lod_covers_slice_bricks(
                        self.cache.manifest(),
                        p,
                        p.slice_lods[idx],
                        &plan.slice_bricks[idx],
                    )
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
                    && p.show_3d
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
                CachedPayload::Void | CachedPayload::Failed => {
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
            show_3d: plan.show_3d,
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
                    && prev.show_3d == candidate.show_3d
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

fn published_lod_covers_slice_bricks(
    manifest: &Manifest,
    prev: &PublishedPresentation,
    prev_lod: u32,
    plan_bricks: &[BrickKey],
) -> bool {
    let Some(prev_lvl) = manifest.levels.get(prev_lod as usize) else {
        return false;
    };
    let prev_grid = prev_lvl.brick_grid_xyz();
    let dims = manifest.dimensions_xyz;
    for &k in plan_bricks {
        if k.lod == prev_lod {
            if !prev.keys.contains(&k) {
                return false;
            }
            continue;
        }
        let Some(k_lvl) = manifest.levels.get(k.lod as usize) else {
            return false;
        };
        let mut ranges = [(0u32, 0u32); 3];
        let k_coords = [k.bx, k.by, k.bz];
        for axis in 0..3 {
            let k_scale = u64::from(k_lvl.scale_xyz[axis].max(1));
            let p_scale = u64::from(prev_lvl.scale_xyz[axis].max(1));
            let dim = u64::from(dims[axis].max(1));
            let full_start =
                (u64::from(k_coords[axis]) * u64::from(BRICK_CORE_DIM) * k_scale).min(dim - 1);
            let full_end_excl =
                ((u64::from(k_coords[axis]) + 1) * u64::from(BRICK_CORE_DIM) * k_scale).min(dim);
            let full_end = full_end_excl.saturating_sub(1).max(full_start);
            let p_b0 = ((full_start / p_scale) / u64::from(BRICK_CORE_DIM)) as u32;
            let p_b1 = ((full_end / p_scale) / u64::from(BRICK_CORE_DIM)) as u32;
            let max_b = prev_grid[axis].saturating_sub(1);
            ranges[axis] = (p_b0.min(max_b), p_b1.min(max_b));
        }
        for bz in ranges[2].0..=ranges[2].1 {
            for by in ranges[1].0..=ranges[1].1 {
                for bx in ranges[0].0..=ranges[0].1 {
                    let ancestor = BrickKey {
                        t: k.t,
                        c: k.c,
                        lod: prev_lod,
                        bx,
                        by,
                        bz,
                    };
                    if !prev.keys.contains(&ancestor) {
                        return false;
                    }
                }
            }
        }
    }
    true
}
