use crate::atlas::{MAX_SCALAR_PAGES, ScalarAtlas};
use crate::brick_dir::{DirectBrickDir, DirectLabelDir};
use crate::camera::{CameraView, SlicePlane};
use crate::context::{GpuContext, RenderError};
use crate::label_atlas::{LabelAtlas, MAX_LABEL_PAGES};
use crate::lut::build_builtin_lut_table;
use crate::page_table::{GpuPageTable, PageTableEntry};
use crate::params::{ChannelAppearance, ChannelGpu, Filtering, FoveationParams, HoverAid};
use crate::pipelines::{RendererPipelines, create_uniform_buf};
use crate::profiler::GpuPassTimer;
use crate::shaders::{VolumeModeFamily, VolumePipelineKey};
use crate::target::OffscreenTarget;
use crate::tracks_gpu::TrackSphereUniforms;
use crate::uniforms::{
    GeomUniforms, HoverUniforms, MAX_LOD_LEVELS, SliceUniformInput, SliceUniforms, VolumeUniforms,
};
use bytemuck::{Pod, Zeroable};
use m4d_format::{IntensityType, Manifest};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub struct SliceRenderArgs<'a> {
    pub manifest: &'a Manifest,
    pub plane: &'a SlicePlane,
    pub lod: u32,
    pub channel_count: u32,
    pub filtering: Filtering,
    pub bg_srgb: [f32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LabelUniforms {
    page_slots: [u32; 4],
    params: [u32; 4],
    opacity: [f32; 4],
}

#[derive(Default)]
pub(crate) struct DynamicBuffer {
    pub buf: Option<wgpu::Buffer>,
    capacity_bytes: u64,
}

impl DynamicBuffer {
    pub(crate) fn upload<T: Pod>(
        &mut self,
        gpu: &GpuContext,
        label: &str,
        data: &[T],
    ) -> Option<u64> {
        if data.is_empty() {
            return None;
        }
        let bytes = bytemuck::cast_slice(data);
        let needed = bytes.len() as u64;
        if needed > self.capacity_bytes {
            let cap = needed.max(256).next_power_of_two();
            self.buf = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.capacity_bytes = cap;
        }
        if let Some(ref buf) = self.buf {
            gpu.queue.write_buffer(buf, 0, bytes);
        }
        Some(needed)
    }
}

pub(crate) struct Sp3dSlot {
    pub buf: wgpu::Buffer,
    pub bg_key: u64,
    pub bg: Option<wgpu::BindGroup>,
}

pub(crate) struct VolumeBgEntry {
    pub key: (u64, u64, u64),
    pub alive: Arc<AtomicBool>,
    pub bg: wgpu::BindGroup,
}

pub(crate) struct RenderCache {
    atlas_key: (u64, u64, u64),
    pub atlas_bg: Option<wgpu::BindGroup>,
    label_key: u64,
    pub label_bg: Option<wgpu::BindGroup>,
    pub volume_bgs: Vec<VolumeBgEntry>,
    pub sp3d_slots: Vec<Sp3dSlot>,
    pub scalar_dir: DirectBrickDir,
    pub label_dir: DirectLabelDir,
    pub volume_pipelines: HashMap<VolumePipelineKey, wgpu::ComputePipeline>,
    pub line_vbuf: DynamicBuffer,
    pub tri_vbuf: DynamicBuffer,
    pub track_vbuf: DynamicBuffer,
}

impl RenderCache {
    fn new(gpu: &GpuContext) -> Self {
        Self {
            atlas_key: (0, 0, 0),
            atlas_bg: None,
            label_key: 0,
            label_bg: None,
            volume_bgs: Vec::with_capacity(8),
            sp3d_slots: Vec::with_capacity(4),
            scalar_dir: DirectBrickDir::new(gpu),
            label_dir: DirectLabelDir::new(gpu),
            volume_pipelines: HashMap::new(),
            line_vbuf: DynamicBuffer::default(),
            tri_vbuf: DynamicBuffer::default(),
            track_vbuf: DynamicBuffer::default(),
        }
    }
}

pub struct VolumeRenderer {
    pub(crate) atlas: ScalarAtlas,
    pub(crate) label_atlas: LabelAtlas,
    pub(crate) page_table: GpuPageTable,
    channel_buffer: wgpu::Buffer,
    channel_capacity: usize,
    channel_generation: u64,
    pub(crate) visible_channels: Vec<u32>,
    pub(crate) mode_family: VolumeModeFamily,
    lut_buffer: wgpu::Buffer,
    pub(crate) sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    pub(crate) pipelines: RendererPipelines,
    slice_uniform_buf: wgpu::Buffer,
    pub(crate) volume_uniform_buf: wgpu::Buffer,
    pub(crate) geom_uniform_buf: wgpu::Buffer,
    pub(crate) track_uniform_buf: wgpu::Buffer,
    pub(crate) hover_uniform_buf: wgpu::Buffer,
    label_uniform_buf: wgpu::Buffer,
    slice_bg: wgpu::BindGroup,
    pub(crate) geom_bg: wgpu::BindGroup,
    pub(crate) track_bg: wgpu::BindGroup,
    hover_bg: wgpu::BindGroup,
    pub(crate) cache: RefCell<RenderCache>,
}

impl VolumeRenderer {
    pub fn new(
        gpu: &GpuContext,
        intensity_type: IntensityType,
        atlas_budget_bytes: u64,
    ) -> Result<Self, RenderError> {
        let atlas = ScalarAtlas::new(gpu, intensity_type, atlas_budget_bytes)?;
        let label_budget = (atlas_budget_bytes / 4).clamp(64 * 1024 * 1024, 512 * 1024 * 1024);
        let label_atlas = LabelAtlas::new(gpu, label_budget)?;
        let hardware_filterable = atlas.layout().hardware_filterable;
        let page_table = GpuPageTable::new(gpu, 1024);

        let initial_channels = 16usize;
        let channel_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("channels-ssbo"),
            size: (initial_channels * std::mem::size_of::<ChannelGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let lut_table = build_builtin_lut_table();
        let lut_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("luts-ssbo"),
            size: std::mem::size_of_val(lut_table.as_slice()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&lut_buffer, 0, bytemuck::cast_slice(&lut_table));

        let sampler_linear = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas-linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let sampler_nearest = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas-nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let pipelines = RendererPipelines::new(gpu, hardware_filterable);
        let slice_uniform_buf =
            create_uniform_buf(gpu, "slice-u", std::mem::size_of::<SliceUniforms>());
        let volume_uniform_buf =
            create_uniform_buf(gpu, "volume-u", std::mem::size_of::<VolumeUniforms>());
        let geom_uniform_buf =
            create_uniform_buf(gpu, "geom-u", std::mem::size_of::<GeomUniforms>());
        let track_uniform_buf =
            create_uniform_buf(gpu, "track-u", std::mem::size_of::<TrackSphereUniforms>());
        let hover_uniform_buf =
            create_uniform_buf(gpu, "hover-u", std::mem::size_of::<HoverUniforms>());
        let label_uniform_buf =
            create_uniform_buf(gpu, "label-u", std::mem::size_of::<LabelUniforms>());

        let slice_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slice-bg"),
            layout: &pipelines.slice_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: slice_uniform_buf.as_entire_binding(),
            }],
        });
        let geom_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("geom-bg"),
            layout: &pipelines.geom_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: geom_uniform_buf.as_entire_binding(),
            }],
        });
        let track_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("track-bg"),
            layout: &pipelines.track_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: track_uniform_buf.as_entire_binding(),
            }],
        });
        let hover_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hover-bg"),
            layout: &pipelines.hover_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: hover_uniform_buf.as_entire_binding(),
            }],
        });

        Ok(Self {
            atlas,
            label_atlas,
            page_table,
            channel_buffer,
            channel_capacity: initial_channels,
            channel_generation: 1,
            visible_channels: Vec::new(),
            mode_family: VolumeModeFamily::General,
            lut_buffer,
            sampler_linear,
            sampler_nearest,
            pipelines,
            slice_uniform_buf,
            volume_uniform_buf,
            geom_uniform_buf,
            track_uniform_buf,
            hover_uniform_buf,
            label_uniform_buf,
            slice_bg,
            geom_bg,
            track_bg,
            hover_bg,
            cache: RefCell::new(RenderCache::new(gpu)),
        })
    }

    pub fn atlas(&self) -> &ScalarAtlas {
        &self.atlas
    }

    pub fn atlas_mut(&mut self) -> &mut ScalarAtlas {
        &mut self.atlas
    }

    pub fn label_atlas(&self) -> &LabelAtlas {
        &self.label_atlas
    }

    pub fn label_atlas_mut(&mut self) -> &mut LabelAtlas {
        &mut self.label_atlas
    }

    pub fn page_table(&self) -> &GpuPageTable {
        &self.page_table
    }

    pub fn gpu_allocated_bytes(&self) -> u64 {
        self.atlas.allocated_bytes() + self.label_atlas.allocated_bytes()
    }

    pub fn resize_atlas_budget(
        &mut self,
        gpu: &GpuContext,
        new_budget_bytes: u64,
    ) -> Result<bool, RenderError> {
        let rebuilt = self.atlas.resize_budget(gpu, new_budget_bytes)?;
        if rebuilt {
            self.page_table.rebuild(gpu, &[]);
            let cache = self.cache.get_mut();
            cache.atlas_bg = None;
            cache.atlas_key = (0, 0, 0);
            cache
                .volume_bgs
                .retain(|e| e.alive.load(std::sync::atomic::Ordering::Acquire));
        }
        Ok(rebuilt)
    }

    pub fn has_atlas_bind_group(&self) -> bool {
        self.cache.borrow().atlas_bg.is_some()
    }

    pub fn cached_bind_group_counts(&self) -> (usize, usize) {
        let cache = self.cache.borrow();
        let vol = cache.volume_bgs.len();
        let sp3d = cache.sp3d_slots.iter().filter(|s| s.bg.is_some()).count();
        (vol, sp3d)
    }

    pub fn update_page_table(&mut self, gpu: &GpuContext, entries: &[PageTableEntry]) {
        self.page_table.rebuild(gpu, entries);
    }

    pub fn update_channels(
        &mut self,
        gpu: &GpuContext,
        appearances: &[ChannelAppearance],
        intensity_type: IntensityType,
    ) {
        let max_val = f32::from(intensity_type.max_value());
        self.visible_channels.clear();
        let mut gpu_channels = Vec::new();
        for (i, a) in appearances.iter().enumerate() {
            if !a.visible {
                continue;
            }
            let slot = gpu_channels.len();
            let dir_slot = if slot < crate::params::MAX_VOLUME_CHANNELS {
                slot as u32
            } else {
                u32::MAX
            };
            self.visible_channels.push(i as u32);
            gpu_channels.push(ChannelGpu::from_appearance_with_slot(
                i as u32, dir_slot, a, max_val,
            ));
        }
        if gpu_channels.len() > self.channel_capacity {
            let new_cap = gpu_channels.len().next_power_of_two();
            self.channel_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("channels-ssbo"),
                size: (new_cap * std::mem::size_of::<ChannelGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.channel_capacity = new_cap;
            self.channel_generation = self.channel_generation.wrapping_add(1);
        }
        if gpu_channels.is_empty() {
            let zero = bytemuck::Zeroable::zeroed();
            gpu.queue.write_buffer(
                &self.channel_buffer,
                0,
                bytemuck::bytes_of::<ChannelGpu>(&zero),
            );
        } else {
            gpu.queue
                .write_buffer(&self.channel_buffer, 0, bytemuck::cast_slice(&gpu_channels));
        }
        self.mode_family = VolumeModeFamily::from_appearances(appearances);
    }

    pub fn render_slice(
        &self,
        gpu: &GpuContext,
        args: &SliceRenderArgs<'_>,
        target: &OffscreenTarget,
    ) {
        self.render_slice_profiled(gpu, args, target, None);
    }

    pub fn render_slice_profiled(
        &self,
        gpu: &GpuContext,
        args: &SliceRenderArgs<'_>,
        target: &OffscreenTarget,
        timer: Option<&mut GpuPassTimer>,
    ) {
        let layout = self.atlas.layout();
        let eff_slice_channels = self
            .visible_channels
            .partition_point(|&ci| ci < args.channel_count) as u32;
        let uniforms = SliceUniforms::build(&SliceUniformInput {
            manifest: args.manifest,
            plane: args.plane,
            lod: args.lod,
            channel_count: eff_slice_channels,
            page_mask: self.page_table.mask(),
            page_max_probes: self.page_table.max_probes(),
            filtering: args.filtering,
            page_slots: layout.page_slots_xyz,
            page_texels: layout.page_texels_xyz,
            bg_srgb: args.bg_srgb,
        });
        gpu.queue
            .write_buffer(&self.slice_uniform_buf, 0, bytemuck::bytes_of(&uniforms));
        let max_lod = args
            .manifest
            .levels
            .len()
            .min(MAX_LOD_LEVELS)
            .saturating_sub(1) as u32;
        let label_lod = self
            .label_atlas
            .label_lod_2d()
            .unwrap_or(args.lod)
            .min(max_lod);
        self.write_label_uniforms(gpu, label_lod);

        let mut cache = self.cache.borrow_mut();
        cache
            .volume_bgs
            .retain(|e| e.alive.load(std::sync::atomic::Ordering::Acquire));
        self.ensure_atlas_bg(gpu, &mut cache);
        self.ensure_label_bg(gpu, &mut cache);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("slice-encoder"),
            });
        {
            let ts = timer.and_then(|t| t.render_pass_writes("slice_2d"));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("slice-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.color_view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: ts,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipelines.slice_pipeline);
            pass.set_bind_group(0, cache.atlas_bg.as_ref().unwrap(), &[]);
            pass.set_bind_group(1, &self.slice_bg, &[]);
            pass.set_bind_group(2, cache.label_bg.as_ref().unwrap(), &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit(Some(encoder.finish()));
    }

    pub fn present_volume_hover_only(
        &self,
        gpu: &GpuContext,
        view: &CameraView,
        hover: Option<&HoverAid>,
        target: &OffscreenTarget,
    ) {
        let Some(vol_cache) = target.volume_cache_texture() else {
            return;
        };
        if let Some(h) = hover {
            let hu = HoverUniforms::build(view, h, FoveationParams::default());
            gpu.queue
                .write_buffer(&self.hover_uniform_buf, 0, bytemuck::bytes_of(&hu));
        }
        let sz = target.size();
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("volume-hover-composite-encoder"),
            });
        encoder.copy_texture_to_texture(
            vol_cache.as_image_copy(),
            target.color_texture().as_image_copy(),
            wgpu::Extent3d {
                width: sz[0],
                height: sz[1],
                depth_or_array_layers: 1,
            },
        );
        if hover.is_some() {
            self.encode_hover_pass(&mut encoder, target.color_view(), "volume-hover-only-pass");
        }
        gpu.queue.submit(Some(encoder.finish()));
    }

    pub(crate) fn encode_hover_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        label: &str,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipelines.hover_pipeline);
        pass.set_bind_group(0, &self.hover_bg, &[]);
        pass.draw(0..6, 0..1);
    }

    pub(crate) fn write_label_uniforms(&self, gpu: &GpuContext, label_lod: u32) {
        let ll = self.label_atlas.layout();
        let lu = LabelUniforms {
            page_slots: [
                ll.page_slots_xyz[0],
                ll.page_slots_xyz[1],
                ll.page_slots_xyz[2],
                self.label_atlas.page_table().max_probes().max(1),
            ],
            params: [
                u32::from(self.label_atlas.is_enabled()),
                self.label_atlas.active_channel(),
                self.label_atlas.page_table().mask(),
                label_lod,
            ],
            opacity: [self.label_atlas.active_opacity(), 0.0, 0.0, 0.0],
        };
        gpu.queue
            .write_buffer(&self.label_uniform_buf, 0, bytemuck::bytes_of(&lu));
    }

    pub(crate) fn ensure_atlas_bg(&self, gpu: &GpuContext, cache: &mut RenderCache) {
        let key = (
            self.atlas.generation(),
            self.page_table.generation(),
            self.channel_generation,
        );
        if cache.atlas_key == key && cache.atlas_bg.is_some() {
            return;
        }
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.page_table.buffer().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: self.channel_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: self.lut_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(&self.sampler_nearest),
            },
        ];
        for i in 0..MAX_SCALAR_PAGES {
            entries.push(wgpu::BindGroupEntry {
                binding: 5 + i as u32,
                resource: wgpu::BindingResource::TextureView(self.atlas.page_view(i)),
            });
        }
        entries.push(wgpu::BindGroupEntry {
            binding: 5 + MAX_SCALAR_PAGES as u32,
            resource: self.atlas.mask_pool_buffer().as_entire_binding(),
        });
        cache.atlas_bg = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atlas-bg"),
            layout: &self.pipelines.atlas_bgl,
            entries: &entries,
        }));
        cache.atlas_key = key;
    }

    pub(crate) fn ensure_label_bg(&self, gpu: &GpuContext, cache: &mut RenderCache) {
        let key = self.label_atlas.generation();
        if cache.label_key == key && cache.label_bg.is_some() {
            return;
        }
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.label_atlas.page_table().buffer().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: self.label_atlas.palette_buffer().as_entire_binding(),
            },
        ];
        for i in 0..MAX_LABEL_PAGES {
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + i as u32,
                resource: wgpu::BindingResource::TextureView(self.label_atlas.page_view(i)),
            });
        }
        entries.push(wgpu::BindGroupEntry {
            binding: 6,
            resource: self.label_uniform_buf.as_entire_binding(),
        });
        cache.label_bg = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("label-bg"),
            layout: &self.pipelines.label_bgl,
            entries: &entries,
        }));
        cache.label_key = key;
    }
}
