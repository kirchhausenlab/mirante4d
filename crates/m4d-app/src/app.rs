use crate::app_shell::{PanelTargetSlot, draw_hairline, draw_sidebar_tabs};
use crate::channel_ui::show_channel_panel;
use crate::config::{AppConfig, ThemeMode};
use crate::dialogs::{DialogChannel, DialogProvider, NativeDialogProvider};
use crate::icons::{Icon, icon_button};
use crate::import_state::ImportWizardState;
use crate::modals::{ModalState, show_modals};
use crate::render_ui::{show_render_tab, show_settings_tab};
use crate::seg_ui::show_seg_panel;
use crate::start_ui::OpenPreviewState;
use crate::theme::{UiPalette, UiSurface, apply_theme, install_fonts};
use crate::tracks_ui::show_tracks_panel;
use crate::viewer_bar::{show_channels_bar, show_menu_bar, show_readouts_bar};
use crate::viewer_ui::show_viewports;
use crate::vr_ui::{VrDesktopAction, draw_vr_desktop_screen, draw_vr_in_headset_menu};
use egui::{CornerRadius, Rect, Stroke, Vec2};
use m4d_annotations::TiffExportLayout;
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{
    ChannelSelection, FrameReport, PanelKind, PanelViewports, ViewerCommand, ViewerSession,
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

pub(crate) struct PendingTiffExport {
    pub(crate) first_t: u32,
    pub(crate) last_t: u32,
    pub(crate) layout: TiffExportLayout,
}

pub struct AppUi {
    pub config: AppConfig,
    pub(crate) dialogs: Arc<dyn DialogProvider>,
    pub(crate) dialog_ch: DialogChannel,
    pub(crate) session: Option<ViewerSession>,
    pub(crate) renderer: Option<VolumeRenderer>,
    panels: [PanelTargetSlot; 4],
    vol3d_interactive: PanelTargetSlot,
    vol3d_showing_interactive: bool,
    viewports: PanelViewports,
    panel_rects: [Option<Rect>; 4],
    last_report: FrameReport,
    pub(crate) status_error: Option<String>,
    pub(crate) open_preview: Option<OpenPreviewState>,
    pub(crate) start_settings_open: bool,
    pub(crate) import_wizard: ImportWizardState,
    pub(crate) sidebar_tab: SidebarTab,
    pub(crate) modals: ModalState,
    pub(crate) pending_tiff_export: Option<PendingTiffExport>,
    fonts_installed: bool,
    theme_applied: Option<ThemeMode>,
    last_frame_instant: Option<Instant>,
    pub(crate) vr: VrController,
    vr_wakeup: Option<WakeupCallback>,
    pub quit_requested: bool,
    pub needs_repaint: bool,
}

impl AppUi {
    pub fn new(
        gpu: &GpuContext,
        config: AppConfig,
        dialogs: Arc<dyn DialogProvider>,
    ) -> Result<Self, String> {
        let panels = [
            PanelTargetSlot::new(gpu, false)?,
            PanelTargetSlot::new(gpu, false)?,
            PanelTargetSlot::new(gpu, false)?,
            PanelTargetSlot::new(gpu, true)?,
        ];
        let vol3d_interactive = PanelTargetSlot::new(gpu, true)?;
        Ok(Self {
            config,
            dialogs,
            dialog_ch: DialogChannel::default(),
            session: None,
            renderer: None,
            panels,
            vol3d_interactive,
            vol3d_showing_interactive: false,
            viewports: PanelViewports::default(),
            panel_rects: [None; 4],
            last_report: FrameReport::default(),
            status_error: None,
            open_preview: None,
            start_settings_open: false,
            import_wizard: ImportWizardState::default(),
            sidebar_tab: SidebarTab::Dynamic,
            modals: ModalState::default(),
            pending_tiff_export: None,
            fonts_installed: false,
            theme_applied: None,
            last_frame_instant: None,
            vr: VrController::new(VrPreferences::default()),
            vr_wakeup: None,
            quit_requested: false,
            needs_repaint: true,
        })
    }

    pub fn new_native(gpu: &GpuContext) -> Result<Self, String> {
        Self::new(gpu, AppConfig::load(), Arc::new(NativeDialogProvider))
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

    pub fn open_package(&mut self, gpu: &GpuContext, path: &Path) -> Result<(), String> {
        let mut session =
            ViewerSession::open(path, self.config.budgets).map_err(|e| e.to_string())?;
        session.dispatch(ViewerCommand::SetFiltering(self.config.default_filtering));
        session.dispatch(ViewerCommand::SetBackground(self.config.default_background));
        session.dispatch(ViewerCommand::SetShowHoverAid(self.config.show_hover_aid));
        session.dispatch(ViewerCommand::SetShowCrosshairs(
            self.config.show_crosshairs,
        ));
        session.dispatch(ViewerCommand::SetInteractiveResScale(
            self.config.interactive_motion_scale,
        ));
        self.vol3d_showing_interactive = false;
        let renderer = VolumeRenderer::new(
            gpu,
            session.manifest().intensity_type,
            self.config.budgets.vram_bytes,
        )
        .map_err(|e| e.to_string())?;
        self.session = Some(session);
        self.renderer = Some(renderer);
        self.open_preview = None;
        self.status_error = None;
        self.sidebar_tab = SidebarTab::Dynamic;
        self.config.record_recent(path);
        self.needs_repaint = true;
        Ok(())
    }

    pub fn close_package(&mut self) {
        self.exit_vr();
        if let Some(session) = self.session.as_mut() {
            session.close_clean();
        }
        self.session = None;
        self.renderer = None;
        self.status_error = None;
        self.modals = ModalState::default();
    }

    pub fn set_vr_wakeup(&mut self, wakeup: WakeupCallback) {
        self.vr_wakeup = Some(wakeup);
    }

    pub fn is_vr_active(&self) -> bool {
        self.vr.is_active()
    }

    pub fn enter_vr(&mut self, gpu: &GpuContext) -> Result<(), String> {
        if self.session.is_none() || self.renderer.is_none() {
            return Err("Open a dataset before entering VR".to_string());
        }
        let port = 8443u16;
        let res = self.vr.start_lan(gpu, port, self.vr_wakeup.clone());
        if res.is_err() {
            self.vr.start_lan(gpu, 0, self.vr_wakeup.clone())?;
        }
        self.needs_repaint = true;
        Ok(())
    }

    pub fn exit_vr(&mut self) {
        if self.vr.is_active() {
            self.vr.stop();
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
            self.vr.stop();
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
        self.panels[idx]
            .target
            .export_png(gpu, dest)
            .map_err(|e| e.to_string())
    }

    pub fn next_repaint_wait(&self, now: Instant) -> Option<Duration> {
        if self.needs_repaint {
            return Some(Duration::from_millis(1));
        }
        self.session
            .as_ref()
            .and_then(|s| s.playback().next_frame_wait(now))
    }

    pub(crate) fn toggle_theme(&mut self) {
        self.config.theme = match self.config.theme {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        self.config.save();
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

        let ctx = ui.ctx().clone();
        if !self.fonts_installed {
            install_fonts(&ctx);
            self.fonts_installed = true;
        }
        if self.theme_applied != Some(self.config.theme) {
            apply_theme(&ctx, self.config.theme);
            self.theme_applied = Some(self.config.theme);
        }

        self.poll_dialogs(gpu);
        let import_active = self.import_wizard.poll();

        if self.session.is_none() {
            self.draw_start_or_import(ui, &ctx, gpu, import_active);
            return;
        }

        if self.vr.is_active() {
            let pal = UiPalette::for_mode(self.config.theme);
            let status = self.vr.status();
            let prefs = self.vr.preferences();
            self.needs_repaint = false;
            match draw_vr_desktop_screen(ui, &status, prefs, &pal) {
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

        let continuous_keys = self.handle_keyboard(&ctx, now, dt);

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

        if let Some(session) = self.session.as_mut() {
            if !session.annotations().recoverable_sessions().is_empty() {
                egui::Window::new("Recover Unsaved Session")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(&ctx, |ui| {
                        let n = session.annotations().recoverable_sessions().len();
                        ui.label(format!("{n} unsaved annotation session(s) found"));
                        ui.horizontal(|ui| {
                            if ui.button("Recover Latest").clicked() {
                                let _ = session.annotations_mut().recover_session(0);
                                session.mark_all_dirty();
                            }
                            if ui.button("Discard").clicked() {
                                let _ = session
                                    .annotations_mut()
                                    .discard_recoverable_and_start_fresh();
                                session.mark_all_dirty();
                            }
                        });
                    });
            }

            let top_frame = egui::Frame::new()
                .fill(pal.surface)
                .inner_margin(egui::Margin::symmetric(8, 2));
            egui::Panel::top("topbar-menu")
                .frame(top_frame)
                .show_separator_line(true)
                .show(ui, |ui| {
                    top_action = show_menu_bar(ui, session, theme_mode);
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
                    draw_sidebar_tabs(ui, &mut self.sidebar_tab, dyn_tab_label, &pal);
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
                                            tracks_action =
                                                show_tracks_panel(ui, session, UiSurface::Desktop);
                                        }
                                    },
                                    SidebarTab::Render => show_render_tab(
                                        ui,
                                        session,
                                        &mut self.config,
                                        UiSurface::Desktop,
                                    ),
                                    SidebarTab::Settings => {
                                        settings_action = show_settings_tab(
                                            ui,
                                            session,
                                            &mut self.config,
                                            now,
                                            UiSurface::Desktop,
                                        );
                                    }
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
                    ui.spacing_mut().item_spacing = Vec2::ZERO;

                    egui::Frame::new()
                        .fill(pal.surface)
                        .inner_margin(egui::Margin::symmetric(8, 2))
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
                        .inner_margin(egui::Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            if let Some(ch_act) = show_channels_bar(ui, session, UiSurface::Desktop)
                            {
                                top_action = Some(ch_act);
                            }
                        });
                    draw_hairline(ui, pal.border);

                    let res = show_viewports(ui, session, tex_ids, now);
                    self.viewports = res.viewports;
                    self.panel_rects = res.panel_rects;
                });
        }

        if let Some(err_msg) = self.status_error.clone() {
            let mut dismiss = false;
            egui::Area::new(egui::Id::unique("viewer-status-error"))
                .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(pal.surface)
                        .stroke(Stroke::new(1.0, pal.error))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.colored_label(pal.error, &err_msg);
                                if icon_button(ui, Icon::Close, 20.0, false, true, "Dismiss")
                                    .clicked()
                                {
                                    dismiss = true;
                                }
                            });
                        });
                });
            if dismiss {
                self.status_error = None;
            }
        }

        self.apply_ui_actions(gpu, top_action, seg_action, tracks_action, settings_action);

        let modal_output = if let Some(session) = self.session.as_mut() {
            show_modals(&ctx, &mut self.modals, session)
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
            if slot.ensure_size(gpu, egui_renderer.as_deref_mut(), sizes[i]) {
                any_resized = true;
            }
        }

        let motion_scale = self
            .session
            .as_ref()
            .map(|s| s.effective_3d_motion_scale(now))
            .unwrap_or(1.0);
        let use_interactive_3d = motion_scale < 0.999;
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
            self.needs_repaint =
                report.needs_repaint || any_resized || switched_res || continuous_keys;
            self.last_report = report;
        }
    }
}
