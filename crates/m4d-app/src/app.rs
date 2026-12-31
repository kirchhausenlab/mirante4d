use crate::app_shell::PanelTargetSlot;
use crate::app_viewer::ViewerFrameParams;
use crate::close_modal::show_unsaved_work_modal;
use crate::config::{AppConfig, ThemeMode};
use crate::dialogs::{DialogChannel, DialogProvider, NativeDialogProvider};
use crate::drop_zone::{SingleDrop, is_m4d_dir, paint_viewer_drop_overlay, read_single_drop};
use crate::modals::ModalState;
use crate::resource_ui::{ResourceViewData, resources_popup_id};
use crate::roi_interact_state::RoiInteractState;
use crate::roi_plot_ui::RoiPlotState;
use crate::tab_modals::{show_duplicate_notice, show_tab_confirm_modal};
use crate::tabs::{DuplicateNotice, TabConfirmModal, TabConfirmReason, TabContent, TabEntry};
use crate::temp_save::{RunningDatasetSave, SaveDatasetModal};
use crate::theme::{UiPalette, apply_theme, install_fonts};
use crate::vr_desktop_ui::{VrDesktopAction, draw_vr_desktop_screen};
use crate::vr_ui::{VrMenuTab, draw_vr_in_headset_menu};
use egui::Rect;
use m4d_format::telemetry::{GpuAdapterMatch, TelemetryMonitor};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{
    ActiveTool, FrameReport, MemoryBudgets, PanelKind, PanelViewports, ViewerCommand, ViewerSession,
};
use m4d_vr::{VrController, WakeupCallback};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Dynamic,
    Render,
    Settings,
}

pub struct AppUi {
    pub config: AppConfig,
    pub(crate) dialogs: Arc<dyn DialogProvider>,
    pub(crate) dialog_ch: DialogChannel,
    pub(crate) running_dataset_save: Option<RunningDatasetSave>,
    pub(crate) session: Option<ViewerSession>,
    pub(crate) renderer: Option<VolumeRenderer>,
    pub(crate) tabs: Vec<TabEntry>,
    pub(crate) active_tab: usize,
    pub(crate) next_tab_id: u64,
    pub(crate) tab_confirm: Option<TabConfirmModal>,
    pub(crate) save_dataset_modal: Option<SaveDatasetModal>,
    pub(crate) next_save_modal_id: u64,
    pub(crate) duplicate_notice: Option<DuplicateNotice>,
    pub(crate) panels: [PanelTargetSlot; 4],
    pub(crate) vol3d_interactive: PanelTargetSlot,
    pub(crate) vol3d_showing_interactive: bool,
    pub(crate) viewports: PanelViewports,
    pub(crate) panel_rects: [Option<Rect>; 4],
    pub(crate) last_report: FrameReport,
    pub(crate) status_error: Option<String>,
    pub(crate) sidebar_tab: SidebarTab,
    pub(crate) sidebar_clamped: bool,
    pub(crate) vr_menu_tab: VrMenuTab,
    pub(crate) roi_interact: RoiInteractState,
    pub(crate) roi_manager_open: bool,
    pub(crate) roi_results_open: bool,
    pub(crate) roi_plot: RoiPlotState,
    pub(crate) modals: ModalState,
    fonts_installed: bool,
    theme_applied: Option<ThemeMode>,
    last_frame_instant: Option<Instant>,
    pub(crate) vr: VrController,
    vr_wakeup: Option<WakeupCallback>,
    pub(crate) bg_wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) last_pixels_per_point: f32,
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
        let vr_prefs = config.vr_prefs;
        Ok(Self {
            config,
            dialogs,
            dialog_ch: DialogChannel::default(),
            running_dataset_save: None,
            session: None,
            renderer: None,
            tabs: vec![TabEntry::new_start(1)],
            active_tab: 0,
            next_tab_id: 2,
            tab_confirm: None,
            save_dataset_modal: None,
            next_save_modal_id: 1,
            duplicate_notice: None,
            panels,
            vol3d_interactive,
            vol3d_showing_interactive: false,
            viewports: PanelViewports::default(),
            panel_rects: [None; 4],
            last_report: FrameReport::default(),
            status_error: None,
            sidebar_tab: SidebarTab::Dynamic,
            sidebar_clamped: false,
            vr_menu_tab: VrMenuTab::Channel,
            roi_interact: RoiInteractState::default(),
            roi_manager_open: false,
            roi_results_open: false,
            roi_plot: RoiPlotState::default(),
            modals: ModalState::default(),
            fonts_installed: false,
            theme_applied: None,
            last_frame_instant: None,
            vr: VrController::new(vr_prefs),
            vr_wakeup: None,
            bg_wakeup: None,
            last_pixels_per_point: 1.0,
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

    pub fn has_pending_residency_work(&self) -> bool {
        self.session.is_some() && self.last_report.residency_pending
    }

    pub fn set_background_wakeup(&mut self, wakeup: Arc<dyn Fn() + Send + Sync>) {
        self.bg_wakeup = Some(Arc::clone(&wakeup));
        if let Some(session) = self.session.as_mut() {
            session.set_wakeup(Some(wakeup));
        }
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
        self.needs_repaint = true;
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

    pub(crate) fn has_blocking_overlay_excluding_recovery(&self) -> bool {
        self.tab_confirm.is_some()
            || self.save_dataset_modal.is_some()
            || self.running_dataset_save.is_some()
            || self.modals.has_blocking_modal()
    }

    pub(crate) fn has_blocking_overlay(&self) -> bool {
        let has_recovery = self
            .session
            .as_ref()
            .is_some_and(|s| !s.annotations().recoverable_sessions().is_empty());
        self.has_blocking_overlay_excluding_recovery() || has_recovery
    }

    pub fn enter_vr(&mut self, gpu: &GpuContext) -> Result<(), String> {
        if self.session.is_none() || self.renderer.is_none() {
            return Err("Open a dataset before entering VR".to_string());
        }
        if self.has_blocking_overlay() {
            return Err("Dismiss open dialogs before entering VR".to_string());
        }
        let was_vr_active = self.vr.is_active();
        self.vr.stop(self.session.as_mut());
        if was_vr_active && let Some(session) = self.session.as_mut() {
            session.invalidate_rendered_targets();
        }
        let port = 8443u16;
        let res = self.vr.start_lan(gpu, port, self.vr_wakeup.clone());
        if res.is_err() {
            self.vr.start_lan(gpu, 0, self.vr_wakeup.clone())?;
        }
        self.dialog_ch = DialogChannel::default();
        self.modals = ModalState::default();
        self.duplicate_notice = None;
        if let Some(session) = self.session.as_mut() {
            self.roi_interact.cancel_all(session);
            if session.annotations().has_active_seg_stroke() {
                let _ = session.annotations_mut().finish_seg_stroke(true);
                session.mark_all_dirty();
            }
            if session
                .annotations_mut()
                .drag_track_override
                .take()
                .is_some()
            {
                session.mark_all_dirty();
            }
            if session.state().active_tool == ActiveTool::FocusBox {
                session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
            } else if session.state().focus_roi.draft_bounds.is_some() {
                session.dispatch(ViewerCommand::CommitFocusRoiBounds);
            }
            if session.state().is_interacting {
                session.dispatch(ViewerCommand::SetInteracting(false));
            }
            if session.state().has_rotation_drag_latch() {
                session.dispatch(ViewerCommand::EndNavigationDrag);
            }
        }
        self.roi_interact.clear_all();
        self.needs_repaint = true;
        Ok(())
    }

    pub fn exit_vr(&mut self) {
        if self.vr.is_active() {
            self.vr.stop(self.session.as_mut());
            if let Some(session) = self.session.as_mut() {
                session.invalidate_rendered_targets();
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
        let prev_prefs = self.vr.preferences();
        let config = &mut self.config;
        let vr_menu_tab = &mut self.vr_menu_tab;
        let outcome = self
            .vr
            .tick_with_ui(gpu, session, renderer, now, |ui, sess, actions| {
                draw_vr_in_headset_menu(ui, sess, config, vr_menu_tab, actions, now);
            });
        let cur_prefs = self.vr.preferences();
        if cur_prefs != prev_prefs && cur_prefs != self.config.vr_prefs {
            self.config.vr_prefs = cur_prefs;
            self.config.save();
        }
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
            return Some(Duration::ZERO);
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
        let residency_wait = self
            .has_pending_residency_work()
            .then_some(Duration::from_millis(16));
        let seg_job_wait = self
            .session
            .as_ref()
            .is_some_and(|s| s.annotations().is_seg_job_running())
            .then_some(Duration::from_millis(33));
        let roi_job_wait = self
            .session
            .as_ref()
            .is_some_and(|s| {
                s.annotations().is_measure_running() || s.annotations().is_live_profile_pending()
            })
            .then_some(Duration::from_millis(33));
        let import_wait = self
            .active_tab_is_preprocessing()
            .then_some(Duration::from_millis(33));
        let glass_detect_wait = matches!(
            self.tabs.get(self.active_tab).map(|t| &t.content),
            Some(TabContent::Start { import_wizard, .. }) if import_wizard.is_detecting_glass()
        )
        .then_some(Duration::from_millis(33));
        let save_wait = self
            .running_dataset_save
            .is_some()
            .then_some(Duration::from_millis(33));
        let telemetry_wait = if self.telemetry_visible {
            if self.telemetry.snapshot().system_ram_total_bytes == 0 {
                Some(Duration::from_millis(50))
            } else {
                Some(Duration::from_secs(1))
            }
        } else {
            None
        };
        [
            playback_wait,
            motion_wait,
            track_pulse_wait,
            residency_wait,
            seg_job_wait,
            roi_job_wait,
            import_wait,
            glass_detect_wait,
            save_wait,
            telemetry_wait,
        ]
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
        self.needs_repaint = true;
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
        egui_renderer: Option<&mut egui_wgpu::Renderer>,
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
        if self.poll_running_dataset_save(gpu) {
            self.needs_repaint = true;
        }
        let import_finished = match self.tabs.get_mut(self.active_tab).map(|t| &mut t.content) {
            Some(TabContent::Start { import_wizard, .. }) => import_wizard.poll(),
            _ => false,
        };
        let job_was_running = self
            .session
            .as_ref()
            .is_some_and(|s| s.annotations().is_seg_job_running());
        if !self.vr.is_active()
            && let Some(session) = self.session.as_mut()
        {
            if session.annotations_mut().poll_pending_seg_job() {
                session.mark_all_dirty();
            }
            if session.poll_pending_measure_job() {
                self.needs_repaint = true;
            }
        }
        let job_finished = job_was_running
            && self
                .session
                .as_ref()
                .is_none_or(|s| !s.annotations().is_seg_job_running());
        if job_finished {
            self.needs_repaint = true;
        }
        self.prune_stale_tab_confirm(gpu);

        if !self.has_blocking_overlay() {
            let auto_finished = match self.tabs.get_mut(self.active_tab).map(|t| &mut t.content) {
                Some(TabContent::Start { import_wizard, .. })
                    if import_wizard.open
                        && import_wizard.finished.as_ref().is_some_and(|f| f.auto_open) =>
                {
                    import_wizard.finished.take()
                }
                _ => None,
            };
            if let Some(fin) = auto_finished {
                if let Err(err) = self.open_package_with_origin(
                    gpu,
                    &fin.path,
                    false,
                    fin.temp_guard,
                    fin.suggested_save_dir,
                ) && let Some(TabContent::Start { import_wizard, .. }) =
                    self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                {
                    import_wizard.error = Some(err);
                }
                self.needs_repaint = true;
            }
        }

        let pal = UiPalette::for_mode(self.config.theme);
        let save_overlay_active = self.show_dataset_save_overlays(&ctx, gpu, &pal);
        let mut tab_modal_dismissed_esc = false;
        if !save_overlay_active {
            if let Some(conf) = self.tab_confirm.clone()
                && conf.reason == TabConfirmReason::UnsavedWork
            {
                let summaries = self.unsaved_summaries_for_op(&conf.op);
                if summaries.is_empty() {
                    self.prune_stale_tab_confirm(gpu);
                } else if let Some(act) = show_unsaved_work_modal(&ctx, &conf.op, &summaries, &pal)
                {
                    if matches!(act, crate::close_modal::UnsavedModalAction::Cancel) {
                        tab_modal_dismissed_esc = true;
                    }
                    self.handle_unsaved_modal_action(gpu, conf.op, act);
                }
            } else {
                let (confirmed_modal, dismissed) =
                    show_tab_confirm_modal(&ctx, &mut self.tab_confirm);
                tab_modal_dismissed_esc = dismissed;
                if let Some(conf) = confirmed_modal {
                    self.execute_pending_tab_op(gpu, conf);
                }
            }
        }
        let viewer_modal_dismissed_esc =
            if !save_overlay_active && !tab_modal_dismissed_esc && !self.vr.is_active() {
                self.modals.dismiss_blocking_on_escape(&ctx)
            } else {
                false
            };
        let mut modal_dismissed_esc =
            save_overlay_active || tab_modal_dismissed_esc || viewer_modal_dismissed_esc;
        if modal_dismissed_esc {
            self.needs_repaint = true;
        }
        let blocking_overlay = self.has_blocking_overlay();

        let active_drag_or_stroke = self.is_active_drag_or_stroke();
        if !self.vr.is_active()
            && !blocking_overlay
            && !active_drag_or_stroke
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

        let blocking_overlay = self.has_blocking_overlay();
        if self.vr.is_active() || blocking_overlay {
            egui::Popup::close_id(&ctx, resources_popup_id());
        }

        let (mut telemetry_open, pending_toggle_theme) = if !self.vr.is_active() {
            self.draw_dataset_tab_bar(ui, gpu, blocking_overlay, &pal, &mut modal_dismissed_esc)
        } else {
            (false, false)
        };

        let blocking_overlay = self.has_blocking_overlay();
        if blocking_overlay {
            egui::Popup::close_id(&ctx, resources_popup_id());
            telemetry_open = false;
        }
        self.telemetry_visible = telemetry_open;
        self.telemetry.set_active(telemetry_open);

        if !blocking_overlay
            && let Some(switch_id) = show_duplicate_notice(&ctx, &mut self.duplicate_notice, &pal)
            && let Some(switch_idx) = self.find_tab_index_by_id(switch_id)
        {
            self.request_switch_tab(gpu, switch_idx);
        }

        if self.session.is_none() {
            self.draw_start_or_import(ui, &ctx, gpu, import_finished);
        } else if self.vr.is_active() {
            let pal = UiPalette::for_mode(self.config.theme);
            let status = self.vr.status();
            let prefs = self.vr.preferences();
            let mut vr_action = VrDesktopAction::None;
            ui.add_enabled_ui(!blocking_overlay, |ui| {
                vr_action = draw_vr_desktop_screen(ui, &status, prefs, &pal);
            });
            match vr_action {
                VrDesktopAction::None => {}
                VrDesktopAction::ReturnToDesktop => {
                    self.exit_vr();
                }
                VrDesktopAction::RetryFault => {
                    if self.vr.recover_from_fault() {
                        self.needs_repaint = true;
                    }
                }
                VrDesktopAction::UpdatePrefs(new_prefs) => {
                    self.vr.set_preferences(new_prefs);
                    let persisted = self.vr.preferences();
                    if self.config.vr_prefs != persisted {
                        self.config.vr_prefs = persisted;
                        self.config.save();
                    }
                    self.needs_repaint = true;
                }
            }
        } else {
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

            self.draw_viewer_workspace(
                ui,
                &ctx,
                gpu,
                egui_renderer,
                ViewerFrameParams {
                    now,
                    dt,
                    blocking_overlay,
                    modal_dismissed_esc,
                },
            );
        }

        if pending_toggle_theme {
            self.toggle_theme();
        }
    }

    pub(crate) fn is_active_drag_or_stroke(&self) -> bool {
        self.roi_interact.is_dragging()
            || self.session.as_ref().is_some_and(|s| {
                s.annotations().has_active_seg_stroke()
                    || s.annotations().drag_track_override.is_some()
            })
    }
}
