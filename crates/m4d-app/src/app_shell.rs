use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogResult;
use crate::import_state::ImportUiAction;
use crate::import_ui::show_import_wizard;
use crate::start_ui::{OpenPreviewState, StartAction, detect_dropped_package, show_start_screen};
use crate::tabs::TabContent;
use crate::theme::UiPalette;
use egui::{Pos2, Rect, Sense, Stroke, TextureId, Vec2};
use m4d_render::{GpuContext, OffscreenTarget};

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
        let w = size[0].max(1);
        let h = size[1].max(1);
        let resized = self.target.ensure_size(gpu, w, h).unwrap_or(false);
        if let Some(renderer) = egui_renderer {
            if !self.registered {
                self.tex_id = renderer.register_native_texture(
                    &gpu.device,
                    self.target.color_view(),
                    wgpu::FilterMode::Linear,
                );
                self.registered = true;
            } else if resized {
                renderer.update_egui_texture_from_wgpu_texture(
                    &gpu.device,
                    self.target.color_view(),
                    wgpu::FilterMode::Linear,
                    self.tex_id,
                );
            }
        }
        resized
    }
}

impl AppUi {
    pub(crate) fn draw_start_or_import(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        gpu: &GpuContext,
        import_active: bool,
    ) {
        if let Some(dropped) = detect_dropped_package(ctx) {
            if self.active_tab_is_preprocessing() {
                self.request_open_in_new_tab(gpu, &dropped);
            } else if !self.check_and_flag_duplicate(&dropped) {
                match OpenPreviewState::inspect(dropped) {
                    Ok(prev) => {
                        if let Some(TabContent::Start {
                            open_preview,
                            import_wizard,
                            ..
                        }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                        {
                            *open_preview = Some(prev);
                            import_wizard.open = false;
                        }
                        self.status_error = None;
                    }
                    Err(e) => self.status_error = Some(e),
                }
            }
        }
        let pal = UiPalette::for_mode(self.config.theme);
        let resources = self.resource_view_data(gpu);
        let is_import_open = matches!(
            self.tabs.get(self.active_tab).map(|t| &t.content),
            Some(TabContent::Start { import_wizard, .. }) if import_wizard.open
        );
        if is_import_open {
            let mut import_act = None;
            let mut res_open = false;
            let mut still_running = false;
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(pal.background)
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(ui, |ui| {
                    if let Some(TabContent::Start {
                        import_wizard,
                        settings_open,
                        ..
                    }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        let (act, ro) = show_import_wizard(
                            ui,
                            import_wizard,
                            &mut self.config,
                            settings_open,
                            &resources,
                        );
                        import_act = act;
                        res_open = ro;
                        still_running = import_wizard.running.is_some();
                    }
                });
            self.telemetry_visible = res_open;
            self.telemetry.set_active(res_open);
            if let Some(act) = import_act {
                match act {
                    ImportUiAction::PickChannelFile(idx) => {
                        self.dialogs.pick_import_file(
                            idx,
                            self.config.last_directory.as_deref(),
                            self.dialog_ch.tx.clone(),
                        );
                    }
                    ImportUiAction::PickChannelFolder(idx) => {
                        self.dialogs.pick_import_source(
                            idx,
                            self.config.last_directory.as_deref(),
                            self.dialog_ch.tx.clone(),
                        );
                    }
                    ImportUiAction::PickDestinationDir => {
                        self.dialogs.pick_folder_as(
                            "Choose Destination Directory",
                            self.config.last_directory.as_deref(),
                            self.dialog_ch.tx.clone(),
                            DialogResult::PickPackageOutputDir,
                        );
                    }
                    ImportUiAction::OpenPackaged(path) => {
                        if let Some(TabContent::Start { import_wizard, .. }) =
                            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                        {
                            import_wizard.open = false;
                        }
                        if let Err(err) = self.open_package(gpu, &path)
                            && self.duplicate_notice.is_none()
                        {
                            self.status_error = Some(err);
                        }
                    }
                    ImportUiAction::ToggleTheme => {
                        self.toggle_theme();
                    }
                    ImportUiAction::Close => {
                        if let Some(TabContent::Start { import_wizard, .. }) =
                            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                        {
                            import_wizard.open = false;
                        }
                    }
                }
            }
            self.needs_repaint = import_active || still_running;
            return;
        }

        let gpu_label = format!(
            "{} ({:?})",
            gpu.capabilities.adapter_name, gpu.capabilities.backend
        );
        let mut action = None;
        let mut res_open = false;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(pal.background)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ui, |ui| {
                if let Some(TabContent::Start {
                    open_preview,
                    settings_open,
                    ..
                }) = self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                {
                    let (act, ro) = show_start_screen(
                        ui,
                        &mut self.config,
                        open_preview.as_ref(),
                        settings_open,
                        &gpu_label,
                        self.status_error.as_deref(),
                        &resources,
                    );
                    action = act;
                    res_open = ro;
                }
            });
        self.telemetry_visible = res_open;
        self.telemetry.set_active(res_open);
        if let Some(act) = action {
            match act {
                StartAction::OpenDialog => {
                    self.dialogs.open_package(
                        self.config.last_directory.as_deref(),
                        self.dialog_ch.tx.clone(),
                    );
                }
                StartAction::PreviewPath(path) => {
                    if !self.check_and_flag_duplicate(&path) {
                        match OpenPreviewState::inspect(path) {
                            Ok(prev) => {
                                if let Some(TabContent::Start { open_preview, .. }) =
                                    self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                                {
                                    *open_preview = Some(prev);
                                }
                                self.status_error = None;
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
                StartAction::CancelPreview => {
                    if let Some(TabContent::Start { open_preview, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        *open_preview = None;
                    }
                }
                StartAction::OpenImport => {
                    if let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.open = true;
                    }
                    self.status_error = None;
                }
                StartAction::ToggleTheme => {
                    self.toggle_theme();
                }
            }
        }
        self.needs_repaint = false;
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
    let tab_h = 34.0;
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, tab_h), Sense::hover());

    let tabs = [
        (SidebarTab::Dynamic, dyn_label),
        (SidebarTab::Render, "Render"),
        (SidebarTab::Settings, "Settings"),
    ];
    for (i, (tab, lbl)) in tabs.into_iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(bar_rect.left() + i as f32 * tab_w, bar_rect.top()),
            Vec2::new(tab_w, tab_h),
        );
        let resp = ui.interact(r, ui.scope_id().with(("sidebar-tab", i)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, true, lbl));
        let is_active = *active == tab;
        let bg = if is_active {
            pal.surface
        } else if resp.hovered() {
            pal.control_hover
        } else {
            pal.background
        };
        ui.painter().rect_filled(r, 0.0, bg);
        let fg = if is_active {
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
        } else {
            ui.painter().line_segment(
                [
                    Pos2::new(r.left(), r.bottom()),
                    Pos2::new(r.right(), r.bottom()),
                ],
                Stroke::new(1.0, pal.border),
            );
        }
        if resp.clicked() {
            *active = tab;
        }
    }
}

pub(crate) fn draw_hairline(ui: &mut egui::Ui, color: egui::Color32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color);
}
