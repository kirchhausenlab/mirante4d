use crate::common::{ScriptedDialogProvider, shared_gpu};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape};
use m4d_app::{AppConfig, AppUi};
use m4d_render::{GpuContext, OffscreenTarget};
use m4d_viewer::PanelKind;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

const MAX_CONCURRENT_E2E_THREADS: usize = 8;

struct E2eConcurrencyGate {
    active: Mutex<HashMap<ThreadId, usize>>,
    cvar: Condvar,
}

struct E2eConcurrencyPermit {
    owner: ThreadId,
}

fn e2e_gate() -> &'static E2eConcurrencyGate {
    static GATE: OnceLock<E2eConcurrencyGate> = OnceLock::new();
    GATE.get_or_init(|| E2eConcurrencyGate {
        active: Mutex::new(HashMap::new()),
        cvar: Condvar::new(),
    })
}

impl E2eConcurrencyPermit {
    fn acquire() -> Self {
        let owner = std::thread::current().id();
        let gate = e2e_gate();
        let mut active = gate.active.lock().unwrap_or_else(|e| e.into_inner());
        while !active.contains_key(&owner) && active.len() >= MAX_CONCURRENT_E2E_THREADS {
            active = gate.cvar.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active.entry(owner).or_insert(0) += 1;
        Self { owner }
    }
}

impl Drop for E2eConcurrencyPermit {
    fn drop(&mut self) {
        let gate = e2e_gate();
        let mut active = gate.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = active.get_mut(&self.owner) {
            *count -= 1;
            if *count == 0 {
                active.remove(&self.owner);
                gate.cvar.notify_one();
            }
        }
    }
}

#[derive(Debug)]
struct DroppedPath(PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

pub struct E2eApp {
    pub gpu: &'static GpuContext,
    pub app: AppUi,
    pub dialogs: ScriptedDialogProvider,
    _config_dir: tempfile::TempDir,
    ctx: egui::Context,
    egui_renderer: egui_wgpu::Renderer,
    target: OffscreenTarget,
    _permit: E2eConcurrencyPermit,
    pub width: u32,
    pub height: u32,
    pub pixels_per_point: f32,
    pub clock: Instant,
    last_step_clock: Instant,
    egui_time: f64,
    pub last_texts: Vec<(String, Rect)>,
    pub last_clipped_texts: Vec<(String, Rect, Rect)>,
    pub last_accessible: Vec<(String, Rect)>,
    pub last_accessible_nodes: Vec<(egui::Role, Option<String>, Option<String>, Rect)>,
    pub last_cursor_icon: egui::CursorIcon,
    last_pointer: Option<Pos2>,
}

impl E2eApp {
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_config(width, height, AppConfig::default())
    }

    pub fn with_config(width: u32, height: u32, config: AppConfig) -> Self {
        let dialogs = ScriptedDialogProvider::new();
        Self::with_dialog_provider(width, height, config, Arc::new(dialogs.clone()), dialogs)
    }

    pub fn with_custom_dialogs(
        width: u32,
        height: u32,
        provider: Arc<dyn m4d_app::DialogProvider>,
    ) -> Self {
        Self::with_dialog_provider(
            width,
            height,
            AppConfig::default(),
            provider,
            ScriptedDialogProvider::new(),
        )
    }

    fn with_dialog_provider(
        width: u32,
        height: u32,
        mut config: AppConfig,
        provider: Arc<dyn m4d_app::DialogProvider>,
        dialogs: ScriptedDialogProvider,
    ) -> Self {
        let permit = E2eConcurrencyPermit::acquire();
        let config_dir = tempfile::tempdir().expect("tempdir for test config");
        if config.config_file_path().is_none() {
            config = config.with_config_path(config_dir.path().join("settings.json"));
        }
        let gpu = shared_gpu();
        let app = AppUi::new(gpu, config, provider).expect("AppUi::new");
        let target = OffscreenTarget::new(gpu, width, height, false).expect("target");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let egui_renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba8Unorm,
            egui_wgpu::RendererOptions::default(),
        );
        let init_clock = Instant::now();
        Self {
            gpu,
            app,
            dialogs,
            _config_dir: config_dir,
            ctx,
            egui_renderer,
            target,
            _permit: permit,
            width,
            height,
            pixels_per_point: 1.0,
            clock: init_clock,
            last_step_clock: init_clock,
            egui_time: 0.0,
            last_texts: Vec::new(),
            last_clipped_texts: Vec::new(),
            last_accessible: Vec::new(),
            last_accessible_nodes: Vec::new(),
            last_cursor_icon: egui::CursorIcon::Default,
            last_pointer: None,
        }
    }

    pub fn open_package(&mut self, path: &Path) {
        self.app.open_package(self.gpu, path).expect("open_package");
        self.settle(40);
    }

    pub fn set_pixels_per_point(&mut self, ppp: f32) {
        let ppp = ppp.clamp(0.5, 8.0);
        self.pixels_per_point = ppp;
        let phys_w = ((self.width as f32 * ppp).round() as u32).max(1);
        let phys_h = ((self.height as f32 * ppp).round() as u32).max(1);
        self.target.ensure_size(self.gpu, phys_w, phys_h).unwrap();
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        let phys_w = ((width as f32 * self.pixels_per_point).round() as u32).max(1);
        let phys_h = ((height as f32 * self.pixels_per_point).round() as u32).max(1);
        self.target.ensure_size(self.gpu, phys_w, phys_h).unwrap();
        self.step();
        self.step();
    }

    pub fn step(&mut self) {
        self.clock += Duration::from_millis(16);
        self.step_at(self.clock, Vec::new(), Modifiers::NONE, Vec::new());
    }

    pub fn step_events(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.clock += Duration::from_millis(16);
        self.step_at(self.clock, events, modifiers, Vec::new());
    }

    pub fn step_at(
        &mut self,
        now: Instant,
        mut events: Vec<Event>,
        modifiers: Modifiers,
        dropped_files: Vec<Arc<dyn egui::DroppedFile + Send + Sync>>,
    ) {
        let dt = now
            .saturating_duration_since(self.last_step_clock)
            .as_secs_f64()
            .max(1.0 / 60.0);
        self.egui_time += dt;
        self.last_step_clock = now;
        self.clock = now;
        events.insert(0, Event::ModifiersChanged(modifiers));
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(self.width as f32, self.height as f32),
            )),
            time: Some(self.egui_time),
            events,
            dropped_files,
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.pixels_per_point);
        let gpu = self.gpu;
        let app = &mut self.app;
        let egui_renderer = &mut self.egui_renderer;
        let mut full_output = self.ctx.run_ui(raw, |ui| {
            app.draw_ui(ui, gpu, Some(egui_renderer), now);
        });

        self.last_cursor_icon = full_output.platform_output.cursor_icon;
        self.last_texts.clear();
        self.last_clipped_texts.clear();
        for cs in &full_output.shapes {
            let before = self.last_texts.len();
            collect_texts(&cs.shape, &mut self.last_texts);
            for (text, rect) in &self.last_texts[before..] {
                self.last_clipped_texts
                    .push((text.clone(), *rect, cs.clip_rect));
            }
        }
        self.last_accessible.clear();
        self.last_accessible_nodes.clear();
        if let Some(ref update) = full_output.platform_output.accesskit_update {
            for (_, node) in &update.nodes {
                if let Some(b) = node.bounds() {
                    let r = Rect::from_min_max(
                        Pos2::new(b.x0 as f32, b.y0 as f32),
                        Pos2::new(b.x1 as f32, b.y1 as f32),
                    );
                    let label = node.label().map(str::to_string);
                    let desc = node.description().map(str::to_string);
                    if let Some(ref lbl) = label {
                        self.last_accessible.push((lbl.clone(), r));
                    }
                    self.last_accessible_nodes
                        .push((node.role(), label, desc, r));
                }
            }
        }

        let tris = self
            .ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        for (id, deltas) in full_output.textures_delta.set.drain() {
            for delta in &deltas {
                self.egui_renderer
                    .update_texture(&self.gpu.device, &self.gpu.queue, id, delta);
            }
        }
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: self.target.size(),
            pixels_per_point: full_output.pixels_per_point,
        };
        let mut enc = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        self.egui_renderer
            .update_buffers(&self.gpu.device, &self.gpu.queue, &mut enc, &tris, &sd);
        {
            let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.target.color_view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            self.egui_renderer.render(&mut pass, &tris, &sd);
        }
        self.gpu.queue.submit(Some(enc.finish()));
        for id in full_output.textures_delta.free.drain() {
            self.egui_renderer.free_texture(&id);
        }
    }

    pub fn settle(&mut self, max_steps: usize) {
        for _ in 0..max_steps {
            self.step();
            if !self.app.needs_repaint && !self.app.has_pending_residency_work() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.step();
    }

    pub fn panel_rect(&self, kind: PanelKind) -> Rect {
        self.app
            .panel_rect(kind)
            .unwrap_or_else(|| panic!("panel {kind:?} is not visible"))
    }

    pub fn panel_center(&self, kind: PanelKind) -> Pos2 {
        self.panel_rect(kind).center()
    }

    pub fn find_unclipped_exact_text(&self, exact: &str) -> Option<(Rect, Rect)> {
        self.last_clipped_texts
            .iter()
            .find(|(t, rect, clip)| {
                t == exact
                    && rect.intersect(*clip).height() >= rect.height() * 0.8
                    && rect.intersect(*clip).width() >= rect.width() * 0.8
            })
            .map(|(_, rect, clip)| (*rect, *clip))
    }

    pub fn find_exact_text(&self, exact: &str) -> Option<Rect> {
        self.last_texts
            .iter()
            .find(|(t, _)| t == exact)
            .map(|(_, r)| *r)
    }

    pub fn find_text_containing(&self, needle: &str) -> Option<(String, Rect)> {
        self.last_texts
            .iter()
            .find(|(t, _)| t.contains(needle))
            .cloned()
    }

    pub fn all_text_joined(&self) -> String {
        self.last_texts
            .iter()
            .map(|(t, _)| t.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    pub fn click_exact_text(&mut self, exact: &str) {
        let r = self.find_exact_text(exact).unwrap_or_else(|| {
            panic!(
                "could not find exact text {exact:?} in: {}",
                self.all_text_joined()
            )
        });
        self.click_pos(r.center());
    }

    pub fn find_accessible(&self, exact: &str) -> Option<Rect> {
        self.last_accessible
            .iter()
            .find(|(t, _)| t == exact)
            .map(|(_, r)| *r)
    }

    pub fn find_accessible_description(&self, exact: &str) -> Option<&str> {
        self.last_accessible_nodes
            .iter()
            .find(|(_, lbl, _, _)| lbl.as_deref() == Some(exact))
            .and_then(|(_, _, desc, _)| desc.as_deref())
    }

    pub fn hover_for_tooltip(&mut self, pos: Pos2) {
        self.clock += Duration::from_millis(200);
        self.move_pointer(pos);
        self.clock += Duration::from_secs(1);
        self.step();
        self.step();
    }

    pub fn click_accessible(&mut self, exact: &str) {
        let r = self.find_accessible(exact).unwrap_or_else(|| {
            let joined = self
                .last_accessible
                .iter()
                .map(|(t, _)| t.as_str())
                .collect::<Vec<_>>()
                .join(" | ");
            panic!("could not find accessible label {exact:?} in: {joined}");
        });
        self.click_pos(r.center());
    }

    pub fn move_pointer(&mut self, pos: Pos2) {
        self.last_pointer = Some(pos);
        self.step_events(vec![Event::PointerMoved(pos)], Modifiers::NONE);
    }

    pub fn leave_pointer(&mut self) {
        self.last_pointer = None;
        self.step_events(vec![Event::PointerGone], Modifiers::NONE);
        self.step();
    }

    pub fn click_pos(&mut self, pos: Pos2) {
        self.last_pointer = Some(pos);
        self.step_events(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        self.step_events(
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        self.step_events(
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        self.step();
    }

    pub fn right_click_pos(&mut self, pos: Pos2) {
        self.last_pointer = Some(pos);
        self.step_events(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        self.step_events(
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        self.step_events(
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        self.step();
    }

    pub fn drag(&mut self, points: &[Pos2], modifiers: Modifiers) {
        self.drag_button(PointerButton::Primary, points, modifiers);
    }

    pub fn right_drag(&mut self, points: &[Pos2], modifiers: Modifiers) {
        self.drag_button(PointerButton::Secondary, points, modifiers);
    }

    pub fn ctrl_right_drag(&mut self, points: &[Pos2]) {
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        };
        self.drag_button(PointerButton::Secondary, points, ctrl);
    }

    pub fn ctrl_right_click(&mut self, pos: Pos2) {
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        };
        self.drag_button(PointerButton::Secondary, &[pos], ctrl);
    }

    fn drag_button(&mut self, button: PointerButton, points: &[Pos2], modifiers: Modifiers) {
        assert!(!points.is_empty());
        let first = points[0];
        let last = *points.last().unwrap();
        self.step_events(vec![Event::PointerMoved(first)], modifiers);
        self.step_events(
            vec![Event::PointerButton {
                pos: first,
                button,
                pressed: true,
                modifiers,
            }],
            modifiers,
        );
        for &p in &points[1..] {
            self.step_events(vec![Event::PointerMoved(p)], modifiers);
        }
        self.step_events(
            vec![Event::PointerButton {
                pos: last,
                button,
                pressed: false,
                modifiers,
            }],
            Modifiers::NONE,
        );
        self.step();
    }

    pub fn right_drag_and_escape(&mut self, points: &[Pos2], modifiers: Modifiers) {
        assert!(points.len() >= 2);
        let first = points[0];
        let last = *points.last().unwrap();
        self.step_events(vec![Event::PointerMoved(first)], modifiers);
        self.step_events(
            vec![Event::PointerButton {
                pos: first,
                button: PointerButton::Secondary,
                pressed: true,
                modifiers,
            }],
            modifiers,
        );
        for &p in &points[1..] {
            self.step_events(vec![Event::PointerMoved(p)], modifiers);
        }
        self.step_events(
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            modifiers,
        );
        self.step_events(
            vec![
                Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: last,
                    button: PointerButton::Secondary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            Modifiers::NONE,
        );
        self.step();
    }

    pub fn wheel(&mut self, pos: Pos2, dy: f32, modifiers: Modifiers) {
        self.wheel_xy(pos, egui::vec2(0.0, dy), modifiers);
    }

    pub fn wheel_xy(&mut self, pos: Pos2, delta: egui::Vec2, modifiers: Modifiers) {
        self.step_events(vec![Event::PointerMoved(pos)], modifiers);
        self.step_events(
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers,
            }],
            modifiers,
        );
        self.step();
    }

    pub fn key_tap(&mut self, key: Key, modifiers: Modifiers) {
        self.step_events(
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            modifiers,
        );
        self.step_events(
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        self.step();
    }

    pub fn hold_key_for(&mut self, key: Key, steps: usize, step_dt: Duration) {
        self.hold_key_with_mods(key, Modifiers::NONE, steps, step_dt);
    }

    pub fn hold_key_with_mods(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        steps: usize,
        step_dt: Duration,
    ) {
        self.step_at(
            self.clock + Duration::from_millis(16),
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            modifiers,
            Vec::new(),
        );
        for _ in 0..steps {
            let next = self.clock + step_dt;
            self.step_at(next, Vec::new(), modifiers, Vec::new());
        }
        self.step_at(
            self.clock + Duration::from_millis(16),
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
            Vec::new(),
        );
        self.step();
    }

    pub fn drop_file(&mut self, path: PathBuf) {
        self.drop_files(vec![path]);
    }

    pub fn drop_files(&mut self, paths: Vec<PathBuf>) {
        let dropped: Vec<Arc<dyn egui::DroppedFile + Send + Sync>> = paths
            .into_iter()
            .map(|p| Arc::new(DroppedPath(p)) as Arc<dyn egui::DroppedFile + Send + Sync>)
            .collect();
        let next = self.clock + Duration::from_millis(16);
        self.step_at(next, Vec::new(), Modifiers::NONE, dropped);
        self.step();
    }

    pub fn drop_file_at(&mut self, pos: Pos2, path: PathBuf) {
        self.drop_files_at(pos, vec![path]);
    }

    pub fn drop_files_at(&mut self, pos: Pos2, paths: Vec<PathBuf>) {
        self.last_pointer = Some(pos);
        let dropped: Vec<Arc<dyn egui::DroppedFile + Send + Sync>> = paths
            .into_iter()
            .map(|p| Arc::new(DroppedPath(p)) as Arc<dyn egui::DroppedFile + Send + Sync>)
            .collect();
        let next = self.clock + Duration::from_millis(16);
        self.step_at(
            next,
            vec![Event::PointerMoved(pos)],
            Modifiers::NONE,
            dropped,
        );
        self.step();
    }

    pub fn read_frame_rgba8(&self) -> Vec<u8> {
        self.target.read_rgba8(self.gpu).expect("read frame rgba8")
    }

    pub fn read_panel_rgba8(&self, kind: PanelKind) -> (u32, u32, Vec<u8>) {
        self.app
            .read_panel_rgba8(self.gpu, kind)
            .expect("read panel rgba8")
    }

    pub fn frame_pixel(&self, rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let cx = x.min(self.width.saturating_sub(1)) as usize;
        let cy = y.min(self.height.saturating_sub(1)) as usize;
        let idx = (cy * self.width as usize + cx) * 4;
        [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
    }

    pub fn count_pixels_in_rect(
        &self,
        rgba: &[u8],
        rect: Rect,
        pred: impl Fn([u8; 4]) -> bool,
    ) -> usize {
        let x0 = (rect.left().max(0.0) as u32).min(self.width);
        let x1 = (rect.right().max(0.0) as u32).min(self.width);
        let y0 = (rect.top().max(0.0) as u32).min(self.height);
        let y1 = (rect.bottom().max(0.0) as u32).min(self.height);
        let mut count = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                if pred(self.frame_pixel(rgba, x, y)) {
                    count += 1;
                }
            }
        }
        count
    }
}

impl Drop for E2eApp {
    fn drop(&mut self) {
        self.app.close_all_tabs();
    }
}

fn collect_texts(shape: &Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        Shape::Text(ts) => {
            let text = ts.galley.text().to_string();
            let rect = ts.galley.rect.translate(ts.pos.to_vec2());
            out.push((text, rect));
        }
        Shape::Vec(list) => {
            for s in list {
                collect_texts(s, out);
            }
        }
        _ => {}
    }
}
