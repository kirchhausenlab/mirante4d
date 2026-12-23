use crate::context::GpuContext;
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;

pub const ENTRY_EMPTY: u32 = 0;
pub const ENTRY_RESIDENT: u32 = 1;
pub const ENTRY_CONSTANT: u32 = 2;
pub const ENTRY_RESIDENT_MASKED: u32 = 3;
pub const ENTRY_VOID: u32 = 4;

const MIN_TABLE_ENTRIES: usize = 256;
const TARGET_MAX_PROBES: u32 = 64;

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

fn max_table_entries(gpu: &GpuContext) -> usize {
    let raw_max = (gpu.capabilities.max_storage_buffer_binding_size
        / std::mem::size_of::<PageTableEntry>() as u64) as usize;
    if raw_max >= MIN_TABLE_ENTRIES {
        1usize << (usize::BITS - 1 - raw_max.leading_zeros())
    } else {
        MIN_TABLE_ENTRIES
    }
}

fn create_table_buffer(gpu: &GpuContext, cap: usize) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("page-table-ssbo"),
        size: (cap * std::mem::size_of::<PageTableEntry>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub struct GpuPageTable {
    entries: Vec<PageTableEntry>,
    mask: u32,
    max_probes: u32,
    buffer: wgpu::Buffer,
    buffer_capacity: usize,
    generation: u64,
    content_version: u64,
}

impl GpuPageTable {
    pub fn new(gpu: &GpuContext, initial_capacity: usize) -> Self {
        let max_entries = max_table_entries(gpu);
        let cap = initial_capacity
            .max(MIN_TABLE_ENTRIES)
            .checked_next_power_of_two()
            .unwrap_or(max_entries)
            .min(max_entries);
        let entries = vec![PageTableEntry::zeroed(); cap];
        let buffer = create_table_buffer(gpu, cap);
        Self {
            entries,
            mask: (cap as u32) - 1,
            max_probes: 1,
            buffer,
            buffer_capacity: cap,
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

    pub fn max_probes(&self) -> u32 {
        self.max_probes
    }

    pub fn capacity(&self) -> usize {
        self.entries.len()
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn entries(&self) -> &[PageTableEntry] {
        &self.entries
    }

    pub fn rebuild(&mut self, gpu: &GpuContext, active: &[PageTableEntry]) {
        let max_entries = max_table_entries(gpu);
        let mut unique = Vec::new();
        if !active.is_empty() {
            let mut seen: HashMap<(u32, u32, u32, u32), usize> =
                HashMap::with_capacity(active.len());
            unique.reserve(active.len());
            for &entry in active {
                if entry.flags == ENTRY_EMPTY {
                    continue;
                }
                let key = (entry.bx, entry.by, entry.bz, entry.channel_lod);
                if let Some(&idx) = seen.get(&key) {
                    unique[idx] = entry;
                } else {
                    seen.insert(key, unique.len());
                    unique.push(entry);
                }
            }
            unique.truncate(max_entries.saturating_sub(1));
        }

        let min_cap = unique
            .len()
            .saturating_mul(2)
            .max(MIN_TABLE_ENTRIES)
            .checked_next_power_of_two()
            .unwrap_or(max_entries)
            .min(max_entries);
        let max_collision_cap = unique
            .len()
            .saturating_mul(8)
            .max(MIN_TABLE_ENTRIES)
            .checked_next_power_of_two()
            .unwrap_or(max_entries)
            .min(max_entries);

        let mut cap = min_cap;
        let mut max_probes;
        let mut table;
        loop {
            table = vec![PageTableEntry::zeroed(); cap];
            let mask = (cap as u32) - 1;
            max_probes = 1u32;
            for &entry in &unique {
                let mut idx = brick_hash(entry.bx, entry.by, entry.bz, entry.channel_lod) & mask;
                let mut probes = 1u32;
                loop {
                    let slot = &mut table[idx as usize];
                    if slot.flags == ENTRY_EMPTY {
                        *slot = entry;
                        max_probes = max_probes.max(probes);
                        break;
                    }
                    idx = (idx + 1) & mask;
                    probes += 1;
                }
            }
            if max_probes <= TARGET_MAX_PROBES || cap >= max_collision_cap {
                break;
            }
            cap = cap.saturating_mul(2).min(max_collision_cap);
        }

        if cap != self.buffer_capacity {
            let Ok(new_buf) = gpu.try_allocate("page-table-ssbo", || create_table_buffer(gpu, cap))
            else {
                return;
            };
            self.buffer = new_buf;
            self.buffer_capacity = cap;
            self.generation = self.generation.wrapping_add(1);
        }
        self.entries = table;
        self.mask = (cap as u32) - 1;
        self.max_probes = max_probes;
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
        for _ in 0..self.max_probes {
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
