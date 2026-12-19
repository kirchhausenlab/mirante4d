use crate::app_shell::{
    PanelTargetSlot, draw_hairline, draw_recovery_modal, draw_sidebar_tabs, draw_status_error_toast,
};
use crate::channel_ui::show_channel_panel;
use crate::channels_bar::show_channels_bar;
use crate::config::{AppConfig, ThemeMode};
use crate::dialogs::{DialogChannel, DialogProvider, NativeDialogProvider};
use crate::drop_zone::{SingleDrop, is_m4d_dir, paint_viewer_drop_overlay, read_single_drop};
use crate::modals::{ModalState, show_modals};
use crate::readouts_bar::show_readouts_bar;
use crate::render_ui::{show_render_tab, show_settings_tab};
use crate::resource_ui::ResourceViewData;
use crate::seg_ui::show_seg_panel;
use crate::tabs::{
    DuplicateNotice, TabBarAction, TabConfirmModal, TabContent, TabEntry, show_duplicate_notice,
    show_tab_bar, show_tab_confirm_modal,
};
use crate::theme::{UiPalette, UiSurface, apply_theme, install_fonts};
use crate::tracks_ui::show_tracks_panel;
use crate::viewer_bar::show_menu_bar;
use crate::viewer_ui::show_viewports;
use crate::vr_ui::{VrDesktopAction, draw_vr_desktop_screen, draw_vr_in_headset_menu};
use egui::{Rect, Vec2};
use m4d_format::telemetry::{GpuAdapterMatch, TelemetryMonitor};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{
    ChannelSelection, FrameReport, MemoryBudgets, PanelKind, PanelViewports, ViewerCommand,
    ViewerSession,
};
use m4d_vr::{VrController, VrPreferences, WakeupCallback};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SidebarTab {
    Dynamic,
    Render,
    Settings,
}

pub struct AppUi {
    pub config: AppConfig,
    pub(crate) dialogs: Arc<dyn DialogProvider>,
    pub(crate) dialog_ch: DialogChannel,
    pub(crate) session: Option<ViewerSession>,
    pub(crate) renderer: Option<VolumeRenderer>,
    pub(crate) tabs: Vec<TabEntry>,
    pub(crate) active_tab: usize,
    pub(crate) next_tab_id: u64,
    pub(crate) tab_confirm: Option<TabConfirmModal>,
    pub(crate) duplicate_notice: Option<DuplicateNotice>,
    panels: [PanelTargetSlot; 4],
    vol3d_interactive: PanelTargetSlot,
    pub(crate) vol3d_showing_interactive: bool,
    viewports: PanelViewports,
    panel_rects: [Option<Rect>; 4],
    last_report: FrameReport,
    pub(crate) status_error: Option<String>,
    pub(crate) sidebar_tab: SidebarTab,
    pub(crate) modals: ModalState,
    fonts_installed: bool,
    theme_applied: Option<ThemeMode>,
    last_frame_instant: Option<Instant>,
    pub(crate) vr: VrController,
    vr_wakeup: Option<WakeupCallback>,
    pub(crate) telemetry: TelemetryMonitor,
    pub(crate) telemetry_visible: bool,
    pub quit_requested: bool,
    pub needs_repaint: bool,
}

impl AppUi {
    pub fn new(
        gpu: &GpuContext,
        mut config: AppConfig,
        dialogs: Arc<dyn DialogProvider>,
    ) -> Result<Self, String> {
        if config.auto_memory {
            config.budgets = MemoryBudgets::auto_detect_for_gpu(gpu.capabilities.detected_vram);
        }
        let panels = [
            PanelTargetSlot::new(gpu, false)?,
            PanelTargetSlot::new(gpu, false)?,
            PanelTargetSlot::new(gpu, false)?,
            PanelTargetSlot::new(gpu, true)?,
        ];
        let vol3d_interactive = PanelTargetSlot::new(gpu, true)?;
        let telemetry = TelemetryMonitor::new(GpuAdapterMatch::new(
            gpu.capabilities.adapter_name.clone(),
            gpu.capabilities.vendor_id,
        ));
        Ok(Self {
            config,
            dialogs,
            dialog_ch: DialogChannel::default(),
            session: None,
            renderer: None,
            tabs: vec![TabEntry::new_start(1)],
            active_tab: 0,
            next_tab_id: 2,
            tab_confirm: None,
            duplicate_notice: None,
            panels,
            vol3d_interactive,
            vol3d_showing_interactive: false,
            viewports: PanelViewports::default(),
            panel_rects: [None; 4],
            last_report: FrameReport::default(),
            status_error: None,
            sidebar_tab: SidebarTab::Dynamic,
            modals: ModalState::default(),
            fonts_installed: false,
            theme_applied: None,
            last_frame_instant: None,
            vr: VrController::new(VrPreferences::default()),
            vr_wakeup: None,
            telemetry,
            telemetry_visible: false,
            quit_requested: false,
            needs_repaint: true,
        })
    }

    pub fn new_native(
        gpu: &GpuContext,
        dialog_wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, String> {
        Self::new(
            gpu,
            AppConfig::load(),
            Arc::new(NativeDialogProvider::new(dialog_wakeup)),
        )
    }

    pub fn needs_repaint(&self) -> bool {
        self.needs_repaint
    }

    pub fn session(&self) -> Option<&ViewerSession> {
        self.session.as_ref()
    }

    pub fn session_mut(&mut self) -> Option<&mut ViewerSession> {
        self.session.as_mut()
    }

    pub fn panel_rect(&self, kind: PanelKind) -> Option<Rect> {
        self.panel_rects[kind.index()]
    }

    pub fn read_panel_rgba8(
        &self,
        gpu: &GpuContext,
        kind: PanelKind,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let t = if kind == PanelKind::Volume3D && self.vol3d_showing_interactive {
            &self.vol3d_interactive.target
        } else {
            &self.panels[kind.index()].target
        };
        let [w, h] = t.size();
        let data = t.read_rgba8(gpu).map_err(|e| e.to_string())?;
        Ok((w, h, data))
    }

    pub fn set_status_error(&mut self, err: String) {
        self.status_error = Some(err);
    }

    pub fn set_vr_wakeup(&mut self, wakeup: WakeupCallback) {
        self.vr_wakeup = Some(wakeup);
    }

    pub fn is_vr_active(&self) -> bool {
        self.vr.is_active()
    }

    pub fn telemetry_active(&self) -> bool {
        self.telemetry.is_active()
    }

    pub(crate) fn has_blocking_overlay(&self) -> bool {
        let has_recovery = self
            .session
            .as_ref()
            .is_some_and(|s| !s.annotations().recoverable_sessions().is_empty());
        self.tab_confirm.is_some() || self.modals.has_blocking_modal() || has_recovery
    }

    pub fn enter_vr(&mut self, gpu: &GpuContext) -> Result<(), String> {
        if self.session.is_none() || self.renderer.is_none() {
            return Err("Open a dataset before entering VR".to_string());
        }
        if self.has_blocking_overlay() {
            return Err("Dismiss open dialogs before entering VR".to_string());
        }
        self.vr.stop(self.session.as_mut());
        let port = 8443u16;
        let res = self.vr.start_lan(gpu, port, self.vr_wakeup.clone());
        if res.is_err() {
            self.vr.start_lan(gpu, 0, self.vr_wakeup.clone())?;
        }
        self.dialog_ch = DialogChannel::default();
        self.modals = ModalState::default();
        self.duplicate_notice = None;
        if let Some(session) = self.session.as_mut() {
            if session.state().focus_roi.editing {
                session.dispatch(ViewerCommand::SetFocusRoiEditing(false));
            } else if session.state().focus_roi.draft_bounds.is_some() {
                session.dispatch(ViewerCommand::CommitFocusRoiBounds);
            }
        }
        self.needs_repaint = true;
        Ok(())
    }

    pub fn exit_vr(&mut self) {
        if self.vr.is_active() {
            self.vr.stop(self.session.as_mut());
            if let Some(session) = self.session.as_mut() {
                session.mark_all_dirty();
            }
            self.needs_repaint = true;
        }
    }

    pub fn tick_vr(&mut self, gpu: &GpuContext, now: Instant) -> bool {
        if !self.vr.is_active() {
            return false;
        }
        let (Some(session), Some(renderer)) = (self.session.as_mut(), self.renderer.as_mut())
        else {
            self.vr.stop(self.session.as_mut());
            return true;
        };
        let config = &mut self.config;
        let sidebar_tab = &mut self.sidebar_tab;
        let outcome = self
            .vr
            .tick_with_ui(gpu, session, renderer, now, |ui, sess, actions| {
                draw_vr_in_headset_menu(ui, sess, config, sidebar_tab, actions, now);
            });
        if outcome.return_to_desktop_requested {
            self.exit_vr();
            return true;
        }
        outcome.status_changed
    }

    pub fn export_active_panel_png(&self, gpu: &GpuContext, dest: &Path) -> Result<(), String> {
        let idx = self
            .session
            .as_ref()
            .map(|s| s.state().active_panel.index())
            .unwrap_or(PanelKind::Volume3D.index());
        let target = if idx == PanelKind::Volume3D.index() && self.vol3d_showing_interactive {
            &self.vol3d_interactive.target
        } else {
            &self.panels[idx].target
        };
        target.export_png(gpu, dest).map_err(|e| e.to_string())
    }

    pub fn next_repaint_wait(&self, now: Instant) -> Option<Duration> {
        if self.needs_repaint {
            return Some(Duration::from_millis(1));
        }
        let playback_wait = self
            .session
            .as_ref()
            .and_then(|s| s.playback().next_frame_wait(now));
        let motion_wait = self
            .session
            .as_ref()
            .and_then(|s| s.motion_settle_wait(now));
        let track_pulse_wait = self.session.as_ref().and_then(|s| s.track_pulse_wait(now));
        let telemetry_wait = if self.telemetry_visible {
            if self.telemetry.snapshot().system_ram_total_bytes == 0 {
                Some(Duration::from_millis(50))
            } else {
                Some(Duration::from_secs(1))
            }
        } else {
            None
        };
        [playback_wait, motion_wait, track_pulse_wait, telemetry_wait]
            .into_iter()
            .flatten()
            .min()
    }

    pub(crate) fn resource_view_data(&self, gpu: &GpuContext) -> ResourceViewData {
        let budgets = self
            .session
            .as_ref()
            .map(|s| s.state().budgets)
            .unwrap_or(self.config.budgets);
        let app_ram_cache_bytes = self
            .session
            .as_ref()
            .map(|s| s.ram_used_bytes())
            .unwrap_or(0);
        let app_vram_atlas_bytes = self
            .renderer
            .as_ref()
            .map(|r| r.gpu_allocated_bytes())
            .unwrap_or(0);
        ResourceViewData {
            telemetry: self.telemetry.snapshot(),
            budgets,
            app_ram_cache_bytes,
            app_vram_atlas_bytes,
            app_vram_allocator_bytes: gpu.allocator_used_bytes(),
            detected_vram: gpu.capabilities.detected_vram,
        }
    }

    pub(crate) fn toggle_theme(&mut self) {
        self.config.theme = match self.config.theme {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        self.config.save();
    }

    pub(crate) fn set_sidebar_tab(&mut self, next: SidebarTab) {
        if self.sidebar_tab == SidebarTab::Render
            && next != SidebarTab::Render
            && let Some(session) = self.session.as_mut()
            && session.state().focus_roi.draft_bounds.is_some()
        {
            session.dispatch(ViewerCommand::CommitFocusRoiBounds);
        }
        self.sidebar_tab = next;
    }

    pub fn draw_ui(
        &mut self,
        ui: &mut egui::Ui,
        gpu: &GpuContext,
        mut egui_renderer: Option<&mut egui_wgpu::Renderer>,
        now: Instant,
    ) {
        let dt = self
            .last_frame_instant
            .map(|prev| now.saturating_duration_since(prev).as_secs_f64().min(0.1))
            .unwrap_or(0.016);
        self.last_frame_instant = Some(now);
        self.needs_repaint = false;

        let ctx = ui.ctx().clone();
        if !self.fonts_installed {
            install_fonts(&ctx);
            self.fonts_installed = true;
        }
        if self.theme_applied != Some(self.config.theme) {
            apply_theme(&ctx, self.config.theme);
            self.theme_applied = Some(self.config.theme);
        }

        if !self.vr.is_active() {
            self.poll_dialogs(gpu);
        }
        let import_active = match self.tabs.get_mut(self.active_tab).map(|t| &mut t.content) {
            Some(TabContent::Start { import_wizard, .. }) => import_wizard.poll(),
            _ => false,
        };
        let fill_was_running = self
            .session
            .as_ref()
            .is_some_and(|s| s.annotations().is_fill_running());
        if let Some(session) = self.session.as_mut()
            && session.annotations_mut().poll_pending_fill()
        {
            session.mark_all_dirty();
        }
        let fill_finished = fill_was_running
            && self
                .session
                .as_ref()
                .is_none_or(|s| !s.annotations().is_fill_running());
        if fill_finished {
            self.needs_repaint = true;
        }
        self.prune_stale_tab_confirm();

        let (confirmed_modal, tab_modal_dismissed_esc) =
            show_tab_confirm_modal(&ctx, &mut self.tab_confirm);
        if let Some(conf) = confirmed_modal {
            self.execute_pending_tab_op(gpu, conf);
        }
        let viewer_modal_dismissed_esc = if !tab_modal_dismissed_esc && !self.vr.is_active() {
            self.modals.dismiss_on_escape(&ctx)
        } else {
            false
        };
        let modal_dismissed_esc = tab_modal_dismissed_esc || viewer_modal_dismissed_esc;
        if modal_dismissed_esc {
            self.needs_repaint = true;
        }
        let blocking_overlay = self.has_blocking_overlay();

        let stroke_active = self
            .session
            .as_ref()
            .is_some_and(|s| s.annotations().has_active_seg_stroke());
        if !self.vr.is_active()
            && !blocking_overlay
            && !stroke_active
            && !ctx.egui_wants_keyboard_input()
        {
            let (new_tab_key, close_tab_key) = ctx.input(|i| {
                let cmd = i.modifiers.command || i.modifiers.ctrl;
                (
                    cmd && i.key_pressed(egui::Key::T),
                    cmd && i.key_pressed(egui::Key::W),
                )
            });
            if new_tab_key {
                self.request_new_tab(gpu);
            } else if close_tab_key {
                self.request_close_tab(gpu, self.active_tab);
            }
        }

        let pal = UiPalette::for_mode(self.config.theme);
        if !self.vr.is_active() && (self.tabs.len() > 1 || self.session.is_some()) {
            let mut tab_action = None;
            let tab_frame = egui::Frame::new()
                .fill(pal.background)
                .inner_margin(egui::Margin::symmetric(8, 2));
            egui::Panel::top("dataset-tabs")
                .frame(tab_frame)
                .show_separator_line(true)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!blocking_overlay, |ui| {
                        tab_action = show_tab_bar(
                            ui,
                            &self.tabs,
                            self.active_tab,
                            self.session.as_ref(),
                            &pal,
                        );
                    });
                });
            if let Some(act) = tab_action {
                match act {
                    TabBarAction::Select(idx) => self.request_switch_tab(gpu, idx),
                    TabBarAction::Close(idx) => self.request_close_tab(gpu, idx),
                    TabBarAction::NewTab => self.request_new_tab(gpu),
                }
            }
        }

        if !blocking_overlay
            && let Some(switch_id) = show_duplicate_notice(&ctx, &mut self.duplicate_notice, &pal)
            && let Some(switch_idx) = self.find_tab_index_by_id(switch_id)
        {
            self.request_switch_tab(gpu, switch_idx);
        }

        if self.session.is_none() {
            self.draw_start_or_import(ui, &ctx, gpu, import_active);
            return;
        }

        let blocking_overlay = self.has_blocking_overlay();
        let viewer_drop_allowed = !self.vr.is_active() && !blocking_overlay;
        if viewer_drop_allowed {
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                paint_viewer_drop_overlay(&ctx, &pal);
            }
            match read_single_drop(&ctx) {
                SingleDrop::None => {}
                SingleDrop::Multiple => {
                    self.status_error = Some("Drop one .m4d dataset at a time".to_string());
                }
                SingleDrop::Path(dropped) if is_m4d_dir(&dropped) => {
                    self.request_open_in_new_tab(gpu, &dropped);
                }
                SingleDrop::Path(_) => {}
            }
        }

        if self.vr.is_active() {
            self.telemetry_visible = false;
            self.telemetry.set_active(false);
            let pal = UiPalette::for_mode(self.config.theme);
            let status = self.vr.status();
            let prefs = self.vr.preferences();
            let mut vr_action = VrDesktopAction::None;
            ui.add_enabled_ui(self.tab_confirm.is_none(), |ui| {
                vr_action = draw_vr_desktop_screen(ui, &status, prefs, &pal);
            });
            match vr_action {
                VrDesktopAction::None => {}
                VrDesktopAction::ReturnToDesktop => {
                    self.exit_vr();
                }
                VrDesktopAction::UpdatePrefs(new_prefs) => {
                    self.vr.set_preferences(new_prefs);
                    self.needs_repaint = true;
                }
            }
            return;
        }

        let continuous_keys = if !blocking_overlay && !modal_dismissed_esc {
            self.handle_keyboard(&ctx, now, dt)
        } else {
            false
        };

        let mut top_action = None;
        let mut settings_action = None;
        let mut seg_action = None;
        let mut tracks_action = None;

        let tex_ids = [
            self.panels[0].tex_id,
            self.panels[1].tex_id,
            self.panels[2].tex_id,
            if self.vol3d_showing_interactive {
                self.vol3d_interactive.tex_id
            } else {
                self.panels[3].tex_id
            },
        ];
        let pal = UiPalette::for_mode(self.config.theme);
        let theme_mode = self.config.theme;
        let resources = self.resource_view_data(gpu);
        let atlas_slot_capacity = self
            .renderer
            .as_ref()
            .map(|r| r.atlas().layout().capacity())
            .unwrap_or(1024);
        let mut resource_ui_visible = self.sidebar_tab == SidebarTab::Settings;

        let layout_before = self.session.as_ref().map(|s| s.state().layout);
        let tab_confirm_open = self.tab_confirm.is_some();
        if let Some(session) = self.session.as_mut() {
            draw_recovery_modal(&ctx, session, &mut self.status_error, !tab_confirm_open);

            let top_frame = egui::Frame::new()
                .fill(pal.surface)
                .inner_margin(egui::Margin::symmetric(8, 3));
            egui::Panel::top("topbar-menu")
                .frame(top_frame)
                .show_separator_line(true)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!blocking_overlay, |ui| {
                        let (act, res_open) = show_menu_bar(ui, session, theme_mode, &resources);
                        top_action = act;
                        resource_ui_visible |= res_open;
                    });
                });

            let dyn_tab_label = match session.state().selection {
                ChannelSelection::Intensity(_) => "Channel",
                ChannelSelection::Segmentation(_) => "Seg",
                ChannelSelection::Tracks(_) => "Tracks",
            };

            let sidebar_frame = egui::Frame::new()
                .fill(pal.surface)
                .inner_margin(egui::Margin::same(0));
            let sidebar_resp = egui::Panel::right("inspector")
                .frame(sidebar_frame)
                .show_separator_line(true)
                .default_size(self.config.sidebar_width.clamp(240.0, 480.0))
                .min_size(240.0)
                .max_size(480.0)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!blocking_overlay, |ui| {
                        let tab_before = self.sidebar_tab;
                        draw_sidebar_tabs(ui, &mut self.sidebar_tab, dyn_tab_label, &pal);
                        if tab_before == SidebarTab::Render
                            && self.sidebar_tab != SidebarTab::Render
                            && session.state().focus_roi.draft_bounds.is_some()
                        {
                            session.dispatch(ViewerCommand::CommitFocusRoiBounds);
                        }
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| match self.sidebar_tab {
                                        SidebarTab::Dynamic => match session.state().selection {
                                            ChannelSelection::Intensity(_) => {
                                                show_channel_panel(ui, session)
                                            }
                                            ChannelSelection::Segmentation(_) => {
                                                seg_action = show_seg_panel(ui, session);
                                            }
                                            ChannelSelection::Tracks(_) => {
                                                tracks_action = show_tracks_panel(
                                                    ui,
                                                    session,
                                                    UiSurface::Desktop,
                                                );
                                            }
                                        },
                                        SidebarTab::Render => show_render_tab(
                                            ui,
                                            session,
                                            &mut self.config,
                                            UiSurface::Desktop,
                                            atlas_slot_capacity,
                                        ),
                                        SidebarTab::Settings => {
                                            settings_action = show_settings_tab(
                                                ui,
                                                session,
                                                &mut self.config,
                                                now,
                                                UiSurface::Desktop,
                                                Some(&resources),
                                            );
                                        }
                                    });
                            });
                    });
                });
            self.config.sidebar_width = sidebar_resp.response.rect.width().clamp(240.0, 480.0);

            let central_frame = egui::Frame::new()
                .fill(pal.background)
                .inner_margin(egui::Margin::same(0));
            egui::CentralPanel::default()
                .frame(central_frame)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!blocking_overlay, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;

                        egui::Frame::new()
                            .fill(pal.surface)
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                show_readouts_bar(
                                    ui,
                                    session,
                                    &self.last_report,
                                    gpu.capabilities.device_type == wgpu::DeviceType::Cpu,
                                    now,
                                );
                            });
                        draw_hairline(ui, pal.border);

                        egui::Frame::new()
                            .fill(pal.surface)
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                if let Some(ch_act) =
                                    show_channels_bar(ui, session, UiSurface::Desktop)
                                {
                                    top_action = Some(ch_act);
                                }
                            });
                        draw_hairline(ui, pal.border);

                        let res = show_viewports(
                            ui,
                            session,
                            tex_ids,
                            atlas_slot_capacity,
                            now,
                            modal_dismissed_esc,
                        );
                        self.viewports = res.viewports;
                        self.panel_rects = res.panel_rects;
                    });
                });
        }
        self.telemetry_visible = resource_ui_visible;
        self.telemetry.set_active(resource_ui_visible);

        draw_status_error_toast(&ctx, &pal, &mut self.status_error);

        self.apply_ui_actions(gpu, top_action, seg_action, tracks_action, settings_action);

        if self.vr.is_active() {
            return;
        }

        let modal_output = if let Some(session) = self.session.as_mut() {
            show_modals(&ctx, &mut self.modals, session, &mut self.status_error)
        } else {
            return;
        };
        self.apply_modal_output(modal_output);

        if self.session.is_none() {
            return;
        }

        let sizes = [
            self.viewports.xy,
            self.viewports.xz,
            self.viewports.yz,
            self.viewports.vol3d,
        ];
        let mut any_resized = false;
        for (i, slot) in self.panels.iter_mut().enumerate() {
            if sizes[i][0] > 0
                && sizes[i][1] > 0
                && slot.ensure_size(gpu, egui_renderer.as_deref_mut(), sizes[i])
            {
                any_resized = true;
            }
        }

        let motion_scale = self
            .session
            .as_ref()
            .map(|s| s.effective_3d_motion_scale(now))
            .unwrap_or(1.0);
        let use_interactive_3d =
            motion_scale < 0.999 && self.viewports.vol3d[0] > 0 && self.viewports.vol3d[1] > 0;
        if use_interactive_3d {
            let iw = ((self.viewports.vol3d[0] as f32 * motion_scale).round() as u32).max(1);
            let ih = ((self.viewports.vol3d[1] as f32 * motion_scale).round() as u32).max(1);
            if self
                .vol3d_interactive
                .ensure_size(gpu, egui_renderer, [iw, ih])
            {
                any_resized = true;
            }
        }

        if let (Some(session), Some(renderer)) = (self.session.as_mut(), self.renderer.as_mut()) {
            let switched_res = self.vol3d_showing_interactive != use_interactive_3d;
            if any_resized {
                session.mark_all_dirty();
            } else if switched_res {
                session.mark_panel_dirty(PanelKind::Volume3D);
            }
            self.vol3d_showing_interactive = use_interactive_3d;
            let vol_target = if use_interactive_3d {
                &self.vol3d_interactive.target
            } else {
                &self.panels[3].target
            };
            let targets = [
                &self.panels[0].target,
                &self.panels[1].target,
                &self.panels[2].target,
                vol_target,
            ];
            let upload_budget = if session.state().is_interacting {
                Duration::from_millis(2)
            } else {
                Duration::from_millis(12)
            };
            let report = session.update_and_render(
                gpu,
                renderer,
                targets,
                self.viewports,
                now,
                upload_budget,
            );
            if let Some(rem) = session.motion_settle_remaining(now) {
                ctx.request_repaint_after(rem);
            }
            let layout_changed = Some(session.state().layout) != layout_before;
            self.needs_repaint |= report.needs_repaint
                || any_resized
                || switched_res
                || continuous_keys
                || layout_changed;
            self.last_report = report;
        }
    }
}
