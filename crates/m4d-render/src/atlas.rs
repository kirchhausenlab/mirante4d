use crate::context::{GpuContext, RenderError};
use crate::mask_pool::MaskPool;
use bytemuck::{Pod, Zeroable};
use m4d_format::{BRICK_PAYLOAD_DIM, BrickKey, IntensityType};
use std::collections::{HashMap, VecDeque};

pub const MAX_SCALAR_PAGES: usize = 8;
pub const ENTRY_EMPTY: u32 = 0;
pub const ENTRY_RESIDENT: u32 = 1;
pub const ENTRY_CONSTANT: u32 = 2;
pub const ENTRY_RESIDENT_MASKED: u32 = 3;
pub const ENTRY_VOID: u32 = 4;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq, Eq)]
pub struct PageTableEntry {
    pub bx: u32,
    pub by: u32,
    pub bz: u32,
    pub channel_lod: u32,
    pub page_slot: u32,
    pub min_max: u32,
    pub flags: u32,
    pub _pad: u32,
}

impl PageTableEntry {
    pub fn pack_channel_lod(channel: u32, lod: u32) -> u32 {
        (channel << 8) | (lod & 0xFF)
    }

    pub fn channel(self) -> u32 {
        self.channel_lod >> 8
    }

    pub fn lod(self) -> u32 {
        self.channel_lod & 0xFF
    }

    pub fn pack_page_slot(page: u32, slot: u32) -> u32 {
        (page << 24) | (slot & 0x00FF_FFFF)
    }

    pub fn pack_min_max(min_val: u16, max_val: u16) -> u32 {
        u32::from(min_val) | (u32::from(max_val) << 16)
    }
}

pub fn brick_hash(bx: u32, by: u32, bz: u32, channel_lod: u32) -> u32 {
    let mut h = bx.wrapping_mul(0x9E37_79B1);
    h ^= by.wrapping_mul(0x85EB_CA77);
    h = h.rotate_left(13).wrapping_mul(0xC2B2_AE3D);
    h ^= bz.wrapping_mul(0x27D4_EB2F);
    h = h.rotate_left(15).wrapping_mul(0x1656_67B1);
    h ^= channel_lod;
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtlasLayout {
    pub intensity_type: IntensityType,
    pub texture_format: wgpu::TextureFormat,
    pub hardware_filterable: bool,
    pub page_slots_xyz: [u32; 3],
    pub page_texels_xyz: [u32; 3],
    pub slots_per_page: u32,
    pub max_pages: usize,
    pub bytes_per_page: u64,
}

impl AtlasLayout {
    pub fn choose(
        intensity_type: IntensityType,
        budget_bytes: u64,
        max_3d_dim: u32,
        supports_r16_unorm: bool,
    ) -> Self {
        let (texture_format, hardware_filterable) = match intensity_type {
            IntensityType::U8 => (wgpu::TextureFormat::R8Unorm, true),
            IntensityType::U16 if supports_r16_unorm => (wgpu::TextureFormat::R16Unorm, true),
            IntensityType::U16 => (wgpu::TextureFormat::R16Uint, false),
        };
        let max_axis_slots = (max_3d_dim / BRICK_PAYLOAD_DIM).max(1);
        let bytes_per_brick = u64::from(BRICK_PAYLOAD_DIM)
            * u64::from(BRICK_PAYLOAD_DIM)
            * u64::from(BRICK_PAYLOAD_DIM)
            * (intensity_type.bytes_per_voxel() as u64);
        const MAX_PAGE_BYTES: u64 = 2_000_000_000;
        let max_slots_per_page = (MAX_PAGE_BYTES / bytes_per_brick.max(1))
            .min(u64::from(max_axis_slots).pow(3))
            .max(1);
        let target_total_slots = (budget_bytes / bytes_per_brick.max(1)).max(1);
        let desired_pages = if budget_bytes <= 512 * 1024 * 1024 {
            2u64
        } else if budget_bytes <= 2 * 1024 * 1024 * 1024 {
            4u64
        } else {
            budget_bytes
                .div_ceil(MAX_PAGE_BYTES)
                .clamp(4, MAX_SCALAR_PAGES as u64)
        };
        let target_per_page = target_total_slots
            .div_ceil(desired_pages)
            .min(max_slots_per_page)
            .max(1);
        let page_slots_xyz = pick_balanced_page_slots(target_per_page, max_axis_slots);
        let page_texels_xyz = [
            page_slots_xyz[0] * BRICK_PAYLOAD_DIM,
            page_slots_xyz[1] * BRICK_PAYLOAD_DIM,
            page_slots_xyz[2] * BRICK_PAYLOAD_DIM,
        ];
        let slots_per_page = page_slots_xyz[0] * page_slots_xyz[1] * page_slots_xyz[2];
        let bytes_per_page = u64::from(slots_per_page) * bytes_per_brick;
        let max_pages =
            ((budget_bytes / bytes_per_page.max(1)) as usize).clamp(1, MAX_SCALAR_PAGES);
        Self {
            intensity_type,
            texture_format,
            hardware_filterable,
            page_slots_xyz,
            page_texels_xyz,
            slots_per_page,
            max_pages,
            bytes_per_page,
        }
    }

    pub fn capacity(&self) -> usize {
        (self.slots_per_page as usize) * self.max_pages
    }

    pub fn slot_origin_texels(&self, local_slot: u32) -> [u32; 3] {
        let sx = self.page_slots_xyz[0];
        let sy = self.page_slots_xyz[1];
        let lx = local_slot % sx;
        let ly = (local_slot / sx) % sy;
        let lz = local_slot / (sx * sy);
        [
            lx * BRICK_PAYLOAD_DIM,
            ly * BRICK_PAYLOAD_DIM,
            lz * BRICK_PAYLOAD_DIM,
        ]
    }
}

fn pick_balanced_page_slots(target_slots: u64, max_axis: u32) -> [u32; 3] {
    let mut best = [1u32, 1, 1];
    let mut best_prod = 1u64;
    let hi = max_axis.clamp(1, 31);
    for z in 1..=hi {
        for y in z..=hi {
            if u64::from(y) * u64::from(z) > target_slots {
                break;
            }
            let x = (target_slots / (u64::from(y) * u64::from(z))).clamp(1, u64::from(hi)) as u32;
            let prod = u64::from(x) * u64::from(y) * u64::from(z);
            let spread_new = x.max(y).max(z) - x.min(y).min(z);
            let spread_best = best[0].max(best[1]).max(best[2]) - best[0].min(best[1]).min(best[2]);
            if prod > best_prod || (prod == best_prod && spread_new < spread_best) {
                best_prod = prod;
                best = [x, y, z];
            }
        }
    }
    best
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResidentSlot {
    pub page: u32,
    pub local_slot: u32,
    pub min_val: u16,
    pub max_val: u16,
    pub mask_slot: Option<u32>,
}

pub struct ScalarAtlas {
    layout: AtlasLayout,
    pages: Vec<(wgpu::Texture, wgpu::TextureView)>,
    dummy_view: wgpu::TextureView,
    mask_pool: MaskPool,
    free_slots: Vec<(u32, u32)>,
    resident: HashMap<BrickKey, (ResidentSlot, u64)>,
    lru: VecDeque<(BrickKey, u64)>,
    clock: u64,
    pinned: HashMap<BrickKey, u32>,
    generation: u64,
}

impl ScalarAtlas {
    pub fn new(
        gpu: &GpuContext,
        intensity_type: IntensityType,
        budget_bytes: u64,
    ) -> Result<Self, RenderError> {
        let layout = AtlasLayout::choose(
            intensity_type,
            budget_bytes,
            gpu.capabilities.max_texture_dimension_3d,
            gpu.capabilities.supports_r16_unorm,
        );
        let dummy_tex = gpu.try_allocate("scalar-atlas-dummy", || {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("scalar-atlas-dummy"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: layout.texture_format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        })?;
        let dummy_view = dummy_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mask_pool = MaskPool::new(gpu, layout.slots_per_page)?;
        Ok(Self {
            layout,
            pages: Vec::new(),
            dummy_view,
            mask_pool,
            free_slots: Vec::new(),
            resident: HashMap::new(),
            lru: VecDeque::new(),
            clock: 0,
            pinned: HashMap::new(),
            generation: 1,
        })
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn layout(&self) -> AtlasLayout {
        self.layout
    }

    pub fn resident_count(&self) -> usize {
        self.resident.len()
    }

    pub fn allocated_pages(&self) -> usize {
        self.pages.len()
    }

    pub fn allocated_bytes(&self) -> u64 {
        (self.pages.len() as u64) * self.layout.bytes_per_page + self.mask_pool.allocated_bytes()
    }

    pub fn mask_pool_buffer(&self) -> &wgpu::Buffer {
        self.mask_pool.buffer()
    }

    pub fn get(&self, key: BrickKey) -> Option<ResidentSlot> {
        self.resident.get(&key).map(|&(slot, _)| slot)
    }

    pub fn touch(&mut self, key: BrickKey) {
        if let Some((_, stamp)) = self.resident.get_mut(&key) {
            self.clock = self.clock.wrapping_add(1);
            *stamp = self.clock;
            self.lru.push_back((key, self.clock));
            self.maybe_compact_lru();
        }
    }

    pub fn set_pinned(&mut self, keys: impl IntoIterator<Item = BrickKey>) {
        self.pinned.clear();
        for k in keys {
            *self.pinned.entry(k).or_insert(0) += 1;
            if let Some((_, stamp)) = self.resident.get_mut(&k) {
                self.clock = self.clock.wrapping_add(1);
                *stamp = self.clock;
                self.lru.push_back((k, self.clock));
            }
        }
        self.maybe_compact_lru();
    }

    fn maybe_compact_lru(&mut self) {
        let limit = self.resident.len().max(256) * 4;
        if self.lru.len() <= limit {
            return;
        }
        let mut live: Vec<(u64, BrickKey)> = self
            .resident
            .iter()
            .map(|(&k, &(_, stamp))| (stamp, k))
            .collect();
        live.sort_unstable_by_key(|&(stamp, _)| stamp);
        self.lru.clear();
        for (stamp, k) in live {
            self.lru.push_back((k, stamp));
        }
    }

    pub fn page_view(&self, index: usize) -> &wgpu::TextureView {
        self.pages
            .get(index)
            .map(|(_, view)| view)
            .unwrap_or(&self.dummy_view)
    }

    pub fn upload_brick(
        &mut self,
        gpu: &GpuContext,
        key: BrickKey,
        raw_bytes: &[u8],
        valid_mask: Option<&[u32]>,
        min_val: u16,
        max_val: u16,
    ) -> Result<ResidentSlot, RenderError> {
        let expected = self.layout.intensity_type.payload_bytes();
        assert_eq!(raw_bytes.len(), expected);

        if let Some((existing, stamp)) = self.resident.get_mut(&key) {
            let slot = *existing;
            self.clock = self.clock.wrapping_add(1);
            *stamp = self.clock;
            self.lru.push_back((key, self.clock));
            self.maybe_compact_lru();
            return Ok(slot);
        }

        let mask_slot = if valid_mask.is_some() {
            let (has_cap, grew) = self.mask_pool.ensure_capacity_for_one(gpu)?;
            if grew {
                self.generation = self.generation.wrapping_add(1);
            }
            if !has_cap {
                self.evict_masked_brick(gpu)?;
            }
            Some(self.mask_pool.pop_slot().ok_or_else(|| {
                RenderError::OutOfMemory("scalar mask pool has no free slots".to_string())
            })?)
        } else {
            None
        };

        let (page, local_slot) = match self.acquire_slot(gpu) {
            Ok(pair) => pair,
            Err(err) => {
                if let Some(ms) = mask_slot {
                    self.mask_pool.push_slot(ms);
                }
                return Err(err);
            }
        };
        let origin = self.layout.slot_origin_texels(local_slot);
        let bpp = self.layout.intensity_type.bytes_per_voxel() as u32;
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.pages[page as usize].0,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: origin[0],
                    y: origin[1],
                    z: origin[2],
                },
                aspect: wgpu::TextureAspect::All,
            },
            raw_bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(BRICK_PAYLOAD_DIM * bpp),
                rows_per_image: Some(BRICK_PAYLOAD_DIM),
            },
            wgpu::Extent3d {
                width: BRICK_PAYLOAD_DIM,
                height: BRICK_PAYLOAD_DIM,
                depth_or_array_layers: BRICK_PAYLOAD_DIM,
            },
        );
        let global_slot = page * self.layout.slots_per_page + local_slot;
        if let (Some(ms), Some(words)) = (mask_slot, valid_mask) {
            self.mask_pool.write_slot(gpu, global_slot, ms, words);
        } else {
            self.mask_pool.clear_header_entry(gpu, global_slot);
        }
        let slot = ResidentSlot {
            page,
            local_slot,
            min_val,
            max_val,
            mask_slot,
        };
        self.clock = self.clock.wrapping_add(1);
        self.resident.insert(key, (slot, self.clock));
        self.lru.push_back((key, self.clock));
        self.maybe_compact_lru();
        Ok(slot)
    }

    pub fn clear(&mut self, gpu: &GpuContext) {
        self.resident.clear();
        self.lru.clear();
        self.clock = 0;
        self.pinned.clear();
        self.free_slots.clear();
        self.mask_pool.clear_all_headers(gpu);
        self.mask_pool.reset_free_slots();
        for page in (0..self.pages.len() as u32).rev() {
            for slot in (0..self.layout.slots_per_page).rev() {
                self.free_slots.push((page, slot));
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn release_evicted_mask(&mut self, gpu: &GpuContext, evicted: ResidentSlot) {
        if let Some(ms) = evicted.mask_slot {
            let global_slot = evicted.page * self.layout.slots_per_page + evicted.local_slot;
            self.mask_pool.clear_header_entry(gpu, global_slot);
            self.mask_pool.push_slot(ms);
        }
    }

    fn evict_masked_brick(&mut self, gpu: &GpuContext) -> Result<(), RenderError> {
        let mut deferred = Vec::new();
        let mut fallback: Option<(BrickKey, u64)> = None;
        while let Some((candidate, stamp)) = self.lru.pop_front() {
            let Some(&(slot, cur_stamp)) = self.resident.get(&candidate) else {
                continue;
            };
            if cur_stamp != stamp {
                continue;
            }
            if slot.mask_slot.is_none() {
                deferred.push((candidate, stamp));
                continue;
            }
            if self.pinned.contains_key(&candidate) {
                if fallback.is_none() {
                    fallback = Some((candidate, stamp));
                } else {
                    deferred.push((candidate, stamp));
                }
                continue;
            }
            if let Some((evicted, _)) = self.resident.remove(&candidate) {
                if let Some(fb) = fallback {
                    self.lru.push_back(fb);
                }
                for item in deferred {
                    self.lru.push_back(item);
                }
                self.release_evicted_mask(gpu, evicted);
                self.free_slots.push((evicted.page, evicted.local_slot));
                return Ok(());
            }
        }
        for item in deferred {
            self.lru.push_back(item);
        }
        if let Some((candidate, _)) = fallback
            && let Some((evicted, _)) = self.resident.remove(&candidate)
        {
            self.generation = self.generation.wrapping_add(1);
            self.release_evicted_mask(gpu, evicted);
            self.free_slots.push((evicted.page, evicted.local_slot));
            return Ok(());
        }
        Err(RenderError::OutOfMemory(
            "scalar mask pool has no evictable masked slots".to_string(),
        ))
    }

    pub fn resize_budget(
        &mut self,
        gpu: &GpuContext,
        new_budget_bytes: u64,
    ) -> Result<bool, RenderError> {
        let new_layout = AtlasLayout::choose(
            self.layout.intensity_type,
            new_budget_bytes,
            gpu.capabilities.max_texture_dimension_3d,
            gpu.capabilities.supports_r16_unorm,
        );
        if new_layout.page_slots_xyz == self.layout.page_slots_xyz
            && new_layout.max_pages >= self.pages.len()
        {
            self.layout = new_layout;
            return Ok(false);
        }
        let prev_gen = self.generation;
        let mut replacement = Self::new(gpu, self.layout.intensity_type, new_budget_bytes)?;
        replacement.generation = prev_gen.wrapping_add(1);
        *self = replacement;
        Ok(true)
    }

    fn acquire_slot(&mut self, gpu: &GpuContext) -> Result<(u32, u32), RenderError> {
        if let Some(slot) = self.free_slots.pop() {
            return Ok(slot);
        }
        if self.pages.len() < self.layout.max_pages {
            let page_idx = self.pages.len() as u32;
            let [w, h, d] = self.layout.page_texels_xyz;
            let alloc = gpu.try_allocate("scalar-atlas-page", || {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("scalar-atlas-page"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: d,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: self.layout.texture_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            });
            match alloc {
                Ok(tex) => {
                    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                    self.pages.push((tex, view));
                    self.generation = self.generation.wrapping_add(1);
                    for s in (1..self.layout.slots_per_page).rev() {
                        self.free_slots.push((page_idx, s));
                    }
                    return Ok((page_idx, 0));
                }
                Err(_) if !self.pages.is_empty() => {
                    self.layout.max_pages = self.pages.len();
                    self.generation = self.generation.wrapping_add(1);
                }
                Err(err) => return Err(err),
            }
        }
        let mut deferred = Vec::new();
        while let Some((candidate, stamp)) = self.lru.pop_front() {
            let Some(&(_, cur_stamp)) = self.resident.get(&candidate) else {
                continue;
            };
            if cur_stamp != stamp {
                continue;
            }
            if self.pinned.contains_key(&candidate) {
                deferred.push((candidate, stamp));
                continue;
            }
            if let Some((evicted, _)) = self.resident.remove(&candidate) {
                for item in deferred {
                    self.lru.push_back(item);
                }
                self.release_evicted_mask(gpu, evicted);
                return Ok((evicted.page, evicted.local_slot));
            }
        }
        let mut iter = deferred.into_iter();
        if let Some((candidate, _)) = iter.next() {
            for item in iter {
                self.lru.push_back(item);
            }
            if let Some((evicted, _)) = self.resident.remove(&candidate) {
                self.generation = self.generation.wrapping_add(1);
                self.release_evicted_mask(gpu, evicted);
                return Ok((evicted.page, evicted.local_slot));
            }
        }
        Err(RenderError::OutOfMemory(
            "scalar atlas has no evictable slots".to_string(),
        ))
    }
}

pub struct GpuPageTable {
    entries: Vec<PageTableEntry>,
    mask: u32,
    buffer: wgpu::Buffer,
    generation: u64,
    content_version: u64,
}

impl GpuPageTable {
    pub fn new(gpu: &GpuContext, initial_capacity: usize) -> Self {
        let cap = initial_capacity.max(256).next_power_of_two();
        let entries = vec![PageTableEntry::zeroed(); cap];
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("page-table-ssbo"),
            size: (cap * std::mem::size_of::<PageTableEntry>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            entries,
            mask: (cap as u32) - 1,
            buffer,
            generation: 1,
            content_version: 1,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn content_version(&self) -> u64 {
        self.content_version
    }

    pub fn mask(&self) -> u32 {
        self.mask
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn entries(&self) -> &[PageTableEntry] {
        &self.entries
    }

    pub fn rebuild(&mut self, gpu: &GpuContext, active: &[PageTableEntry]) {
        let needed = (active.len().saturating_mul(2).max(256)).next_power_of_two();
        if needed != self.entries.len() {
            self.entries = vec![PageTableEntry::zeroed(); needed];
            self.mask = (needed as u32) - 1;
            self.buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("page-table-ssbo"),
                size: (needed * std::mem::size_of::<PageTableEntry>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.generation = self.generation.wrapping_add(1);
        } else {
            self.entries.fill(PageTableEntry::zeroed());
        }

        let mask = self.mask;
        for &entry in active {
            if entry.flags == ENTRY_EMPTY {
                continue;
            }
            let mut idx = brick_hash(entry.bx, entry.by, entry.bz, entry.channel_lod) & mask;
            loop {
                let slot = &mut self.entries[idx as usize];
                if slot.flags == ENTRY_EMPTY {
                    *slot = entry;
                    break;
                }
                idx = (idx + 1) & mask;
            }
        }
        gpu.queue
            .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.entries));
        self.content_version = self.content_version.wrapping_add(1);
    }

    pub fn lookup_cpu(
        &self,
        bx: u32,
        by: u32,
        bz: u32,
        channel: u32,
        lod: u32,
    ) -> Option<PageTableEntry> {
        let cl = PageTableEntry::pack_channel_lod(channel, lod);
        let mask = self.mask;
        let mut idx = brick_hash(bx, by, bz, cl) & mask;
        for _ in 0..=mask {
            let e = self.entries[idx as usize];
            if e.flags == ENTRY_EMPTY {
                return None;
            }
            if e.bx == bx && e.by == by && e.bz == bz && e.channel_lod == cl {
                return Some(e);
            }
            idx = (idx + 1) & mask;
        }
        None
    }
}
