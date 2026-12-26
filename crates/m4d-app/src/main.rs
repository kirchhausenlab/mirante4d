#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos_open;

use m4d_app::AppUi;
use m4d_render::GpuContext;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId};

#[derive(Debug, Clone)]
pub(crate) enum UserEvent {
    Vr,
    Dialog,
    Background,
    #[cfg(target_os = "macos")]
    OpenPackage(PathBuf),
}

struct WindowState {
    window: Arc<Window>,
    gpu: GpuContext,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    app_ui: AppUi,
    minimized: bool,
}

impl WindowState {
    fn new(window: Arc<Window>, proxy: EventLoopProxy<UserEvent>) -> Result<Self, String> {
        let size = window.inner_size();
        let minimized = size.width == 0 || size.height == 0;
        let width = size.width.max(1);
        let height = size.height.max(1);
        let (gpu, surface) =
            GpuContext::new_for_surface(window.clone()).map_err(|e| e.to_string())?;
        eprintln!(
            "Mirante4D GPU: {} ({:?}, {:?})",
            gpu.capabilities.adapter_name, gpu.capabilities.backend, gpu.capabilities.device_type
        );
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| "no supported surface format".to_string())?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::default(),
            width,
            height,
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&gpu.device, &config);

        let egui_ctx = egui::Context::default();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.capabilities.max_texture_dimension_2d as usize),
        );
        let egui_renderer =
            egui_wgpu::Renderer::new(&gpu.device, format, egui_wgpu::RendererOptions::default());
        let dialog_proxy = proxy.clone();
        let bg_proxy = proxy.clone();
        let mut app_ui = AppUi::new_native(
            &gpu,
            Some(Arc::new(move || {
                let _ = dialog_proxy.send_event(UserEvent::Dialog);
            })),
        )?;
        app_ui.set_background_wakeup(Arc::new(move || {
            let _ = bg_proxy.send_event(UserEvent::Background);
        }));
        app_ui.set_vr_wakeup(Arc::new(move || {
            let _ = proxy.send_event(UserEvent::Vr);
        }));

        Ok(Self {
            window,
            gpu,
            surface,
            config,
            egui_ctx,
            egui_state,
            egui_renderer,
            app_ui,
            minimized,
        })
    }

    fn open_external_package(&mut self, path: PathBuf) {
        if self.app_ui.session().is_none()
            && self.app_ui.tab_count() == 1
            && !self.app_ui.active_tab_is_preprocessing()
            && !self.app_ui.active_tab_has_pending_warnings()
        {
            if let Err(err) = self.app_ui.open_package(&self.gpu, &path) {
                eprintln!("Failed to open {}: {err}", path.display());
                self.app_ui.set_status_error(err);
            }
        } else if self.app_ui.is_vr_active() {
            self.app_ui
                .set_status_error("Exit VR before opening another dataset".to_string());
        } else {
            self.app_ui.request_open_in_new_tab(&self.gpu, &path);
        }
        if !self.minimized {
            self.window.request_redraw();
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            self.minimized = true;
            return;
        }
        let was_minimized = self.minimized;
        self.minimized = false;
        if was_minimized || self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.gpu.device, &self.config);
            let sf = (self.window.scale_factor() as f32).max(0.25);
            self.app_ui.config.window_width = (width as f32 / sf).max(640.0);
            self.app_ui.config.window_height = (height as f32 / sf).max(480.0);
        }
    }

    fn render(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let raw_input = self.egui_state.take_egui_input(&self.window);
        let gpu = &self.gpu;
        let egui_renderer = &mut self.egui_renderer;
        let app_ui = &mut self.app_ui;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            app_ui.draw_ui(ui, gpu, Some(egui_renderer), now);
        });
        let egui_repaint_at = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .filter(|d| *d < Duration::from_secs(3600))
            .map(|d| now + d);
        self.egui_state
            .handle_platform_output(&self.window, full_output.platform_output);

        let tris = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        for (id, deltas) in full_output.textures_delta.set.drain() {
            for delta in &deltas {
                self.egui_renderer
                    .update_texture(&self.gpu.device, &self.gpu.queue, id, delta);
            }
        }
        let free_ids: Vec<_> = full_output.textures_delta.free.drain().collect();

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                for id in &free_ids {
                    self.egui_renderer.free_texture(id);
                }
                return egui_repaint_at;
            }
            _ => {
                for id in &free_ids {
                    self.egui_renderer.free_texture(id);
                }
                return egui_repaint_at;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });
        self.egui_renderer.update_buffers(
            &self.gpu.device,
            &self.gpu.queue,
            &mut encoder,
            &tris,
            &screen_descriptor,
        );
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.07,
                            g: 0.08,
                            b: 0.10,
                            a: 1.0,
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
            self.egui_renderer
                .render(&mut pass, &tris, &screen_descriptor);
        }
        self.gpu.queue.submit(Some(encoder.finish()));
        self.gpu.queue.present(frame);

        for id in &free_ids {
            self.egui_renderer.free_texture(id);
        }
        egui_repaint_at
    }
}

struct DesktopApp {
    pending_open_paths: Vec<PathBuf>,
    proxy: EventLoopProxy<UserEvent>,
    state: Option<WindowState>,
    next_redraw: Option<Instant>,
    egui_repaint_at: Option<Instant>,
}

impl ApplicationHandler<UserEvent> for DesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let cfg = m4d_app::AppConfig::load();
        let attrs = WindowAttributes::default()
            .with_title("Mirante4D")
            .with_inner_size(LogicalSize::new(
                f64::from(cfg.window_width.clamp(640.0, 3840.0)),
                f64::from(cfg.window_height.clamp(480.0, 2160.0)),
            ));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        match WindowState::new(window, self.proxy.clone()) {
            Ok(mut state) => {
                for path in std::mem::take(&mut self.pending_open_paths) {
                    state.open_external_package(path);
                }
                self.state = Some(state);
            }
            Err(err) => {
                eprintln!("Mirante4D initialization failed: {err}");
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            #[cfg(target_os = "macos")]
            UserEvent::OpenPackage(path) => {
                if let Some(state) = self.state.as_mut() {
                    state.open_external_package(path);
                } else {
                    self.pending_open_paths.push(path);
                }
            }
            UserEvent::Vr => {
                if let Some(state) = self.state.as_mut()
                    && state.app_ui.tick_vr(&state.gpu, Instant::now())
                    && !state.minimized
                {
                    state.window.request_redraw();
                }
            }
            UserEvent::Dialog | UserEvent::Background => {
                if let Some(state) = self.state.as_mut()
                    && !state.minimized
                {
                    state.window.request_redraw();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let response = state.egui_state.on_window_event(&state.window, &event);
        if response.repaint && !state.minimized {
            state.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => {
                state.app_ui.request_quit();
                if state.app_ui.quit_requested {
                    state.app_ui.close_all_tabs();
                    state.app_ui.config.save();
                    event_loop.exit();
                } else if !state.minimized {
                    state.window.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                state.resize(size.width, size.height);
                if !state.minimized {
                    state.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.next_redraw = None;
                if !state.minimized {
                    self.egui_repaint_at = state.render();
                }
                if state.app_ui.quit_requested {
                    state.app_ui.close_all_tabs();
                    state.app_ui.config.save();
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let now = Instant::now();
        if state.app_ui.is_vr_active() {
            let vr_changed = state.app_ui.tick_vr(&state.gpu, now);
            if !state.minimized && (vr_changed || state.app_ui.needs_repaint()) {
                state.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(8)));
            return;
        }
        if state.minimized {
            self.next_redraw = None;
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if let Some(deadline) = self.next_redraw
            && now >= deadline
        {
            self.next_redraw = None;
            state.window.request_redraw();
            return;
        }
        let egui_wait = self
            .egui_repaint_at
            .map(|at| at.saturating_duration_since(now));
        let wait = match (state.app_ui.next_repaint_wait(now), egui_wait) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(wait) = wait {
            if wait.is_zero() {
                self.next_redraw = None;
                self.egui_repaint_at = None;
                event_loop.set_control_flow(ControlFlow::Wait);
                state.window.request_redraw();
            } else {
                let target = self
                    .next_redraw
                    .map_or(now + wait, |existing| existing.min(now + wait));
                self.next_redraw = Some(target);
                event_loop.set_control_flow(ControlFlow::WaitUntil(target));
            }
        } else {
            self.next_redraw = None;
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn main() {
    for pkg_id in m4d_format::sweep_stale_temp_packages(None) {
        m4d_annotations::remove_orphan_sessions_for_package(None, pkg_id);
    }
    let pending_open_paths = m4d_app::initial_package_path_from_args(std::env::args_os())
        .into_iter()
        .collect();
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .expect("create event loop");
    let proxy = event_loop.create_proxy();
    #[cfg(target_os = "macos")]
    macos_open::install_open_url_handler(proxy.clone());
    let mut app = DesktopApp {
        pending_open_paths,
        proxy,
        state: None,
        next_redraw: None,
        egui_repaint_at: None,
    };
    event_loop.run_app(&mut app).expect("run event loop");
}
