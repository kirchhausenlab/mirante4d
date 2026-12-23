use crate::context::{GpuContext, RenderError};
use crate::lut::srgb_to_linear;
use crate::page_table::{ENTRY_RESIDENT, GpuPageTable, PageTableEntry};
use bytemuck::{Pod, Zeroable};
use m4d_format::{BRICK_CORE_DIM, BrickKey};
use std::collections::{HashMap, VecDeque};

pub const MAX_LABEL_PAGES: usize = 4;
pub const LABEL_PALETTE_CAPACITY: usize = 65536;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct LabelPaletteGpu {
    pub rgba_linear: [f32; 4],
}

#[derive(Debug, Clone, Copy)]
pub struct LabelAtlasLayout {
    pub page_slots_xyz: [u32; 3],
    pub page_texels_xyz: [u32; 3],
    pub slots_per_page: u32,
    pub max_pages: usize,
    pub bytes_per_page: u64,
}

impl LabelAtlasLayout {
    pub fn choose(budget_bytes: u64, max_3d_dim: u32) -> Self {
        let max_axis_slots = (max_3d_dim / BRICK_CORE_DIM).max(1);
        let desired = if budget_bytes <= 256 * 1024 * 1024 {
            [4u32, 4, 4]
        } else if budget_bytes <= 512 * 1024 * 1024 {
            [8u32, 8, 4]
        } else {
            [16u32, 16, 4]
        };
        let page_slots_xyz = [
            desired[0].min(max_axis_slots),
            desired[1].min(max_axis_slots),
            desired[2].min(max_axis_slots),
        ];
        let page_texels_xyz = [
            page_slots_xyz[0] * BRICK_CORE_DIM,
            page_slots_xyz[1] * BRICK_CORE_DIM,
            page_slots_xyz[2] * BRICK_CORE_DIM,
        ];
        let slots_per_page = page_slots_xyz[0] * page_slots_xyz[1] * page_slots_xyz[2];
        let bytes_per_page = u64::from(page_texels_xyz[0])
            * u64::from(page_texels_xyz[1])
            * u64::from(page_texels_xyz[2])
            * 2;
        let max_pages = ((budget_bytes / bytes_per_page.max(1)) as usize).clamp(1, MAX_LABEL_PAGES);
        Self {
            page_slots_xyz,
            page_texels_xyz,
            slots_per_page,
            max_pages,
            bytes_per_page,
        }
    }

    pub fn slot_origin_texels(&self, local_slot: u32) -> [u32; 3] {
        let sx = self.page_slots_xyz[0];
        let sy = self.page_slots_xyz[1];
        let lx = local_slot % sx;
        let ly = (local_slot / sx) % sy;
        let lz = local_slot / (sx * sy);
        [
            lx * BRICK_CORE_DIM,
            ly * BRICK_CORE_DIM,
            lz * BRICK_CORE_DIM,
        ]
    }
}

pub struct LabelAtlas {
    layout: LabelAtlasLayout,
    pages: Vec<(wgpu::Texture, wgpu::TextureView)>,
    dummy_view: wgpu::TextureView,
    free_slots: Vec<(u32, u32)>,
    resident: HashMap<BrickKey, ((u32, u32), u64)>,
    lru: VecDeque<(BrickKey, u64)>,
    clock: u64,
    page_table: GpuPageTable,
    palette_buffer: wgpu::Buffer,
    active_channel: u32,
    active_opacity: f32,
    enabled: bool,
    label_lod_2d: Option<u32>,
    label_lod_3d: Option<u32>,
    generation: u64,
}

impl LabelAtlas {
    pub fn new(gpu: &GpuContext, budget_bytes: u64) -> Result<Self, RenderError> {
        let layout =
            LabelAtlasLayout::choose(budget_bytes, gpu.capabilities.max_texture_dimension_3d);
        let dummy_tex = gpu.try_allocate("label-atlas-dummy", || {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("label-atlas-dummy"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::R16Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        })?;
        let dummy_view = dummy_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let page_table = GpuPageTable::new(gpu, 256);
        let palette_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("label-palette-ssbo"),
            size: (LABEL_PALETTE_CAPACITY * std::mem::size_of::<LabelPaletteGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            layout,
            pages: Vec::new(),
            dummy_view,
            free_slots: Vec::new(),
            resident: HashMap::new(),
            lru: VecDeque::new(),
            clock: 0,
            page_table,
            palette_buffer,
            active_channel: 0,
            active_opacity: 0.55,
            enabled: false,
            label_lod_2d: None,
            label_lod_3d: None,
            generation: 1,
        })
    }

    pub fn generation(&self) -> u64 {
        self.generation ^ self.page_table.generation().rotate_left(17)
    }

    pub fn layout(&self) -> LabelAtlasLayout {
        self.layout
    }

    pub fn capacity(&self) -> usize {
        self.layout.slots_per_page as usize * self.layout.max_pages
    }

    pub fn allocated_bytes(&self) -> u64 {
        (self.pages.len() as u64) * self.layout.bytes_per_page
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn active_channel(&self) -> u32 {
        self.active_channel
    }

    pub fn active_opacity(&self) -> f32 {
        self.active_opacity
    }

    pub fn label_lod_2d(&self) -> Option<u32> {
        self.label_lod_2d
    }

    pub fn label_lod_3d(&self) -> Option<u32> {
        self.label_lod_3d
    }

    pub fn set_display_lods(&mut self, lod_2d: Option<u32>, lod_3d: Option<u32>) {
        self.label_lod_2d = lod_2d;
        self.label_lod_3d = lod_3d;
    }

    pub fn set_display(&mut self, enabled: bool, channel: u32, opacity: f32) {
        self.enabled = enabled;
        self.active_channel = channel;
        self.active_opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            0.55
        };
    }

    pub fn page_view(&self, index: usize) -> &wgpu::TextureView {
        self.pages
            .get(index)
            .map(|(_, v)| v)
            .unwrap_or(&self.dummy_view)
    }

    pub fn page_table(&self) -> &GpuPageTable {
        &self.page_table
    }

    pub fn palette_buffer(&self) -> &wgpu::Buffer {
        &self.palette_buffer
    }

    pub fn update_palette(&self, gpu: &GpuContext, entries: &[(u16, [f32; 3], bool)]) {
        let mut table = vec![LabelPaletteGpu::default(); LABEL_PALETTE_CAPACITY];
        for &(id, srgb, visible) in entries {
            if id == 0 || !visible {
                continue;
            }
            table[usize::from(id)] = LabelPaletteGpu {
                rgba_linear: [
                    srgb_to_linear(srgb[0]),
                    srgb_to_linear(srgb[1]),
                    srgb_to_linear(srgb[2]),
                    1.0,
                ],
            };
        }
        gpu.queue
            .write_buffer(&self.palette_buffer, 0, bytemuck::cast_slice(&table));
    }

    pub fn is_resident(&self, key: BrickKey) -> bool {
        self.resident.contains_key(&key)
    }

    pub fn upload_chunk(
        &mut self,
        gpu: &GpuContext,
        key: BrickKey,
        voxels_u16: &[u16],
    ) -> Result<(), RenderError> {
        let expected = (BRICK_CORE_DIM as usize).pow(3);
        assert_eq!(voxels_u16.len(), expected);
        let is_empty = voxels_u16.iter().all(|&v| v == 0);
        if is_empty {
            if let Some((slot, _)) = self.resident.remove(&key) {
                self.free_slots.push(slot);
            }
            return Ok(());
        }

        let (page, local_slot) =
            if let Some(&mut (slot, ref mut stamp)) = self.resident.get_mut(&key) {
                self.clock = self.clock.wrapping_add(1);
                *stamp = self.clock;
                self.lru.push_back((key, self.clock));
                self.maybe_compact_lru();
                slot
            } else {
                let slot = self.acquire_slot(gpu)?;
                self.clock = self.clock.wrapping_add(1);
                self.resident.insert(key, (slot, self.clock));
                self.lru.push_back((key, self.clock));
                self.maybe_compact_lru();
                slot
            };

        let origin = self.layout.slot_origin_texels(local_slot);
        let bytes: &[u8] = bytemuck::cast_slice(voxels_u16);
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
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(BRICK_CORE_DIM * 2),
                rows_per_image: Some(BRICK_CORE_DIM),
            },
            wgpu::Extent3d {
                width: BRICK_CORE_DIM,
                height: BRICK_CORE_DIM,
                depth_or_array_layers: BRICK_CORE_DIM,
            },
        );
        Ok(())
    }

    pub fn rebuild_page_table(&mut self, gpu: &GpuContext, t: u32, channel: u32) {
        let mut entries = Vec::new();
        for (&key, &((page, slot), _)) in &self.resident {
            if key.t == t && key.c == channel {
                entries.push(PageTableEntry {
                    bx: key.bx,
                    by: key.by,
                    bz: key.bz,
                    channel_lod: PageTableEntry::pack_channel_lod(key.c, key.lod),
                    page_slot: PageTableEntry::pack_page_slot(page, slot),
                    min_max: PageTableEntry::pack_min_max(1, u16::MAX),
                    flags: ENTRY_RESIDENT,
                    _pad: 0,
                });
            }
        }
        self.page_table.rebuild(gpu, &entries);
    }

    pub fn clear(&mut self, gpu: &GpuContext) {
        self.resident.clear();
        self.lru.clear();
        self.clock = 0;
        self.free_slots.clear();
        for p in 0..self.pages.len() {
            for s in (0..self.layout.slots_per_page).rev() {
                self.free_slots.push((p as u32, s));
            }
        }
        self.page_table.rebuild(gpu, &[]);
        self.generation = self.generation.wrapping_add(1);
    }

    fn maybe_compact_lru(&mut self) {
        let threshold = self.resident.len().saturating_mul(4).max(1024);
        if self.lru.len() <= threshold {
            return;
        }
        let resident = &self.resident;
        self.lru
            .retain(|(k, stamp)| resident.get(k).is_some_and(|&(_, cur)| cur == *stamp));
    }

    fn acquire_slot(&mut self, gpu: &GpuContext) -> Result<(u32, u32), RenderError> {
        if let Some(slot) = self.free_slots.pop() {
            return Ok(slot);
        }
        if self.pages.len() < self.layout.max_pages {
            let page_idx = self.pages.len() as u32;
            let alloc = gpu.try_allocate("label-atlas-page", || {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("label-atlas-page"),
                    size: wgpu::Extent3d {
                        width: self.layout.page_texels_xyz[0],
                        height: self.layout.page_texels_xyz[1],
                        depth_or_array_layers: self.layout.page_texels_xyz[2],
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: wgpu::TextureFormat::R16Uint,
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
        while let Some((evict, stamp)) = self.lru.pop_front() {
            let matches_current = self
                .resident
                .get(&evict)
                .is_some_and(|&(_, cur)| cur == stamp);
            if matches_current && let Some((slot, _)) = self.resident.remove(&evict) {
                return Ok(slot);
            }
        }
        Err(RenderError::OutOfMemory("label atlas exhausted".into()))
    }
}
