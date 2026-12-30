pub mod keyboard;

pub use keyboard::{KeyboardLayout, VirtualKeyboard};

use crate::lan::protocol::{BTN_TRIGGER, ControllerSample};
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use glam::{Quat, Vec3};
use m4d_render::{GpuContext, RenderError, align_bytes_per_row, read_staging_buffer};
use m4d_video_enc::lossless::compress_zstd_mt;
use std::time::Instant;

pub const VR_MENU_WIDTH: u32 = 1024;
pub const VR_MENU_HEIGHT: u32 = 1280;
pub const VR_MENU_SIZE_M: [f32; 2] = [0.36, 0.45];

#[derive(Debug, Clone, Copy)]
pub struct MenuQuadPose {
    pub pos: Vec3,
    pub rot: Quat,
    pub size_m: [f32; 2],
}

#[derive(Debug, Clone, Copy)]
pub struct LaserHit {
    pub uv: [f32; 2],
    pub hit_world: Vec3,
    pub distance_m: f32,
}

pub fn compute_menu_quad_pose(left_hand: &ControllerSample, head_pos: Vec3) -> MenuQuadPose {
    let lp = left_hand.grip_position();
    let lr = left_hand.grip_rotation();
    let offset = lr * Vec3::new(0.0, 0.24, -0.08);
    let pos = lp + offset;
    let to_head = (head_pos - pos).normalize_or_zero();
    let forward = if to_head.length_squared() > 1e-6 {
        to_head
    } else {
        Vec3::Z
    };
    let right = Vec3::Y.cross(forward).normalize_or_zero();
    let right = if right.length_squared() > 1e-6 {
        right
    } else {
        Vec3::X
    };
    let up = forward.cross(right).normalize_or_zero();
    let rot = Quat::from_mat3(&glam::Mat3::from_cols(right, up, forward)).normalize();
    MenuQuadPose {
        pos,
        rot,
        size_m: VR_MENU_SIZE_M,
    }
}

pub fn intersect_laser_with_menu(
    ray_origin: Vec3,
    ray_dir: Vec3,
    quad: &MenuQuadPose,
) -> Option<LaserHit> {
    let dir = ray_dir.normalize_or_zero();
    if dir.length_squared() < 1e-6 {
        return None;
    }
    let normal = quad.rot * Vec3::Z;
    let denom = dir.dot(normal);
    if denom.abs() < 1e-5 {
        return None;
    }
    let t = (quad.pos - ray_origin).dot(normal) / denom;
    if !(0.02..=4.0).contains(&t) {
        return None;
    }
    let hit = ray_origin + dir * t;
    let local = quad.rot.inverse() * (hit - quad.pos);
    let half_w = quad.size_m[0] * 0.5;
    let half_h = quad.size_m[1] * 0.5;
    if local.x.abs() > half_w || local.y.abs() > half_h {
        return None;
    }
    let u = (local.x / quad.size_m[0]) + 0.5;
    let v = 0.5 - (local.y / quad.size_m[1]);
    Some(LaserHit {
        uv: [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)],
        hit_world: hit,
        distance_m: t,
    })
}

pub struct VrMenuSurface {
    ctx: egui::Context,
    renderer: egui_wgpu::Renderer,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    staging: wgpu::Buffer,
    bytes_per_row: u32,
    width: u32,
    height: u32,
    pixels_per_point: f32,
    keyboard: VirtualKeyboard,
    visible: bool,
    dirty: bool,
    prev_trigger_down: bool,
    wait_trigger_release: bool,
    last_pointer: Option<Pos2>,
    pending_reset_events: Vec<Event>,
    last_hash: u64,
    created_at: Instant,
}

impl VrMenuSurface {
    pub fn new(gpu: &GpuContext) -> Result<Self, RenderError> {
        Self::with_size(gpu, VR_MENU_WIDTH, VR_MENU_HEIGHT)
    }

    pub fn with_size(gpu: &GpuContext, width: u32, height: u32) -> Result<Self, RenderError> {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|s| {
            s.animation_time = 0.0;
        });
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let renderer =
            egui_wgpu::Renderer::new(&gpu.device, format, egui_wgpu::RendererOptions::default());
        let texture = gpu.try_allocate("vr-menu-tex", || {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("vr-menu-tex"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        })?;
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bytes_per_row = align_bytes_per_row(width * 4);
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vr-menu-staging"),
            size: u64::from(bytes_per_row) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            ctx,
            renderer,
            texture,
            view,
            staging,
            bytes_per_row,
            width,
            height,
            pixels_per_point: 2.0,
            keyboard: VirtualKeyboard::default(),
            visible: true,
            dirty: true,
            prev_trigger_down: false,
            wait_trigger_release: false,
            last_pointer: None,
            pending_reset_events: Vec::new(),
            last_hash: 0,
            created_at: Instant::now(),
        })
    }

    pub fn context(&self) -> &egui::Context {
        &self.ctx
    }

    pub fn keyboard(&self) -> &VirtualKeyboard {
        &self.keyboard
    }

    pub fn keyboard_mut(&mut self) -> &mut VirtualKeyboard {
        &mut self.keyboard
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn reset_input_state(&mut self) {
        let had_pointer = self.last_pointer.take().is_some();
        let had_trigger = self.prev_trigger_down;
        self.prev_trigger_down = false;
        self.wait_trigger_release = true;
        if had_pointer || had_trigger {
            self.pending_reset_events.push(Event::PointerGone);
        }
        if had_trigger {
            self.pending_reset_events.push(Event::WindowFocused(false));
            self.pending_reset_events.push(Event::WindowFocused(true));
        }
        self.keyboard.close();
        self.dirty = true;
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible != visible {
            self.visible = visible;
            self.reset_input_state();
        }
    }

    pub fn toggle_visible(&mut self) {
        self.visible = !self.visible;
        self.reset_input_state();
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn force_reupload(&mut self) {
        self.dirty = true;
        self.last_hash = 0;
    }

    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    fn run_ui_step<F>(
        &mut self,
        gpu: &GpuContext,
        laser_hit: Option<LaserHit>,
        right_hand: &ControllerSample,
        mut draw_ui: F,
    ) -> Option<(egui::FullOutput, Vec<egui::TextureId>, bool)>
    where
        F: FnMut(&mut egui::Ui),
    {
        let reset_events = std::mem::take(&mut self.pending_reset_events);
        let flushing_reset = !reset_events.is_empty();
        let mut events = reset_events;
        events.extend(self.keyboard.take_events(&self.ctx));
        let raw_trigger_down = right_hand.connected && right_hand.button(BTN_TRIGGER);
        if !raw_trigger_down {
            self.wait_trigger_release = false;
        }
        let trigger_down = raw_trigger_down && !self.wait_trigger_release;
        let logical_w = (self.width as f32) / self.pixels_per_point;
        let logical_h = (self.height as f32) / self.pixels_per_point;

        if flushing_reset {
            self.dirty = true;
        } else if let Some(hit) = laser_hit {
            let pos = Pos2::new(hit.uv[0] * logical_w, hit.uv[1] * logical_h);
            if self.last_pointer != Some(pos) {
                events.push(Event::PointerMoved(pos));
                self.last_pointer = Some(pos);
                self.dirty = true;
            }
            if trigger_down != self.prev_trigger_down {
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: trigger_down,
                    modifiers: Modifiers::NONE,
                });
                self.prev_trigger_down = trigger_down;
                self.dirty = true;
            }
            let sx = if right_hand.thumbstick[0].is_finite() && right_hand.thumbstick[0].abs() > 0.2
            {
                -right_hand.thumbstick[0] * 24.0
            } else {
                0.0
            };
            let sy = if right_hand.thumbstick[1].is_finite() && right_hand.thumbstick[1].abs() > 0.2
            {
                -right_hand.thumbstick[1] * 24.0
            } else {
                0.0
            };
            if sx != 0.0 || sy != 0.0 {
                events.push(Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(sx, sy),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                });
                self.dirty = true;
            }
        } else {
            if self.prev_trigger_down {
                if let Some(pos) = self.last_pointer {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    });
                }
                self.prev_trigger_down = false;
                self.dirty = true;
            }
            if self.last_pointer.take().is_some() {
                events.push(Event::PointerGone);
                self.dirty = true;
            }
        }

        if !events.is_empty() {
            self.dirty = true;
        }
        if !self.dirty {
            return None;
        }

        let raw_input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(logical_w, logical_h),
            )),
            time: Some(self.created_at.elapsed().as_secs_f64()),
            events,
            ..Default::default()
        };

        let kb = &mut self.keyboard;
        kb.begin_frame();
        let was_kb_visible = kb.is_visible();
        let mut full_output = self.ctx.run_ui(raw_input, |ui| {
            if kb.is_visible() {
                egui::Panel::bottom("vr-virtual-keyboard")
                    .default_size(232.0)
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        kb.show(ui);
                    });
            }
            let prev_surrender = if kb.suppress_surrender_this_frame() {
                let mut prev = egui::SurrenderFocusOn::Clicks;
                ui.ctx().options_mut(|o| {
                    prev = o.input_options.surrender_focus_on;
                    o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never;
                });
                Some(prev)
            } else {
                None
            };
            ui.scope_builder(
                egui::UiBuilder::new().scope_id(egui::Id::unique("vr-menu-body")),
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_ui(ui);
                    });
                },
            );
            if let Some(prev) = prev_surrender {
                ui.ctx().options_mut(|o| {
                    o.input_options.surrender_focus_on = prev;
                });
            }
        });
        self.keyboard.sync_with_context(&self.ctx);
        let kb_toggled = self.keyboard.is_visible() != was_kb_visible;
        self.ctx.all_styles_mut(|s| {
            s.animation_time = 0.0;
        });

        for (id, deltas) in full_output.textures_delta.set.drain() {
            for delta in &deltas {
                self.renderer
                    .update_texture(&gpu.device, &gpu.queue, id, delta);
            }
        }
        let free_ids: Vec<_> = full_output.textures_delta.free.drain().collect();
        Some((full_output, free_ids, kb_toggled))
    }

    pub fn step_input_only<F>(
        &mut self,
        gpu: &GpuContext,
        laser_hit: Option<LaserHit>,
        right_hand: &ControllerSample,
        draw_ui: F,
    ) where
        F: FnMut(&mut egui::Ui),
    {
        if let Some((_, free_ids, _)) = self.run_ui_step(gpu, laser_hit, right_hand, draw_ui) {
            for id in &free_ids {
                self.renderer.free_texture(id);
            }
            self.dirty = true;
        }
    }

    pub fn step_and_render<F>(
        &mut self,
        gpu: &GpuContext,
        laser_hit: Option<LaserHit>,
        right_hand: &ControllerSample,
        draw_ui: F,
    ) -> Result<Option<Vec<u8>>, RenderError>
    where
        F: FnMut(&mut egui::Ui),
    {
        let Some((full_output, free_ids, kb_toggled)) =
            self.run_ui_step(gpu, laser_hit, right_hand, draw_ui)
        else {
            return Ok(None);
        };

        let tris = self
            .ctx
            .tessellate(full_output.shapes, self.pixels_per_point);

        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.width, self.height],
            pixels_per_point: self.pixels_per_point,
        };

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vr-menu-enc"),
            });
        self.renderer
            .update_buffers(&gpu.device, &gpu.queue, &mut encoder, &tris, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vr-menu-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.08,
                            g: 0.09,
                            b: 0.12,
                            a: 0.96,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            self.renderer.render(&mut pass, &tris, &screen);
        }
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));

        for id in &free_ids {
            self.renderer.free_texture(id);
        }

        let raw = read_staging_buffer(
            gpu,
            &self.staging,
            (self.bytes_per_row as usize) * (self.height as usize),
        )?;
        let row_bytes = (self.width as usize) * 4;
        let bpr = self.bytes_per_row as usize;
        let mut rgba = vec![0u8; row_bytes * (self.height as usize)];
        for y in 0..(self.height as usize) {
            rgba[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&raw[y * bpr..y * bpr + row_bytes]);
        }
        self.dirty = kb_toggled;

        let hash = fnv1a_full(&rgba);
        if hash == self.last_hash {
            return Ok(None);
        }
        self.last_hash = hash;

        let compressed =
            compress_zstd_mt(&rgba, 1, 2).map_err(|e| RenderError::Readback(e.to_string()))?;
        Ok(Some(compressed))
    }
}

fn fnv1a_full(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let (chunks, rem) = bytes.as_chunks::<8>();
    for &chunk in chunks {
        let word = u64::from_le_bytes(chunk);
        h ^= word;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in rem {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}
