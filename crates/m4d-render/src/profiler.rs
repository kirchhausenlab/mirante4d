use crate::context::{GpuContext, RenderError};

pub struct GpuPassTimer {
    query_set: wgpu::QuerySet,
    resolve_buf: wgpu::Buffer,
    staging_buf: wgpu::Buffer,
    max_passes: u32,
    timestamp_period_ns: f64,
    passes: Vec<(&'static str, u32, u32)>,
}

impl GpuPassTimer {
    pub fn new(gpu: &GpuContext, max_passes: u32) -> Option<Self> {
        if !gpu.capabilities.supports_timestamp_query || max_passes == 0 {
            return None;
        }
        let count = max_passes * 2;
        let query_set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("gpu-pass-timer-qs"),
            ty: wgpu::QueryType::Timestamp,
            count,
        });
        let byte_size = u64::from(count) * 8;
        let resolve_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu-pass-timer-resolve"),
            size: byte_size,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu-pass-timer-staging"),
            size: byte_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Some(Self {
            query_set,
            resolve_buf,
            staging_buf,
            max_passes,
            timestamp_period_ns: f64::from(gpu.queue.get_timestamp_period()),
            passes: Vec::with_capacity(max_passes as usize),
        })
    }

    pub fn reset(&mut self) {
        self.passes.clear();
    }

    pub fn render_pass_writes(
        &mut self,
        label: &'static str,
    ) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let (begin, end) = self.alloc_pair(label)?;
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(begin),
            end_of_pass_write_index: Some(end),
        })
    }

    pub fn compute_pass_writes(
        &mut self,
        label: &'static str,
    ) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let (begin, end) = self.alloc_pair(label)?;
        Some(wgpu::ComputePassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(begin),
            end_of_pass_write_index: Some(end),
        })
    }

    pub fn resolve_and_read(
        &mut self,
        gpu: &GpuContext,
    ) -> Result<Vec<(&'static str, f64)>, RenderError> {
        let passes = std::mem::take(&mut self.passes);
        let pass_count = passes.len() as u32;
        if pass_count == 0 {
            return Ok(Vec::new());
        }
        let query_count = pass_count * 2;
        let byte_size = u64::from(query_count) * 8;
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gpu-pass-timer-resolve-enc"),
            });
        encoder.resolve_query_set(&self.query_set, 0..query_count, &self.resolve_buf, 0);
        encoder.copy_buffer_to_buffer(&self.resolve_buf, 0, &self.staging_buf, 0, byte_size);
        gpu.queue.submit(Some(encoder.finish()));

        let slice = self.staging_buf.slice(0..byte_size);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        if let Err(e) = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        }) {
            self.staging_buf.unmap();
            return Err(RenderError::Readback(e.to_string()));
        }
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.staging_buf.unmap();
                return Err(RenderError::Readback(e.to_string()));
            }
            Err(e) => {
                self.staging_buf.unmap();
                return Err(RenderError::Readback(e.to_string()));
            }
        }

        let mapped = match slice.get_mapped_range() {
            Ok(m) => m,
            Err(e) => {
                self.staging_buf.unmap();
                return Err(RenderError::Readback(e.to_string()));
            }
        };
        let timestamps: &[u64] = bytemuck::cast_slice(&mapped);
        let mut out = Vec::with_capacity(passes.len());
        for &(label, s, e) in &passes {
            let ticks = timestamps[e as usize].saturating_sub(timestamps[s as usize]);
            let ms = (ticks as f64) * self.timestamp_period_ns / 1_000_000.0;
            out.push((label, ms));
        }
        drop(mapped);
        self.staging_buf.unmap();
        Ok(out)
    }

    fn alloc_pair(&mut self, label: &'static str) -> Option<(u32, u32)> {
        let idx = self.passes.len() as u32;
        if idx >= self.max_passes {
            return None;
        }
        let begin = idx * 2;
        let end = begin + 1;
        self.passes.push((label, begin, end));
        Some((begin, end))
    }
}
