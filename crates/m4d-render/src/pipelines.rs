use crate::atlas::MAX_SCALAR_PAGES;
use crate::context::GpuContext;
use crate::label_atlas::MAX_LABEL_PAGES;
use crate::shaders::{
    VolumePipelineKey, geom_line_shader_source, hover_sphere_shader_source,
    slice_plane_3d_shader_source, slice_shader_source, volume_shader_source,
};
use crate::tracks_gpu::{TrackSphereGpu, track_sphere_shader_source};
use crate::uniforms::LineVertex;

pub(crate) struct RendererPipelines {
    pub hardware_filterable: bool,
    pub atlas_bgl: wgpu::BindGroupLayout,
    pub label_bgl: wgpu::BindGroupLayout,
    pub slice_bgl: wgpu::BindGroupLayout,
    pub volume_bgl: wgpu::BindGroupLayout,
    pub geom_bgl: wgpu::BindGroupLayout,
    pub track_bgl: wgpu::BindGroupLayout,
    pub slice_plane_3d_bgl: wgpu::BindGroupLayout,
    pub hover_bgl: wgpu::BindGroupLayout,
    pub slice_pipeline: wgpu::RenderPipeline,
    pub geom_line_pipeline: wgpu::RenderPipeline,
    pub geom_tri_pipeline: wgpu::RenderPipeline,
    pub track_sphere_pipeline: wgpu::RenderPipeline,
    pub slice_plane_3d_pipeline: wgpu::RenderPipeline,
    pub hover_pipeline: wgpu::RenderPipeline,
}

impl RendererPipelines {
    pub fn new(gpu: &GpuContext, hardware_filterable: bool) -> Self {
        let tex_sample_type = if hardware_filterable {
            wgpu::TextureSampleType::Float { filterable: true }
        } else {
            wgpu::TextureSampleType::Uint
        };
        let frag_comp = wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE;
        let mut atlas_entries = vec![
            storage_ro_entry(0, frag_comp),
            storage_ro_entry(1, frag_comp),
            storage_ro_entry(2, frag_comp),
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: frag_comp,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: frag_comp,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                count: None,
            },
        ];
        for i in 0..MAX_SCALAR_PAGES {
            atlas_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 5 + i as u32,
                visibility: frag_comp,
                ty: wgpu::BindingType::Texture {
                    sample_type: tex_sample_type,
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
                count: None,
            });
        }
        atlas_entries.push(storage_ro_entry(5 + MAX_SCALAR_PAGES as u32, frag_comp));
        let atlas_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("atlas-bgl"),
                entries: &atlas_entries,
            });
        let mut label_entries = vec![
            storage_ro_entry(0, frag_comp),
            storage_ro_entry(1, frag_comp),
        ];
        for i in 0..MAX_LABEL_PAGES {
            label_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 2 + i as u32,
                visibility: frag_comp,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
                count: None,
            });
        }
        label_entries.push(uniform_entry(6, frag_comp));
        let label_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("label-bgl"),
                entries: &label_entries,
            });
        let slice_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("slice-bgl"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT)],
            });
        let volume_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("volume-bgl"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::COMPUTE),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    storage_ro_entry(3, wgpu::ShaderStages::COMPUTE),
                    storage_ro_entry(4, wgpu::ShaderStages::COMPUTE),
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        count: None,
                    },
                ],
            });
        let geom_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("geom-bgl"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX)],
            });
        let track_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("track-bgl"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
            });
        let slice_plane_3d_bgl =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("slice-plane-3d-bgl"),
                    entries: &[
                        uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
        let hover_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("hover-bgl"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
            });

        let slice_pipeline = create_fullscreen_pipeline(
            gpu,
            &[Some(&atlas_bgl), Some(&slice_bgl), Some(&label_bgl)],
            &slice_shader_source(hardware_filterable),
            "slice",
            None,
        );
        let hover_pipeline = create_fullscreen_pipeline(
            gpu,
            &[Some(&hover_bgl)],
            hover_sphere_shader_source(),
            "hover",
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );

        let geom_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("geom-shader"),
                source: wgpu::ShaderSource::Wgsl(geom_line_shader_source().into()),
            });
        let geom_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("geom-pipeline-layout"),
                bind_group_layouts: &[Some(&geom_bgl)],
                immediate_size: 0,
            });
        let line_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<LineVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x3,
                },
            ],
        };
        let geom_line_pipeline = create_geom_pipeline(
            gpu,
            &geom_layout,
            &geom_shader,
            &line_vertex_layout,
            wgpu::PrimitiveTopology::LineList,
            "geom-line-pipeline",
        );
        let geom_tri_pipeline = create_geom_pipeline(
            gpu,
            &geom_layout,
            &geom_shader,
            &line_vertex_layout,
            wgpu::PrimitiveTopology::TriangleList,
            "geom-tri-pipeline",
        );

        let track_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("track-sphere-shader"),
                source: wgpu::ShaderSource::Wgsl(track_sphere_shader_source().into()),
            });
        let track_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("track-sphere-layout"),
                bind_group_layouts: &[Some(&track_bgl)],
                immediate_size: 0,
            });
        let track_inst_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TrackSphereGpu>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        };
        let track_sphere_pipeline = create_geom_pipeline(
            gpu,
            &track_layout,
            &track_shader,
            &track_inst_layout,
            wgpu::PrimitiveTopology::TriangleList,
            "track-sphere-pipeline",
        );

        let sp3d_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("slice-plane-3d-shader"),
                source: wgpu::ShaderSource::Wgsl(slice_plane_3d_shader_source().into()),
            });
        let sp3d_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("slice-plane-3d-layout"),
                bind_group_layouts: &[Some(&slice_plane_3d_bgl)],
                immediate_size: 0,
            });
        let slice_plane_3d_pipeline =
            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("slice-plane-3d-pipeline"),
                    layout: Some(&sp3d_layout),
                    vertex: wgpu::VertexState {
                        module: &sp3d_shader,
                        entry_point: Some("vs_main"),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &sp3d_shader,
                        entry_point: Some("fs_main"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rgba16Float,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: Default::default(),
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                });

        Self {
            hardware_filterable,
            atlas_bgl,
            label_bgl,
            slice_bgl,
            volume_bgl,
            geom_bgl,
            track_bgl,
            slice_plane_3d_bgl,
            hover_bgl,
            slice_pipeline,
            geom_line_pipeline,
            geom_tri_pipeline,
            track_sphere_pipeline,
            slice_plane_3d_pipeline,
            hover_pipeline,
        }
    }

    pub fn build_volume_pipeline(
        &self,
        gpu: &GpuContext,
        key: VolumePipelineKey,
    ) -> wgpu::ComputePipeline {
        let name = key.label();
        let wgsl = volume_shader_source(self.hardware_filterable, key);
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(&format!("{name}-shader")),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(&format!("{name}-layout")),
                bind_group_layouts: &[
                    Some(&self.atlas_bgl),
                    Some(&self.volume_bgl),
                    Some(&self.label_bgl),
                ],
                immediate_size: 0,
            });
        gpu.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(&format!("{name}-pipeline")),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some("cs_main"),
                compilation_options: Default::default(),
                cache: None,
            })
    }
}

pub(crate) fn create_uniform_buf(gpu: &GpuContext, label: &str, size: usize) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn storage_ro_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn create_fullscreen_pipeline(
    gpu: &GpuContext,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    wgsl: &str,
    name: &str,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(&format!("{name}-shader")),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&format!("{name}-layout")),
            bind_group_layouts: layouts,
            immediate_size: 0,
        });
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&format!("{name}-pipeline")),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
}

fn create_geom_pipeline(
    gpu: &GpuContext,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vertex_layout: &wgpu::VertexBufferLayout<'_>,
    topology: wgpu::PrimitiveTopology,
    label: &str,
) -> wgpu::RenderPipeline {
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(vertex_layout.clone())],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
}
