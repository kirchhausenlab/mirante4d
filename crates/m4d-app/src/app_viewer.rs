use crate::app::{AppUi, SidebarTab};
use crate::app_shell::{
    draw_hairline, draw_recovery_modal, draw_sidebar_tabs, draw_status_error_toast,
};
use crate::channel_ui::show_channel_panel;
use crate::modals::show_modals;
use crate::readouts_bar::show_readouts_bar;
use crate::render_ui::{show_render_tab, show_settings_tab};
use crate::roi_manager_ui::{RoiManagerAction, show_roi_manager_window};
use crate::roi_plot_ui::{RoiPlotAction, show_roi_plot_window};
use crate::roi_results_ui::{RoiResultsAction, show_roi_results_window};
use crate::seg_ui::show_seg_panel;
use crate::theme::{UiPalette, UiSurface};
use crate::tracks_ui::show_tracks_panel;
use crate::viewer_bar::show_menu_bar;
use crate::viewer_ui::show_viewports;
use egui::Vec2;
use m4d_render::GpuContext;
use m4d_viewer::{ChannelSelection, PanelKind, ViewerCommand};
use std::time::{Duration, Instant};

pub(crate) struct ViewerFrameParams {
    pub now: Instant,
    pub dt: f64,
    pub blocking_overlay: bool,
    pub modal_dismissed_esc: bool,
}

impl AppUi {
    pub(crate) fn draw_viewer_workspace(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        gpu: &GpuContext,
        egui_renderer: Option<&mut egui_wgpu::Renderer>,
        params: ViewerFrameParams,
    ) {
        let ViewerFrameParams {
            now,
            dt,
            blocking_overlay,
            modal_dismissed_esc,
        } = params;
        let continuous_keys = if !blocking_overlay && !modal_dismissed_esc {
            self.handle_keyboard(ctx, now, dt)
        } else {
            false
        };

        let mut top_action = None;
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
        let atlas_slot_capacity = self
            .renderer
            .as_ref()
            .map(|r| r.atlas().layout().capacity())
            .unwrap_or(1024);

        let active_tab_id = self.tabs.get(self.active_tab).map(|t| t.id).unwrap_or(0);
        let active_drag_or_stroke = self.is_active_drag_or_stroke();
        let layout_before = self.session.as_ref().map(|s| s.state().layout);
        let non_recovery_blocking = self.has_blocking_overlay_excluding_recovery();
        let active_is_temp = self.active_tab_is_temporary();
        let mut roi_mgr_action = None;
        let mut roi_res_action = None;
        let mut roi_plot_action = None;
        if let Some(session) = self.session.as_mut() {
            self.roi_interact
                .sync_epoch(active_tab_id, session.state().tool_epoch, session);
            let window_lost_focus = ctx.input(|i| {
                !i.focused
                    || i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::WindowFocused(false)))
            });
            if blocking_overlay || window_lost_focus {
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
                if session.state().focus_roi.draft_bounds.is_some() {
                    session.dispatch(ViewerCommand::CancelFocusRoiDraft);
                }
                if session.state().is_interacting {
                    session.dispatch(ViewerCommand::SetInteracting(false));
                }
                if ctx.input(|i| i.pointer.primary_down()) {
                    self.roi_interact.esc_canceled_press = true;
                }
            }
            draw_recovery_modal(ctx, session, &mut self.status_error, !non_recovery_blocking);

            let top_frame = egui::Frame::new()
                .fill(pal.surface)
                .inner_margin(egui::Margin::symmetric(8, 3));
            egui::Panel::top("topbar-menu")
                .frame(top_frame)
                .show_separator_line(true)
                .show(ui, |ui| {
                    ui.add_enabled_ui(!blocking_overlay, |ui| {
                        top_action = show_menu_bar(
                            ui,
                            session,
                            &self.last_report,
                            active_tab_id,
                            active_is_temp,
                        );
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
                                                seg_action = show_seg_panel(
                                                    ui,
                                                    session,
                                                    active_drag_or_stroke,
                                                    UiSurface::Desktop,
                                                );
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
                                            show_settings_tab(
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

                        let res = show_viewports(
                            ui,
                            session,
                            &mut self.roi_interact,
                            tex_ids,
                            atlas_slot_capacity,
                            gpu.capabilities.max_texture_dimension_2d.max(1),
                            now,
                        );
                        self.viewports = res.viewports;
                        self.panel_rects = res.panel_rects;
                        self.last_pixels_per_point = res.pixels_per_point;
                        if let Some(err) = res.status_error {
                            self.status_error = Some(err);
                        }
                    });
                });

            roi_mgr_action = show_roi_manager_window(
                ctx,
                &mut self.roi_manager_open,
                session,
                !blocking_overlay,
            );
            roi_res_action = show_roi_results_window(
                ctx,
                &mut self.roi_results_open,
                session,
                !blocking_overlay,
            );
            roi_plot_action =
                show_roi_plot_window(ctx, &mut self.roi_plot, session, !blocking_overlay);
            if self.roi_interact.plot_hover_world != self.roi_plot.hovered_line_world {
                self.roi_interact.plot_hover_world = self.roi_plot.hovered_line_world;
                self.needs_repaint = true;
            }
        }
        draw_status_error_toast(ctx, &pal, &mut self.status_error);

        self.apply_roi_window_actions(roi_mgr_action, roi_res_action, roi_plot_action);
        self.apply_ui_actions(gpu, top_action, seg_action, tracks_action);

        if self.vr.is_active() {
            return;
        }

        let modal_output = if let Some(session) = self.session.as_mut() {
            let prev_cfg = session.annotations().measure_config.clone();
            let out = show_modals(ctx, &mut self.modals, session, &mut self.status_error);
            if session.annotations().measure_config != prev_cfg {
                self.config.measure_config = session.annotations().measure_config.clone();
                self.config.save();
            }
            out
        } else {
            return;
        };
        self.apply_modal_output(modal_output);

        if self.session.is_none() {
            return;
        }

        self.render_viewer_panels(ctx, gpu, egui_renderer, now, layout_before, continuous_keys);
    }

    fn render_viewer_panels(
        &mut self,
        ctx: &egui::Context,
        gpu: &GpuContext,
        mut egui_renderer: Option<&mut egui_wgpu::Renderer>,
        now: Instant,
        layout_before: Option<m4d_viewer::LayoutMode>,
        continuous_keys: bool,
    ) {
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

        let max_tex_dim = gpu.capabilities.max_texture_dimension_2d.max(1);
        let ppp = self.last_pixels_per_point.clamp(0.5, 8.0);
        let in_hardswap = self
            .session
            .as_ref()
            .is_some_and(|s| s.published().is_none());
        let motion_factor = self
            .session
            .as_ref()
            .map(|s| s.effective_3d_motion_scale_for_dpi(now, ppp))
            .unwrap_or(1.0);
        let use_interactive_3d = if in_hardswap {
            self.vol3d_showing_interactive
        } else {
            motion_factor < 0.999 && self.viewports.vol3d[0] > 0 && self.viewports.vol3d[1] > 0
        };
        if use_interactive_3d && !in_hardswap {
            let iw = ((self.viewports.vol3d[0] as f32 * motion_factor).round() as u32)
                .clamp(1, max_tex_dim);
            let ih = ((self.viewports.vol3d[1] as f32 * motion_factor).round() as u32)
                .clamp(1, max_tex_dim);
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
            self.needs_repaint |= report.immediate_repaint
                || any_resized
                || switched_res
                || continuous_keys
                || layout_changed;
            self.last_report = report;
        }
    }

    fn apply_roi_window_actions(
        &mut self,
        mgr: Option<RoiManagerAction>,
        res: Option<RoiResultsAction>,
        plot: Option<RoiPlotAction>,
    ) {
        if let Some(a) = mgr {
            match a {
                RoiManagerAction::ConfirmClearAll => {
                    self.modals.confirm = Some(crate::modals::ConfirmAction::ClearAllRois);
                }
                RoiManagerAction::MeasureActive => {
                    if let Some(s) = self.session.as_mut()
                        && s.start_measure_active_roi(false)
                    {
                        self.roi_results_open = true;
                    }
                }
                RoiManagerAction::MultiMeasure => {
                    if let Some(s) = self.session.as_mut()
                        && s.start_measure_all_rois(true, true)
                    {
                        self.roi_results_open = true;
                    }
                }
                RoiManagerAction::OpenPlotProfile => {
                    self.open_line_profile_window();
                }
                RoiManagerAction::Error(err) => self.status_error = Some(err),
            }
            self.needs_repaint = true;
        }
        if let Some(a) = res {
            match a {
                RoiResultsAction::ExportCsv => {
                    let ds = self
                        .session
                        .as_ref()
                        .map(|s| s.manifest().dataset_name.clone())
                        .unwrap_or_else(|| "mirante4d".to_string());
                    self.dialogs.save_file_as(
                        "Export Results CSV",
                        &["csv"],
                        self.config.last_directory.as_deref(),
                        &format!("{ds}_results.csv"),
                        self.dialog_ch.tx.clone(),
                        Box::new(crate::dialogs::DialogResult::ExportResultsCsv),
                    );
                }
                RoiResultsAction::PlotOverT => {
                    if let Some(s) = self.session.as_mut() {
                        self.roi_plot.mode = crate::roi_plot_ui::RoiPlotMode::TimeSeries;
                        self.roi_plot.time_series = s.build_time_series_plot(self.roi_plot.metric);
                        self.roi_plot.open = true;
                    }
                }
                RoiResultsAction::OpenSetMeasurements => {
                    self.modals.set_measurements_open = true;
                }
            }
            self.needs_repaint = true;
        }
        if let Some(plot) = plot {
            match plot {
                RoiPlotAction::ExportCsv => {
                    let ds = self
                        .session
                        .as_ref()
                        .map(|s| s.manifest().dataset_name.clone())
                        .unwrap_or_else(|| "mirante4d".to_string());
                    self.dialogs.save_file_as(
                        "Export Plot CSV",
                        &["csv"],
                        self.config.last_directory.as_deref(),
                        &format!("{ds}_plot.csv"),
                        self.dialog_ch.tx.clone(),
                        Box::new(crate::dialogs::DialogResult::ExportPlotCsv),
                    );
                }
            }
            self.needs_repaint = true;
        }
    }

    pub(crate) fn open_line_profile_window(&mut self) {
        if let Some(s) = self.session.as_mut()
            && matches!(
                s.annotations().active_roi().map(|a| a.shape),
                Some(m4d_annotations::RoiShape::Line { .. })
            )
        {
            self.roi_plot.mode = crate::roi_plot_ui::RoiPlotMode::LineProfile;
            self.roi_plot.open = true;
            if s.request_active_line_profile() {
                self.roi_plot.last_live_shape = s.annotations().active_roi().map(|a| a.shape);
                self.roi_plot.last_live_t = Some(s.displayed_timepoint());
                self.roi_plot.last_live_ch = Some(s.state().active_channel);
                self.roi_plot.last_live_all_ch =
                    s.annotations().measure_config.measure_all_channels;
            }
            self.needs_repaint = true;
        }
    }
}
