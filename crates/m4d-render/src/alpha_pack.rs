use crate::context::{GpuContext, RenderError};
use crate::nv12::read_staging_buffer;
use crate::profiler::GpuPassTimer;
use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct AlphaPackParams {
    eye_width: u32,
    height: u32,
    total_width: u32,
    stereo_sbs: u32,
}

const R8_ALPHA_PACK_WGSL: &str = r#"
struct AlphaPackParams {
    eye_width: u32,
    height: u32,
    total_width: u32,
    stereo_sbs: u32,
}

@group(0) @binding(0) var<uniform> params: AlphaPackParams;
@group(0) @binding(1) var left_tex: texture_2d<f32>;
@group(0) @binding(2) var right_tex: texture_2d<f32>;
@group(0) @binding(3) var<storage, read_write> alpha_out: array<u32>;

fn sample_a_u8(x: u32, y: u32) -> u32 {
    var a = 0.0;
    if params.stereo_sbs != 0u && x >= params.eye_width {
        a = textureLoad(right_tex, vec2<i32>(i32(x - params.eye_width), i32(y)), 0).a;
    } else {
        a = textureLoad(left_tex, vec2<i32>(i32(x), i32(y)), 0).a;
    }
    return u32(clamp(round(a * 255.0), 0.0, 255.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let word_x = gid.x;
    let y = gid.y;
    let width_u32 = params.total_width / 4u;
    if word_x >= width_u32 || y >= params.height {
        return;
    }
    let x0 = word_x * 4u;
    let packed = sample_a_u8(x0, y)
        | (sample_a_u8(x0 + 1u, y) << 8u)
        | (sample_a_u8(x0 + 2u, y) << 16u)
        | (sample_a_u8(x0 + 3u, y) << 24u);
    alpha_out[y * width_u32 + word_x] = packed;
}
"#;

pub struct R8AlphaPackPass {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    uniform_buf: wgpu::Buffer,
}

impl R8AlphaPackPass {
    pub fn new(gpu: &GpuContext) -> Self {
        let bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("r8-alpha-pack-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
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
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("r8-alpha-pack-shader"),
                source: wgpu::ShaderSource::Wgsl(R8_ALPHA_PACK_WGSL.into()),
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("r8-alpha-pack-layout"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("r8-alpha-pack-pipeline"),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some("cs_main"),
                compilation_options: Default::default(),
                cache: None,
            });
        let uniform_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("r8-alpha-pack-u"),
            size: std::mem::size_of::<AlphaPackParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            bgl,
            pipeline,
            uniform_buf,
        }
    }

    pub fn byte_size(total_width: u32, height: u32) -> u64 {
        u64::from(total_width) * u64::from(height)
    }

    pub fn encode_stereo_sbs(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        left_view: &wgpu::TextureView,
        right_view: &wgpu::TextureView,
        eye_size: [u32; 2],
        dst_storage_buf: &wgpu::Buffer,
    ) {
        self.encode_stereo_sbs_profiled(
            gpu,
            encoder,
            (left_view, right_view),
            eye_size,
            dst_storage_buf,
            None,
        );
    }

    pub fn encode_stereo_sbs_profiled(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        eyes: (&wgpu::TextureView, &wgpu::TextureView),
        eye_size: [u32; 2],
        dst_storage_buf: &wgpu::Buffer,
        timer: Option<&mut GpuPassTimer>,
    ) {
        assert!(eye_size[0].is_multiple_of(4) && eye_size[0] > 0 && eye_size[1] > 0);
        let total_w = eye_size[0] * 2;
        let params = AlphaPackParams {
            eye_width: eye_size[0],
            height: eye_size[1],
            total_width: total_w,
            stereo_sbs: 1,
        };
        gpu.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&params));
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("r8-alpha-pack-bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(eyes.0),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(eyes.1),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: dst_storage_buf.as_entire_binding(),
                },
            ],
        });
        let ts = timer.and_then(|t| t.compute_pass_writes("r8_alpha_pack"));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("r8-alpha-pack-pass"),
            timestamp_writes: ts,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((total_w / 4).div_ceil(8), eye_size[1].div_ceil(8), 1);
    }

    pub fn pack_stereo_sbs_blocking(
        &self,
        gpu: &GpuContext,
        left_view: &wgpu::TextureView,
        right_view: &wgpu::TextureView,
        eye_size: [u32; 2],
    ) -> Result<Vec<u8>, RenderError> {
        let byte_size = Self::byte_size(eye_size[0] * 2, eye_size[1]);
        let storage_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("r8-alpha-storage"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("r8-alpha-staging"),
            size: byte_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("r8-alpha-enc"),
            });
        self.encode_stereo_sbs(
            gpu,
            &mut encoder,
            left_view,
            right_view,
            eye_size,
            &storage_buf,
        );
        encoder.copy_buffer_to_buffer(&storage_buf, 0, &staging_buf, 0, byte_size);
        gpu.queue.submit(Some(encoder.finish()));
        read_staging_buffer(gpu, &staging_buf, byte_size as usize)
    }
}
