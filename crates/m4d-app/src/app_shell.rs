use crate::app::{AppUi, SidebarTab};
use crate::dialogs::{DialogChannel, DialogResult};
use crate::drop_zone::{SingleDrop, is_m4d_dir, read_dropped_paths};
use crate::icons::{Icon, icon_button};
use crate::import_state::ImportUiAction;
use crate::import_ui::show_import_wizard;
use crate::resource_ui::resources_popup_id;
use crate::start_ui::{OpenDatasetState, OpenPreviewState, StartAction, show_start_screen};
use crate::tabs::TabContent;
use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, allocate_hover_exact_size, tip_button, tip_interact};
use crate::viewer_bar::TOP_ROW_HEIGHT;
use egui::{CornerRadius, Pos2, Rect, Stroke, TextureId, Vec2};
use m4d_render::{GpuContext, OffscreenTarget};
use m4d_viewer::ViewerSession;

pub(crate) struct PanelTargetSlot {
    pub target: OffscreenTarget,
    pub tex_id: TextureId,
    registered: bool,
}

impl PanelTargetSlot {
    pub(crate) fn new(gpu: &GpuContext, has_depth: bool) -> Result<Self, String> {
        let target = OffscreenTarget::new(gpu, 64, 64, has_depth).map_err(|e| e.to_string())?;
        Ok(Self {
            target,
            tex_id: TextureId::default(),
            registered: false,
        })
    }

    pub(crate) fn ensure_size(
        &mut self,
        gpu: &GpuContext,
        egui_renderer: Option<&mut egui_wgpu::Renderer>,
        size: [u32; 2],
    ) -> bool {
        let max_dim = gpu.capabilities.max_texture_dimension_2d.max(1);
        let w = size[0].clamp(1, max_dim);
        let h = size[1].clamp(1, max_dim);
        let resized = self.target.ensure_size(gpu, w, h).unwrap_or(false);
        let mut newly_registered = false;
        if let Some(renderer) = egui_renderer {
            if !self.registered {
                self.tex_id = renderer.register_native_texture(
                    &gpu.device,
                    self.target.color_view(),
                    wgpu::FilterMode::Linear,
                );
                self.registered = true;
                newly_registered = true;
            } else if resized {
                renderer.update_egui_texture_from_wgpu_texture(
                    &gpu.device,
                    self.target.color_view(),
                    wgpu::FilterMode::Linear,
                    self.tex_id,
                );
            }
        }
        resized || newly_registered
    }
}

impl AppUi {
    pub(crate) fn draw_start_or_import(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        gpu: &GpuContext,
        import_finished: bool,
    ) {
        let overlay_blocking = self.has_blocking_overlay();
        let dropped_paths = if !overlay_blocking {
            read_dropped_paths(ctx)
        } else {
            Vec::new()
        };
        let pal = UiPalette::for_mode(self.config.theme);
        let is_import_open = matches!(
            self.tabs.get(self.active_tab).map(|t| &t.content),
            Some(TabContent::Start { import_wizard, .. }) if import_wizard.open
        );
        if is_import_open {
            let mut import_act = None;
            let mut still_running = false;
            let mut has_pending_warnings = false;
            let mut drop_rects: Vec<(usize, Rect)> = Vec::new();
            let dest_open_in_tab = match self.tabs.get(self.active_tab).map(|t| &t.content) {
                Some(TabContent::Start { import_wizard, .. }) => import_wizard
                    .resolved_destination()
                    .is_some_and(|p| self.is_path_open_in_tabs(&p)),
                _ => false,
            };
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(pal.background)
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(ui, |ui| {
                    ui.add_enabled_ui(!overlay_blocking, |ui| {
                        if let Some(TabContent::Start { import_wizard, .. }) =
                            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                        {
                            import_wizard.set_wakeup(self.bg_wakeup.clone());
                            let (act, rects) =
                                show_import_wizard(ui, import_wizard, dest_open_in_tab);
                            import_act = act;
                            still_running = import_wizard.running.is_some();
                            has_pending_warnings = import_wizard.pending_warnings.is_some();
                            drop_rects = rects;
                        }
                    });
                });
            let wizard_busy = still_running || has_pending_warnings;
            let mut drop_handled = false;
            if !dropped_paths.is_empty() {
                if dropped_paths.len() == 1 && is_m4d_dir(&dropped_paths[0]) {
                    self.request_open_in_new_tab(gpu, &dropped_paths[0]);
                    drop_handled = true;
                } else if dropped_paths.iter().any(|p| is_m4d_dir(p)) {
                    if !wizard_busy
                        && let Some(TabContent::Start { import_wizard, .. }) =
                            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.error = Some("Drop one .m4d dataset at a time".to_string());
                        drop_handled = true;
                    }
                } else if !wizard_busy
                    && let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                {
                    let pointer = ctx.input(|i| i.pointer.latest_pos());
                    let hit_idx = pointer.and_then(|pos| {
                        drop_rects
                            .iter()
                            .find(|(_, r)| r.contains(pos))
                            .map(|(idx, _)| *idx)
                    });
                    let target_idx = hit_idx
                        .or_else(|| {
                            import_wizard
                                .channels
                                .iter()
                                .position(|c| c.source_paths.is_empty())
                        })
                        .unwrap_or(import_wizard.channels.len().saturating_sub(1));
                    import_wizard.set_channel_sources(target_idx, dropped_paths);
                    drop_handled = true;
                }
            }
            let act_ran = import_act.is_some();
            if let Some(act) = import_act {
                let import_start_dir = self
                    .tabs
                    .get(self.active_tab)
                    .and_then(|t| match &t.content {
                        TabContent::Start { import_wizard, .. } => {
                            import_wizard.first_source_parent()
                        }
                        _ => None,
                    })
                    .or_else(|| self.config.last_directory.clone());
                match act {
                    ImportUiAction::PickChannelFiles(row_id) => {
                        self.dialogs.pick_import_files(
                            row_id,
                            import_start_dir.as_deref(),
                            self.dialog_ch.tx.clone(),
                        );
                    }
                    ImportUiAction::PickChannelFolder(row_id) => {
                        self.dialogs.pick_import_source(
                            row_id,
                            import_start_dir.as_deref(),
                            self.dialog_ch.tx.clone(),
                        );
                    }
                    ImportUiAction::PickDestinationDir => {
                        self.dialogs.pick_folder_as(
                            "Choose Destination Directory",
                            self.config.last_directory.as_deref(),
                            self.dialog_ch.tx.clone(),
                            Box::new(DialogResult::PickPackageOutputDir),
                        );
                    }
                    ImportUiAction::OpenPackaged(fin) => {
                        let open_in_new = matches!(
                            self.tabs.get(self.active_tab).map(|t| &t.content),
                            Some(TabContent::ActiveDataset { .. })
                        );
                        if let Err(err) = self.open_package_with_origin(
                            gpu,
                            &fin.path,
                            open_in_new,
                            fin.temp_guard,
                            fin.suggested_save_dir,
                        ) && self.duplicate_notice.is_none()
                        {
                            self.status_error = Some(err);
                        }
                    }
                    ImportUiAction::Close => {
                        if let Some(TabContent::Start { import_wizard, .. }) =
                            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                        {
                            import_wizard.cancel_glass_detect();
                            import_wizard.open = false;
                            import_wizard.finished = None;
                        }
                        self.dialog_ch = DialogChannel::default();
                    }
                }
            }
            draw_status_error_toast(ctx, &pal, &mut self.status_error);
            self.needs_repaint |=
                import_finished || drop_handled || act_ran || self.session.is_some();
            return;
        }

        let drop = SingleDrop::from_paths(dropped_paths);
        let mut drop_handled = false;
        match drop {
            SingleDrop::None => {}
            SingleDrop::Multiple => {
                let msg = "Drop one .m4d dataset at a time".to_string();
                if let Some(TabContent::Start {
                    open_dataset: Some(od),
                    ..
                }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                {
                    od.preview = None;
                    od.error = Some(msg);
                    self.status_error = None;
                } else {
                    self.status_error = Some(msg);
                }
                self.duplicate_notice = None;
                drop_handled = true;
            }
            SingleDrop::Path(dropped) => {
                drop_handled = true;
                if !is_m4d_dir(&dropped) {
                    let msg = "Drop a .m4d dataset folder".to_string();
                    if let Some(TabContent::Start {
                        open_dataset: Some(od),
                        ..
                    }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        od.preview = None;
                        od.error = Some(msg);
                        self.status_error = None;
                    } else {
                        self.status_error = Some(msg);
                    }
                    self.duplicate_notice = None;
                } else if !self.check_and_flag_duplicate(&dropped) {
                    match OpenPreviewState::inspect(dropped) {
                        Ok(prev) => {
                            if let Some(TabContent::Start {
                                open_dataset,
                                import_wizard,
                                ..
                            }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                            {
                                *open_dataset = Some(OpenDatasetState {
                                    preview: Some(Box::new(prev)),
                                    error: None,
                                });
                                import_wizard.open = false;
                            }
                            self.status_error = None;
                            self.duplicate_notice = None;
                        }
                        Err(e) => {
                            if let Some(TabContent::Start {
                                open_dataset: Some(od),
                                ..
                            }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                            {
                                od.preview = None;
                                od.error = Some(e);
                                self.status_error = None;
                            } else {
                                self.status_error = Some(e);
                            }
                            self.duplicate_notice = None;
                        }
                    }
                }
            }
        }

        let gpu_label = format!(
            "{} ({:?})",
            gpu.capabilities.adapter_name, gpu.capabilities.backend
        );
        let mut action = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(pal.background)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ui, |ui| {
                ui.add_enabled_ui(!overlay_blocking, |ui| {
                    if let Some(TabContent::Start { open_dataset, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        action = show_start_screen(
                            ui,
                            &self.config,
                            open_dataset.as_ref(),
                            &gpu_label,
                            self.status_error.as_deref(),
                        );
                    }
                });
            });
        let act_ran = action.is_some();
        if let Some(act) = action {
            match act {
                StartAction::OpenDatasetScreen => {
                    if let Some(TabContent::Start { open_dataset, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        *open_dataset = Some(OpenDatasetState::default());
                    }
                    self.status_error = None;
                    self.duplicate_notice = None;
                }
                StartAction::BrowsePackage => {
                    self.dialogs.open_package(
                        self.config.last_directory.as_deref(),
                        self.dialog_ch.tx.clone(),
                    );
                }
                StartAction::ClearSelectedPackage => {
                    if let Some(TabContent::Start {
                        open_dataset: Some(od),
                        ..
                    }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        od.preview = None;
                        od.error = None;
                    }
                    self.status_error = None;
                    self.duplicate_notice = None;
                }
                StartAction::PreviewPath(path) => {
                    if !self.check_and_flag_duplicate(&path) {
                        match OpenPreviewState::inspect(path) {
                            Ok(prev) => {
                                if let Some(TabContent::Start { open_dataset, .. }) =
                                    self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                                {
                                    *open_dataset = Some(OpenDatasetState {
                                        preview: Some(Box::new(prev)),
                                        error: None,
                                    });
                                }
                                self.status_error = None;
                                self.duplicate_notice = None;
                            }
                            Err(e) => self.status_error = Some(e),
                        }
                    }
                }
                StartAction::LoadPreviewed(path) => {
                    if let Err(err) = self.open_package(gpu, &path)
                        && self.duplicate_notice.is_none()
                    {
                        self.status_error = Some(err);
                    }
                }
                StartAction::RemoveRecent(path) => {
                    self.config.remove_recent(&path);
                }
                StartAction::CancelPreview => {
                    if let Some(TabContent::Start { open_dataset, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        *open_dataset = None;
                    }
                    self.dialog_ch = DialogChannel::default();
                    self.status_error = None;
                    self.duplicate_notice = None;
                }
                StartAction::OpenImport => {
                    if let Some(TabContent::Start {
                        open_dataset,
                        import_wizard,
                    }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        *open_dataset = None;
                        import_wizard.open = true;
                    }
                    egui::Popup::close_id(ctx, resources_popup_id());
                    self.dialog_ch = DialogChannel::default();
                    self.status_error = None;
                    self.duplicate_notice = None;
                }
            }
        }
        self.needs_repaint |= drop_handled || act_ran || self.session.is_some();
    }
}

pub(crate) fn draw_sidebar_tabs(
    ui: &mut egui::Ui,
    active: &mut SidebarTab,
    dyn_label: &str,
    pal: &UiPalette,
) {
    let total_w = ui.available_width().max(90.0);
    let tab_w = total_w / 3.0;
    let tab_h = TOP_ROW_HEIGHT;
    let (bar_rect, _) = allocate_hover_exact_size(ui, Vec2::new(total_w, tab_h));

    let dyn_tip = match dyn_label {
        "Seg" => "Segmentation channel controls",
        "Tracks" => "Tracks channel controls",
        _ => "Intensity channel display controls",
    };
    let tabs = [
        (SidebarTab::Dynamic, dyn_label, dyn_tip),
        (
            SidebarTab::Render,
            "Render",
            "3D view, clipping, and focus view controls",
        ),
        (
            SidebarTab::Settings,
            "Settings",
            "Units, navigation, interpolation, playback, and lighting settings",
        ),
    ];
    for (i, (tab, lbl, tip)) in tabs.into_iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(bar_rect.left() + i as f32 * tab_w, bar_rect.top()),
            Vec2::new(tab_w, tab_h),
        );
        let is_active = *active == tab;
        let ((), resp) = tip_interact(
            ui,
            r,
            ui.scope_id().with(("sidebar-tab", i)),
            InteractiveSense::Click,
            tip,
            |ui, resp| {
                let bg = if is_active {
                    pal.surface
                } else if resp.hovered() {
                    pal.control_hover
                } else {
                    pal.background
                };
                ui.painter().rect_filled(r, 0.0, bg);
                let fg = if is_active || resp.hovered() {
                    pal.text_primary
                } else {
                    pal.text_secondary
                };
                let font = if is_active {
                    egui::FontId::new(12.5, crate::theme::semibold_family())
                } else {
                    egui::FontId::proportional(12.5)
                };
                ui.painter()
                    .text(r.center(), egui::Align2::CENTER_CENTER, lbl, font, fg);
                if is_active {
                    let line = Rect::from_min_max(
                        Pos2::new(r.left(), r.bottom() - 2.0),
                        Pos2::new(r.right(), r.bottom()),
                    );
                    ui.painter().rect_filled(line, 0.0, pal.indicator);
                }
                (
                    (),
                    egui::WidgetInfo::labeled(egui::Role::Tab, ui.is_enabled(), lbl),
                )
            },
        );
        if resp.clicked() {
            *active = tab;
        }
    }
}

pub(crate) fn draw_hairline(ui: &mut egui::Ui, color: egui::Color32) {
    let w = ui.available_width();
    let (rect, _) = allocate_hover_exact_size(ui, Vec2::new(w, 1.0));
    ui.painter().rect_filled(rect, 0.0, color);
}

pub(crate) fn draw_recovery_modal(
    ctx: &egui::Context,
    session: &mut ViewerSession,
    status_error: &mut Option<String>,
    enabled: bool,
) {
    if session.annotations().recoverable_sessions().is_empty() {
        return;
    }
    egui::Window::new("Recover Unsaved Session")
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let recs = session.annotations().recoverable_sessions();
                let n = recs.len();
                let has_rois = recs.iter().any(|r| r.has_rois);
                let msg = if has_rois {
                    format!(
                        "{n} unsaved annotation session(s) found (segmentation / tracks / ROIs)"
                    )
                } else {
                    format!("{n} unsaved annotation session(s) found")
                };
                ui.label(msg);
                ui.horizontal(|ui| {
                    if tip_button(
                        ui,
                        "Recover Latest",
                        "Restore the most recent unsaved annotation session",
                    )
                    .clicked()
                    {
                        match session.annotations_mut().recover_session(0) {
                            Ok(()) => {
                                let init_error = session.annotations_mut().take_init_error();
                                *status_error =
                                    init_error.map(|e| format!("Annotation session error: {e}"));
                                session.mark_all_dirty();
                            }
                            Err(err) => {
                                *status_error = Some(format!("Failed to recover session: {err}"));
                            }
                        }
                    }
                    if tip_button(
                        ui,
                        "Discard",
                        "Discard unsaved recovery sessions and start fresh",
                    )
                    .clicked()
                    {
                        match session
                            .annotations_mut()
                            .discard_recoverable_and_start_fresh()
                        {
                            Ok(()) => {
                                let init_error = session.annotations_mut().take_init_error();
                                *status_error =
                                    init_error.map(|e| format!("Annotation session error: {e}"));
                                session.mark_all_dirty();
                            }
                            Err(err) => {
                                *status_error = Some(format!("Failed to discard session: {err}"));
                            }
                        }
                    }
                });
            });
        });
}

pub(crate) fn draw_status_error_toast(
    ctx: &egui::Context,
    pal: &UiPalette,
    status_error: &mut Option<String>,
) {
    let Some(err_msg) = status_error.clone() else {
        return;
    };
    let mut dismiss = false;
    egui::Area::new(egui::Id::unique("viewer-status-error"))
        .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(pal.surface)
                .stroke(Stroke::new(1.0, pal.error))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(pal.error, &err_msg);
                        if icon_button(ui, Icon::Close, 20.0, false, true, "Dismiss").clicked() {
                            dismiss = true;
                        }
                    });
                });
        });
    if dismiss {
        *status_error = None;
    }
}
