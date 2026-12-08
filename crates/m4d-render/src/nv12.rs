use crate::context::{GpuContext, RenderError};
use crate::profiler::GpuPassTimer;
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

struct Nv12Dispatch<'a> {
    left_view: &'a wgpu::TextureView,
    right_view: &'a wgpu::TextureView,
    eye_width: u32,
    height: u32,
    total_width: u32,
    stereo_sbs: bool,
    dst_storage_buf: &'a wgpu::Buffer,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Nv12Params {
    eye_width: u32,
    height: u32,
    total_width: u32,
    stereo_sbs: u32,
}

const NV12_SHADER_WGSL: &str = r#"
struct Nv12Params {
    eye_width: u32,
    height: u32,
    total_width: u32,
    stereo_sbs: u32,
}

@group(0) @binding(0) var<uniform> params: Nv12Params;
@group(0) @binding(1) var left_tex: texture_2d<f32>;
@group(0) @binding(2) var right_tex: texture_2d<f32>;
@group(0) @binding(3) var<storage, read_write> nv12_out: array<u32>;

fn sample_rgb(x: u32, y: u32) -> vec3<f32> {
    if params.stereo_sbs != 0u && x >= params.eye_width {
        return textureLoad(right_tex, vec2<i32>(i32(x - params.eye_width), i32(y)), 0).rgb;
    }
    return textureLoad(left_tex, vec2<i32>(i32(x), i32(y)), 0).rgb;
}

fn rgb_to_y_u8(rgb: vec3<f32>) -> u32 {
    let y = 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
    return u32(clamp(round(y * 255.0), 0.0, 255.0));
}

fn rgb_to_cb_u8(rgb: vec3<f32>) -> u32 {
    let cb = -0.114572106 * rgb.r - 0.385427894 * rgb.g + 0.5 * rgb.b;
    return u32(clamp(round(cb * 255.0 + 128.0), 0.0, 255.0));
}

fn rgb_to_cr_u8(rgb: vec3<f32>) -> u32 {
    let cr = 0.5 * rgb.r - 0.454152908 * rgb.g - 0.045847092 * rgb.b;
    return u32(clamp(round(cr * 255.0 + 128.0), 0.0, 255.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let block_x = gid.x;
    let block_y = gid.y;
    let width_u32 = params.total_width / 4u;
    let half_h = params.height / 2u;
    if block_x >= width_u32 || block_y >= half_h {
        return;
    }

    let x0 = block_x * 4u;
    let y0 = block_y * 2u;
    let y1 = y0 + 1u;

    let c00 = sample_rgb(x0, y0);
    let c10 = sample_rgb(x0 + 1u, y0);
    let c20 = sample_rgb(x0 + 2u, y0);
    let c30 = sample_rgb(x0 + 3u, y0);

    let c01 = sample_rgb(x0, y1);
    let c11 = sample_rgb(x0 + 1u, y1);
    let c21 = sample_rgb(x0 + 2u, y1);
    let c31 = sample_rgb(x0 + 3u, y1);

    let y_row0 = rgb_to_y_u8(c00)
        | (rgb_to_y_u8(c10) << 8u)
        | (rgb_to_y_u8(c20) << 16u)
        | (rgb_to_y_u8(c30) << 24u);
    let y_row1 = rgb_to_y_u8(c01)
        | (rgb_to_y_u8(c11) << 8u)
        | (rgb_to_y_u8(c21) << 16u)
        | (rgb_to_y_u8(c31) << 24u);

    nv12_out[y0 * width_u32 + block_x] = y_row0;
    nv12_out[y1 * width_u32 + block_x] = y_row1;

    let avg_l = (c00 + c10 + c01 + c11) * 0.25;
    let avg_r = (c20 + c30 + c21 + c31) * 0.25;
    let uv_word = rgb_to_cb_u8(avg_l)
        | (rgb_to_cr_u8(avg_l) << 8u)
        | (rgb_to_cb_u8(avg_r) << 16u)
        | (rgb_to_cr_u8(avg_r) << 24u);

    let uv_base_u32 = params.height * width_u32;
    nv12_out[uv_base_u32 + block_y * width_u32 + block_x] = uv_word;
}
"#;

pub struct Nv12OutputBuffer {
    buf: wgpu::Buffer,
}

impl Nv12OutputBuffer {
    pub fn new(gpu: &GpuContext, total_width: u32, height: u32) -> Self {
        let byte_size = RgbaToNv12Pass::nv12_byte_size(total_width, height);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12-output-buf"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self { buf }
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buf
    }
}

pub struct RgbaToNv12Pass {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl RgbaToNv12Pass {
    pub fn new(gpu: &GpuContext) -> Self {
        let bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("rgba-to-nv12-bgl"),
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
                label: Some("rgba-to-nv12-shader"),
                source: wgpu::ShaderSource::Wgsl(NV12_SHADER_WGSL.into()),
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("rgba-to-nv12-layout"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("rgba-to-nv12-pipeline"),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some("cs_main"),
                compilation_options: Default::default(),
                cache: None,
            });
        Self { bgl, pipeline }
    }

    pub fn nv12_byte_size(total_width: u32, height: u32) -> u64 {
        u64::from(total_width) * u64::from(height) * 3 / 2
    }

    pub fn encode_single(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        size: [u32; 2],
        dst_storage_buf: &wgpu::Buffer,
    ) {
        assert!(size[0].is_multiple_of(16) && size[0] > 0);
        assert!(size[1].is_multiple_of(16) && size[1] > 0);
        self.encode_inner(
            gpu,
            encoder,
            &Nv12Dispatch {
                left_view: src_view,
                right_view: src_view,
                eye_width: size[0],
                height: size[1],
                total_width: size[0],
                stereo_sbs: false,
                dst_storage_buf,
            },
            None,
        );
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
        assert!(eye_size[0].is_multiple_of(16) && eye_size[0] > 0);
        assert!(eye_size[1].is_multiple_of(16) && eye_size[1] > 0);
        self.encode_inner(
            gpu,
            encoder,
            &Nv12Dispatch {
                left_view: eyes.0,
                right_view: eyes.1,
                eye_width: eye_size[0],
                height: eye_size[1],
                total_width: eye_size[0] * 2,
                stereo_sbs: true,
                dst_storage_buf,
            },
            timer,
        );
    }

    fn encode_inner(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        d: &Nv12Dispatch<'_>,
        timer: Option<&mut GpuPassTimer>,
    ) {
        let params = Nv12Params {
            eye_width: d.eye_width,
            height: d.height,
            total_width: d.total_width,
            stereo_sbs: u32::from(d.stereo_sbs),
        };
        let uniform_buf = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("rgba-to-nv12-u"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rgba-to-nv12-bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(d.left_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(d.right_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: d.dst_storage_buf.as_entire_binding(),
                },
            ],
        });
        let ts = timer.and_then(|t| t.compute_pass_writes("nv12_pack"));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("rgba-to-nv12-pass"),
            timestamp_writes: ts,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(d.total_width.div_ceil(32), d.height.div_ceil(16), 1);
    }

    pub fn submit_stereo_sbs(
        &self,
        gpu: &GpuContext,
        left_view: &wgpu::TextureView,
        right_view: &wgpu::TextureView,
        eye_size: [u32; 2],
        dst: &Nv12OutputBuffer,
    ) {
        self.submit_stereo_sbs_profiled(gpu, left_view, right_view, eye_size, dst, None);
    }

    pub fn submit_stereo_sbs_profiled(
        &self,
        gpu: &GpuContext,
        left_view: &wgpu::TextureView,
        right_view: &wgpu::TextureView,
        eye_size: [u32; 2],
        dst: &Nv12OutputBuffer,
        timer: Option<&mut GpuPassTimer>,
    ) {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nv12-submit-enc"),
            });
        self.encode_stereo_sbs_profiled(
            gpu,
            &mut encoder,
            (left_view, right_view),
            eye_size,
            dst.buffer(),
            timer,
        );
        gpu.queue.submit(Some(encoder.finish()));
    }

    pub fn convert_single_blocking(
        &self,
        gpu: &GpuContext,
        src_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, RenderError> {
        let byte_size = Self::nv12_byte_size(width, height);
        let storage_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12-storage"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12-staging"),
            size: byte_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nv12-single-enc"),
            });
        self.encode_single(gpu, &mut encoder, src_view, [width, height], &storage_buf);
        encoder.copy_buffer_to_buffer(&storage_buf, 0, &staging_buf, 0, byte_size);
        gpu.queue.submit(Some(encoder.finish()));
        read_staging_buffer(gpu, &staging_buf, byte_size as usize)
    }

    pub fn convert_stereo_sbs_blocking(
        &self,
        gpu: &GpuContext,
        left_view: &wgpu::TextureView,
        right_view: &wgpu::TextureView,
        eye_width: u32,
        eye_height: u32,
    ) -> Result<Vec<u8>, RenderError> {
        let byte_size = Self::nv12_byte_size(eye_width * 2, eye_height);
        let storage_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12-sbs-storage"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12-sbs-staging"),
            size: byte_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nv12-sbs-enc"),
            });
        self.encode_stereo_sbs(
            gpu,
            &mut encoder,
            left_view,
            right_view,
            [eye_width, eye_height],
            &storage_buf,
        );
        encoder.copy_buffer_to_buffer(&storage_buf, 0, &staging_buf, 0, byte_size);
        gpu.queue.submit(Some(encoder.finish()));
        read_staging_buffer(gpu, &staging_buf, byte_size as usize)
    }
}

pub fn read_staging_buffer(
    gpu: &GpuContext,
    staging_buf: &wgpu::Buffer,
    len: usize,
) -> Result<Vec<u8>, RenderError> {
    let slice = staging_buf.slice(..len as u64);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    if let Err(e) = gpu.device.poll(wgpu::PollType::wait_indefinitely()) {
        staging_buf.unmap();
        return Err(RenderError::Readback(e.to_string()));
    }
    match rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            staging_buf.unmap();
            return Err(RenderError::Readback(e.to_string()));
        }
        Err(e) => {
            staging_buf.unmap();
            return Err(RenderError::Readback(e.to_string()));
        }
    }
    let mapped = match slice.get_mapped_range() {
        Ok(m) => m,
        Err(e) => {
            staging_buf.unmap();
            return Err(RenderError::Readback(e.to_string()));
        }
    };
    let out = mapped.to_vec();
    drop(mapped);
    staging_buf.unmap();
    Ok(out)
}
