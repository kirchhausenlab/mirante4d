use crate::context::GpuContext;
use crate::page_table::{
    ENTRY_CONSTANT, ENTRY_EMPTY, ENTRY_RESIDENT, ENTRY_RESIDENT_MASKED, ENTRY_VOID, GpuPageTable,
};
use crate::params::MAX_VOLUME_CHANNELS;
use bytemuck::{Pod, Zeroable};

pub const MAX_DIRECT_DIR_ENTRIES: usize = 262_144;

type DirectDirKey = (
    u64,
    u32,
    [u32; 3],
    [u32; 3],
    usize,
    [u32; MAX_VOLUME_CHANNELS],
);

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct DirectDirEntry {
    pub flags_page_slot: u32,
    pub min_max: u32,
}

pub struct DirectBrickDir {
    buffer: wgpu::Buffer,
    capacity: usize,
    generation: u64,
    cached_key: DirectDirKey,
    pub origin_xyz: [u32; 3],
    pub grid_xyz: [u32; 3],
    pub channel_stride: u32,
    pub channel_count: u32,
    pub valid: bool,
}

impl DirectBrickDir {
    pub fn new(gpu: &GpuContext) -> Self {
        let cap = 256usize;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scalar-direct-dir-ssbo"),
            size: (cap * std::mem::size_of::<DirectDirEntry>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            capacity: cap,
            generation: 1,
            cached_key: (0, u32::MAX, [0; 3], [0; 3], 0, [0; MAX_VOLUME_CHANNELS]),
            origin_xyz: [0; 3],
            grid_xyz: [0; 3],
            channel_stride: 0,
            channel_count: 0,
            valid: false,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn sync(
        &mut self,
        gpu: &GpuContext,
        page_table: &GpuPageTable,
        lod: u32,
        origin_xyz: [u32; 3],
        grid_xyz: [u32; 3],
        visible_channels: &[u32],
    ) {
        let clamped_len = visible_channels.len().min(MAX_VOLUME_CHANNELS);
        let vis = &visible_channels[..clamped_len];
        let mut vis_arr = [0u32; MAX_VOLUME_CHANNELS];
        vis_arr[..clamped_len].copy_from_slice(vis);
        let key = (
            page_table.content_version(),
            lod,
            origin_xyz,
            grid_xyz,
            clamped_len,
            vis_arr,
        );
        if self.cached_key == key {
            return;
        }
        self.cached_key = key;
        let gx = grid_xyz[0] as usize;
        let gy = grid_xyz[1] as usize;
        let gz = grid_xyz[2] as usize;
        let stride = gx.saturating_mul(gy).saturating_mul(gz);
        let total = stride.saturating_mul(clamped_len);
        if total == 0 || total > MAX_DIRECT_DIR_ENTRIES {
            self.valid = false;
            self.origin_xyz = [0; 3];
            self.grid_xyz = [0; 3];
            self.channel_stride = 0;
            self.channel_count = 0;
            return;
        }
        if total > self.capacity {
            let new_cap = total.next_power_of_two();
            self.buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("scalar-direct-dir-ssbo"),
                size: (new_cap * std::mem::size_of::<DirectDirEntry>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.capacity = new_cap;
            self.generation = self.generation.wrapping_add(1);
        }
        let ox = origin_xyz[0] as usize;
        let oy = origin_xyz[1] as usize;
        let oz = origin_xyz[2] as usize;
        let mut table = vec![DirectDirEntry::zeroed(); total];
        for e in page_table.entries() {
            if e.flags == ENTRY_EMPTY || e.lod() != lod {
                continue;
            }
            let Some(slot) = vis.iter().position(|&ch| ch == e.channel()) else {
                continue;
            };
            let bx = e.bx as usize;
            let by = e.by as usize;
            let bz = e.bz as usize;
            if bx >= ox && by >= oy && bz >= oz && bx - ox < gx && by - oy < gy && bz - oz < gz {
                let rx = bx - ox;
                let ry = by - oy;
                let rz = bz - oz;
                let idx = slot * stride + (rz * gy + ry) * gx + rx;
                let packed_flags = match e.flags {
                    ENTRY_RESIDENT => (1u32 << 30) | (e.page_slot & 0x3FFF_FFFF),
                    ENTRY_CONSTANT => 2u32 << 30,
                    ENTRY_VOID => (2u32 << 30) | 1u32,
                    ENTRY_RESIDENT_MASKED => (3u32 << 30) | (e.page_slot & 0x3FFF_FFFF),
                    _ => 0u32,
                };
                table[idx] = DirectDirEntry {
                    flags_page_slot: packed_flags,
                    min_max: e.min_max,
                };
            }
        }
        gpu.queue
            .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&table));
        self.origin_xyz = origin_xyz;
        self.grid_xyz = grid_xyz;
        self.channel_stride = stride as u32;
        self.channel_count = clamped_len as u32;
        self.valid = true;
    }
}

pub struct DirectLabelDir {
    buffer: wgpu::Buffer,
    capacity: usize,
    generation: u64,
    cached_key: (u64, u32, u32, [u32; 3]),
    pub grid_xyz: [u32; 3],
    pub valid: bool,
}

impl DirectLabelDir {
    pub fn new(gpu: &GpuContext) -> Self {
        let cap = 256usize;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("label-direct-dir-ssbo"),
            size: (cap * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            capacity: cap,
            generation: 1,
            cached_key: (0, u32::MAX, 0, [0; 3]),
            grid_xyz: [0; 3],
            valid: false,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn sync(
        &mut self,
        gpu: &GpuContext,
        page_table: &GpuPageTable,
        channel: u32,
        lod: u32,
        grid_xyz: [u32; 3],
        enabled: bool,
    ) {
        if !enabled {
            self.valid = false;
            self.grid_xyz = [0; 3];
            return;
        }
        let key = (page_table.content_version(), channel, lod, grid_xyz);
        if self.cached_key == key && self.valid {
            return;
        }
        self.cached_key = key;
        let gx = grid_xyz[0] as usize;
        let gy = grid_xyz[1] as usize;
        let gz = grid_xyz[2] as usize;
        let total = gx.saturating_mul(gy).saturating_mul(gz);
        if total == 0 || total > MAX_DIRECT_DIR_ENTRIES {
            self.valid = false;
            self.grid_xyz = [0; 3];
            return;
        }
        if total > self.capacity {
            let new_cap = total.next_power_of_two();
            self.buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("label-direct-dir-ssbo"),
                size: (new_cap * std::mem::size_of::<u32>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.capacity = new_cap;
            self.generation = self.generation.wrapping_add(1);
        }
        let mut table = vec![0u32; total];
        for e in page_table.entries() {
            if e.flags != ENTRY_RESIDENT || e.lod() != lod || e.channel() != channel {
                continue;
            }
            let bx = e.bx as usize;
            let by = e.by as usize;
            let bz = e.bz as usize;
            if bx < gx && by < gy && bz < gz {
                table[(bz * gy + by) * gx + bx] = (1u32 << 30) | (e.page_slot & 0x3FFF_FFFF);
            }
        }
        gpu.queue
            .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&table));
        self.grid_xyz = grid_xyz;
        self.valid = true;
    }
}
