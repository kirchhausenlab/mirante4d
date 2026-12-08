use crate::context::{GpuContext, RenderError};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT_TARGET_ID: AtomicU64 = AtomicU64::new(1);

pub struct OffscreenTarget {
    id: u64,
    alive: Arc<AtomicBool>,
    width: u32,
    height: u32,
    color_texture: wgpu::Texture,
    color_view: wgpu::TextureView,
    volume_cache_texture: Option<wgpu::Texture>,
    volume_cache_view: Option<wgpu::TextureView>,
    geom_color_texture: Option<wgpu::Texture>,
    geom_color_view: Option<wgpu::TextureView>,
    geom_depth_texture: Option<wgpu::Texture>,
    geom_depth_view: Option<wgpu::TextureView>,
    with_geom_buffers: bool,
    with_hover_cache: bool,
}

impl OffscreenTarget {
    pub fn new(
        gpu: &GpuContext,
        width: u32,
        height: u32,
        with_geom_buffers: bool,
    ) -> Result<Self, RenderError> {
        Self::new_with_options(gpu, width, height, with_geom_buffers, with_geom_buffers)
    }

    pub fn new_with_options(
        gpu: &GpuContext,
        width: u32,
        height: u32,
        with_geom_buffers: bool,
        with_hover_cache: bool,
    ) -> Result<Self, RenderError> {
        let max_dim = gpu.capabilities.max_texture_dimension_2d.max(1);
        let w = width.clamp(1, max_dim);
        let h = height.clamp(1, max_dim);
        let color_texture = create_color_texture(gpu, w, h)?;
        let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (volume_cache_texture, volume_cache_view) = if with_geom_buffers && with_hover_cache {
            let vc = create_color_texture(gpu, w, h)?;
            let vcv = vc.create_view(&wgpu::TextureViewDescriptor::default());
            (Some(vc), Some(vcv))
        } else {
            (None, None)
        };
        let (geom_color_texture, geom_color_view, geom_depth_texture, geom_depth_view) =
            if with_geom_buffers {
                let gc = create_geom_color_texture(gpu, w, h)?;
                let gcv = gc.create_view(&wgpu::TextureViewDescriptor::default());
                let gd = create_geom_depth_texture(gpu, w, h)?;
                let gdv = gd.create_view(&wgpu::TextureViewDescriptor::default());
                (Some(gc), Some(gcv), Some(gd), Some(gdv))
            } else {
                (None, None, None, None)
            };
        Ok(Self {
            id: NEXT_TARGET_ID.fetch_add(1, Ordering::Relaxed),
            alive: Arc::new(AtomicBool::new(true)),
            width: w,
            height: h,
            color_texture,
            color_view,
            volume_cache_texture,
            volume_cache_view,
            geom_color_texture,
            geom_color_view,
            geom_depth_texture,
            geom_depth_view,
            with_geom_buffers,
            with_hover_cache,
        })
    }

    pub fn unique_id(&self) -> u64 {
        self.id
    }

    pub(crate) fn alive_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.alive)
    }

    pub fn ensure_size(
        &mut self,
        gpu: &GpuContext,
        width: u32,
        height: u32,
    ) -> Result<bool, RenderError> {
        let max_dim = gpu.capabilities.max_texture_dimension_2d.max(1);
        let w = width.clamp(1, max_dim);
        let h = height.clamp(1, max_dim);
        if self.width == w && self.height == h {
            return Ok(false);
        }
        *self = Self::new_with_options(gpu, w, h, self.with_geom_buffers, self.with_hover_cache)?;
        Ok(true)
    }

    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    pub fn color_texture(&self) -> &wgpu::Texture {
        &self.color_texture
    }

    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.color_view
    }

    pub fn volume_cache_texture(&self) -> Option<&wgpu::Texture> {
        self.volume_cache_texture.as_ref()
    }

    pub fn volume_cache_view(&self) -> Option<&wgpu::TextureView> {
        self.volume_cache_view.as_ref()
    }

    pub fn geom_color_view(&self) -> Option<&wgpu::TextureView> {
        self.geom_color_view.as_ref()
    }

    pub fn geom_depth_view(&self) -> Option<&wgpu::TextureView> {
        self.geom_depth_view.as_ref()
    }

    pub fn read_rgba8(&self, gpu: &GpuContext) -> Result<Vec<u8>, RenderError> {
        gpu.read_rgba8_texture(&self.color_texture, self.width, self.height)
    }

    pub fn export_png(&self, gpu: &GpuContext, path: &Path) -> Result<(), RenderError> {
        let pixels = self.read_rgba8(gpu)?;
        let file = File::create(path).map_err(|e| RenderError::Readback(e.to_string()))?;
        let writer = BufWriter::new(file);
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = encoder
            .write_header()
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        png_writer
            .write_image_data(&pixels)
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        Ok(())
    }

    pub fn geom_textures_alive(&self) -> bool {
        self.geom_color_texture.is_some() && self.geom_depth_texture.is_some()
    }
}

fn create_color_texture(
    gpu: &GpuContext,
    width: u32,
    height: u32,
) -> Result<wgpu::Texture, RenderError> {
    gpu.try_allocate("offscreen-color", || {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen-color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    })
}

fn create_geom_color_texture(
    gpu: &GpuContext,
    width: u32,
    height: u32,
) -> Result<wgpu::Texture, RenderError> {
    gpu.try_allocate("geom-linear-color", || {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("geom-linear-color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    })
}

impl Drop for OffscreenTarget {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

fn create_geom_depth_texture(
    gpu: &GpuContext,
    width: u32,
    height: u32,
) -> Result<wgpu::Texture, RenderError> {
    gpu.try_allocate("geom-depth", || {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("geom-depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    })
}
