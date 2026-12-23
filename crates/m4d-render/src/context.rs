use m4d_format::telemetry::{GpuMemoryInfo, probe_gpu_memory};
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("no compatible GPU adapter found")]
    NoAdapter,
    #[error("GPU device creation failed: {0}")]
    DeviceCreation(String),
    #[error("GPU surface creation failed: {0}")]
    SurfaceCreation(String),
    #[error("GPU out of memory during {0}")]
    OutOfMemory(String),
    #[error("GPU readback failed: {0}")]
    Readback(String),
}

#[derive(Debug, Clone)]
pub struct GpuCapabilities {
    pub adapter_name: String,
    pub vendor_id: u32,
    pub backend: wgpu::Backend,
    pub device_type: wgpu::DeviceType,
    pub supports_r16_unorm: bool,
    pub supports_timestamp_query: bool,
    pub max_texture_dimension_2d: u32,
    pub max_texture_dimension_3d: u32,
    pub max_sampled_textures_per_shader_stage: u32,
    pub max_storage_buffer_binding_size: u64,
    pub default_atlas_budget_bytes: u64,
    pub detected_vram: Option<GpuMemoryInfo>,
}

pub struct GpuContext {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: Arc<wgpu::Device>,
    pub queue: Arc<wgpu::Queue>,
    pub capabilities: GpuCapabilities,
}

impl GpuContext {
    pub fn new_headless() -> Result<Self, RenderError> {
        let primary = create_instance(wgpu::Backends::PRIMARY);
        if let Ok(adapter) = request_best_adapter(&primary, wgpu::Backends::PRIMARY, None, true)
            && let Ok(ctx) = Self::from_adapter(primary, adapter)
        {
            return Ok(ctx);
        }
        let gl = create_instance(wgpu::Backends::GL);
        if let Ok(adapter) = request_best_adapter(&gl, wgpu::Backends::GL, None, true)
            && let Ok(ctx) = Self::from_adapter(gl, adapter)
        {
            return Ok(ctx);
        }
        let primary_fb = create_instance(wgpu::Backends::PRIMARY);
        if let Ok(adapter) = request_best_adapter(&primary_fb, wgpu::Backends::PRIMARY, None, false)
            && let Ok(ctx) = Self::from_adapter(primary_fb, adapter)
        {
            return Ok(ctx);
        }
        let gl_fb = create_instance(wgpu::Backends::GL);
        let adapter = request_best_adapter(&gl_fb, wgpu::Backends::GL, None, false)?;
        Self::from_adapter(gl_fb, adapter)
    }

    pub fn new_for_surface<'window, T>(
        target: T,
    ) -> Result<(Self, wgpu::Surface<'window>), RenderError>
    where
        T: Into<wgpu::SurfaceTarget<'window>>
            + wgpu::rwh::HasDisplayHandle
            + std::fmt::Debug
            + Send
            + Sync
            + Clone
            + 'static,
    {
        for require_hw in [true, false] {
            for backends in [wgpu::Backends::PRIMARY, wgpu::Backends::GL] {
                let mut desc =
                    wgpu::InstanceDescriptor::new_with_display_handle(Box::new(target.clone()));
                desc.backends = backends;
                let instance = wgpu::Instance::new(desc);
                if let Ok(surface) = instance.create_surface(target.clone())
                    && let Ok(adapter) =
                        request_best_adapter(&instance, backends, Some(&surface), require_hw)
                    && let Ok(ctx) = Self::from_adapter(instance, adapter)
                {
                    return Ok((ctx, surface));
                }
            }
        }
        Err(RenderError::SurfaceCreation(
            "unable to create a compatible GPU surface".to_string(),
        ))
    }

    pub fn from_adapter(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
    ) -> Result<Self, RenderError> {
        let info = adapter.get_info();
        let supported_features = adapter.features();
        let supports_r16_unorm =
            supported_features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
        let supports_timestamp_query = supported_features.contains(wgpu::Features::TIMESTAMP_QUERY);
        let mut required_features = wgpu::Features::empty();
        if supports_r16_unorm {
            required_features |= wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;
        }
        if supports_timestamp_query {
            required_features |= wgpu::Features::TIMESTAMP_QUERY;
        }
        let adapter_limits = adapter.limits();
        if adapter_limits.max_storage_buffers_per_shader_stage < 8 {
            return Err(RenderError::DeviceCreation(format!(
                "adapter '{}' supports only {} storage buffers per shader stage (need at least 8)",
                info.name, adapter_limits.max_storage_buffers_per_shader_stage
            )));
        }
        if adapter_limits.max_sampled_textures_per_shader_stage < 14 {
            return Err(RenderError::DeviceCreation(format!(
                "adapter '{}' supports only {} sampled textures per shader stage (need at least 14)",
                info.name, adapter_limits.max_sampled_textures_per_shader_stage
            )));
        }
        let limits = wgpu::Limits {
            max_texture_dimension_2d: adapter_limits.max_texture_dimension_2d.min(16384),
            max_texture_dimension_3d: adapter_limits.max_texture_dimension_3d.min(2048),
            max_sampled_textures_per_shader_stage: adapter_limits
                .max_sampled_textures_per_shader_stage
                .min(64),
            max_storage_buffers_per_shader_stage: adapter_limits
                .max_storage_buffers_per_shader_stage
                .min(16),
            max_storage_buffer_binding_size: adapter_limits
                .max_storage_buffer_binding_size
                .min(256 * 1024 * 1024),
            ..wgpu::Limits::downlevel_defaults().using_resolution(adapter_limits)
        };

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("mirante4d-device"),
            required_features,
            required_limits: limits.clone(),
            ..Default::default()
        }))
        .map_err(|e| RenderError::DeviceCreation(e.to_string()))?;

        let mem = m4d_format::os::system_memory();
        let detected_vram = if info.device_type == wgpu::DeviceType::Cpu {
            None
        } else {
            probe_gpu_memory(&info.name, info.vendor)
        };
        let default_atlas_budget_bytes = match info.device_type {
            wgpu::DeviceType::IntegratedGpu => {
                (mem.total_bytes / 4).clamp(512 * 1024 * 1024, 4 * 1024 * 1024 * 1024)
            }
            wgpu::DeviceType::DiscreteGpu => detected_vram
                .map(|v| (v.total_bytes / 2).clamp(256 * 1024 * 1024, 8 * 1024 * 1024 * 1024))
                .unwrap_or(2 * 1024 * 1024 * 1024),
            _ => 512 * 1024 * 1024,
        };

        let capabilities = GpuCapabilities {
            adapter_name: info.name,
            vendor_id: info.vendor,
            backend: info.backend,
            device_type: info.device_type,
            supports_r16_unorm,
            supports_timestamp_query,
            max_texture_dimension_2d: limits.max_texture_dimension_2d,
            max_texture_dimension_3d: limits.max_texture_dimension_3d,
            max_sampled_textures_per_shader_stage: limits.max_sampled_textures_per_shader_stage,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            default_atlas_budget_bytes,
            detected_vram,
        };

        Ok(Self {
            instance,
            adapter,
            device: Arc::new(device),
            queue: Arc::new(queue),
            capabilities,
        })
    }

    pub fn try_allocate<T>(&self, label: &str, f: impl FnOnce() -> T) -> Result<T, RenderError> {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let value = f();
        if let Some(err) = pollster::block_on(scope.pop()) {
            return Err(RenderError::OutOfMemory(format!("{label}: {err}")));
        }
        Ok(value)
    }

    pub fn read_rgba8_texture(
        &self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::Readback(
                "cannot readback zero-sized texture".to_string(),
            ));
        }
        if width > texture.width() || height > texture.height() {
            return Err(RenderError::Readback(format!(
                "readback dimensions {}x{} exceed texture {}x{}",
                width,
                height,
                texture.width(),
                texture.height()
            )));
        }
        let unpadded_bytes_per_row = width
            .checked_mul(4)
            .ok_or_else(|| RenderError::Readback("readback row stride overflow".to_string()))?;
        let padded_bytes_per_row = align_bytes_per_row(unpadded_bytes_per_row);
        let buffer_size = u64::from(padded_bytes_per_row) * u64::from(height);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback-staging"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback-encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        self.map_staging_and_read(&staging, 0..buffer_size, false, |mapped| {
            let mut pixels = Vec::with_capacity((unpadded_bytes_per_row * height) as usize);
            for row in 0..height as usize {
                let start = row * padded_bytes_per_row as usize;
                let end = start + unpadded_bytes_per_row as usize;
                pixels.extend_from_slice(&mapped[start..end]);
            }
            pixels
        })
    }

    pub(crate) fn map_staging_and_read<T>(
        &self,
        staging: &wgpu::Buffer,
        range: std::ops::Range<u64>,
        reused: bool,
        read: impl FnOnce(&[u8]) -> T,
    ) -> Result<T, RenderError> {
        if range.start > range.end || range.end > staging.size() {
            return Err(RenderError::Readback(format!(
                "readback range {}..{} exceeds buffer size {}",
                range.start,
                range.end,
                staging.size()
            )));
        }
        if !range.start.is_multiple_of(wgpu::MAP_ALIGNMENT)
            || !(range.end - range.start).is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        {
            return Err(RenderError::Readback(format!(
                "readback range {}..{} is not aligned",
                range.start, range.end
            )));
        }
        let slice = staging.slice(range);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        if let Err(e) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            if reused {
                match rx.try_recv() {
                    Err(std::sync::mpsc::TryRecvError::Empty) | Ok(Ok(())) => staging.unmap(),
                    Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                }
            }
            return Err(RenderError::Readback(e.to_string()));
        }
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(RenderError::Readback(e.to_string())),
            Err(e) => return Err(RenderError::Readback(e.to_string())),
        }

        let mapped = match slice.get_mapped_range() {
            Ok(m) => m,
            Err(e) => {
                staging.unmap();
                return Err(RenderError::Readback(e.to_string()));
            }
        };
        let out = read(&mapped);
        drop(mapped);
        staging.unmap();
        Ok(out)
    }

    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
    }

    pub fn allocator_used_bytes(&self) -> Option<u64> {
        self.device
            .generate_allocator_report()
            .map(|r| r.total_allocated_bytes)
    }
}

pub fn align_bytes_per_row(bytes_per_row: u32) -> u32 {
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    bytes_per_row.div_ceil(align) * align
}

fn create_instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    wgpu::Instance::new(desc)
}

fn adapter_rank(device_type: wgpu::DeviceType) -> u8 {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => 4,
        wgpu::DeviceType::IntegratedGpu => 3,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 1,
        wgpu::DeviceType::Cpu => 0,
    }
}

fn request_best_adapter(
    instance: &wgpu::Instance,
    backends: wgpu::Backends,
    compatible_surface: Option<&wgpu::Surface<'_>>,
    require_hardware: bool,
) -> Result<wgpu::Adapter, RenderError> {
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    let mut best: Option<(u8, wgpu::Adapter)> = None;
    for adapter in adapters {
        let info = adapter.get_info();
        if require_hardware && info.device_type == wgpu::DeviceType::Cpu {
            continue;
        }
        if let Some(surface) = compatible_surface
            && !adapter.is_surface_supported(surface)
        {
            continue;
        }
        let lim = adapter.limits();
        if lim.max_storage_buffers_per_shader_stage < 8
            || lim.max_sampled_textures_per_shader_stage < 14
        {
            continue;
        }
        let rank = adapter_rank(info.device_type);
        if best.as_ref().is_none_or(|(best_r, _)| rank > *best_r) {
            best = Some((rank, adapter));
        }
    }
    if let Some((_, adapter)) = best {
        return Ok(adapter);
    }
    if require_hardware {
        return Err(RenderError::NoAdapter);
    }
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .map_err(|_| RenderError::NoAdapter)
}
