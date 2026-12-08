use crate::atlas::MAX_SCALAR_PAGES;
use crate::context::{GpuContext, RenderError};
use m4d_format::{BRICK_MASK_BYTES, BRICK_MASK_WORDS};

pub(crate) struct MaskPool {
    buffer: wgpu::Buffer,
    initialized: bool,
    header_words: u32,
    capacity_slots: u32,
    free_slots: Vec<u32>,
    allocated_bytes: u64,
}

impl MaskPool {
    pub(crate) fn new(gpu: &GpuContext, slots_per_page: u32) -> Result<Self, RenderError> {
        let buffer = gpu.try_allocate("scalar-mask-pool-dummy", || {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("scalar-mask-pool-dummy"),
                size: 4,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        })?;
        gpu.queue
            .write_buffer(&buffer, 0, bytemuck::bytes_of(&0u32));
        let header_words = (MAX_SCALAR_PAGES as u32).saturating_mul(slots_per_page);
        Ok(Self {
            buffer,
            initialized: false,
            header_words,
            capacity_slots: 0,
            free_slots: Vec::new(),
            allocated_bytes: 4,
        })
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub(crate) fn allocated_bytes(&self) -> u64 {
        if self.initialized {
            self.allocated_bytes
        } else {
            0
        }
    }

    pub(crate) fn ensure_capacity_for_one(
        &mut self,
        gpu: &GpuContext,
    ) -> Result<(bool, bool), RenderError> {
        if !self.free_slots.is_empty() {
            return Ok((true, false));
        }
        let header_bytes = u64::from(self.header_words) * 4;
        let max_binding = gpu.capabilities.max_storage_buffer_binding_size;
        let max_slots =
            (max_binding.saturating_sub(header_bytes) / (BRICK_MASK_BYTES as u64)) as u32;
        if max_slots == 0 || self.capacity_slots >= max_slots {
            return Ok((false, false));
        }
        let old_cap = self.capacity_slots;
        let new_cap = if !self.initialized {
            64u32.min(max_slots).max(1)
        } else {
            old_cap.saturating_mul(2).min(max_slots)
        };
        let new_bytes = header_bytes + u64::from(new_cap) * (BRICK_MASK_BYTES as u64);
        let new_buf = gpu.try_allocate("scalar-mask-pool", || {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("scalar-mask-pool"),
                size: new_bytes,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        })?;
        if self.initialized {
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("mask-pool-grow-copy"),
                });
            encoder.copy_buffer_to_buffer(&self.buffer, 0, &new_buf, 0, self.allocated_bytes);
            gpu.queue.submit(Some(encoder.finish()));
        } else {
            let zero_header = vec![0u32; self.header_words as usize];
            gpu.queue
                .write_buffer(&new_buf, 0, bytemuck::cast_slice(&zero_header));
        }
        for s in (old_cap..new_cap).rev() {
            self.free_slots.push(s);
        }
        self.buffer = new_buf;
        self.initialized = true;
        self.capacity_slots = new_cap;
        self.allocated_bytes = new_bytes;
        Ok((true, true))
    }

    pub(crate) fn pop_slot(&mut self) -> Option<u32> {
        self.free_slots.pop()
    }

    pub(crate) fn push_slot(&mut self, slot: u32) {
        self.free_slots.push(slot);
    }

    pub(crate) fn write_slot(
        &self,
        gpu: &GpuContext,
        global_scalar_slot: u32,
        mask_slot: u32,
        words: &[u32],
    ) {
        assert_eq!(words.len(), BRICK_MASK_WORDS);
        let base_word = self.header_words + mask_slot * (BRICK_MASK_WORDS as u32);
        gpu.queue.write_buffer(
            &self.buffer,
            u64::from(base_word) * 4,
            bytemuck::cast_slice(words),
        );
        gpu.queue.write_buffer(
            &self.buffer,
            u64::from(global_scalar_slot) * 4,
            bytemuck::bytes_of(&base_word),
        );
    }

    pub(crate) fn clear_header_entry(&self, gpu: &GpuContext, global_scalar_slot: u32) {
        if self.initialized {
            gpu.queue.write_buffer(
                &self.buffer,
                u64::from(global_scalar_slot) * 4,
                bytemuck::bytes_of(&0u32),
            );
        }
    }

    pub(crate) fn clear_all_headers(&self, gpu: &GpuContext) {
        if self.initialized {
            let zero_header = vec![0u32; self.header_words as usize];
            gpu.queue
                .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&zero_header));
        }
    }

    pub(crate) fn reset_free_slots(&mut self) {
        self.free_slots.clear();
        for s in (0..self.capacity_slots).rev() {
            self.free_slots.push(s);
        }
    }
}
