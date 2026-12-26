use crate::config::{AppConfig, ThemeMode};
use crate::drop_zone::path_drop_zone;
use crate::icons::{Icon, icon_button, paint_brand_emblem, paint_icon};
use crate::resource_ui::{
    ResourceViewData, show_resource_popover_button, show_resource_usage_block,
};
use crate::theme::{UiPalette, section_heading, semibold_family, semibold_text};
use crate::widgets::show_memory_controls;
use egui::{CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use m4d_format::{Manifest, PackageReader, PhysicalUnit};
use std::path::PathBuf;

pub struct OpenPreviewState {
    pub path: PathBuf,
    pub manifest: Manifest,
}

impl OpenPreviewState {
    pub fn inspect(path: PathBuf) -> Result<Self, String> {
        let reader = PackageReader::open(&path).map_err(|e| e.to_string())?;
        Ok(Self {
            path,
            manifest: reader.manifest().clone(),
        })
    }
}

#[derive(Default)]
pub struct OpenDatasetState {
    pub preview: Option<Box<OpenPreviewState>>,
    pub error: Option<String>,
}

pub enum StartAction {
    OpenDatasetScreen,
    BrowsePackage,
    ClearSelectedPackage,
    PreviewPath(PathBuf),
    LoadPreviewed(PathBuf),
    RemoveRecent(PathBuf),
    CancelPreview,
    OpenImport,
    ToggleTheme,
}

pub fn show_start_screen(
    ui: &mut egui::Ui,
    config: &mut AppConfig,
    open_dataset: Option<&OpenDatasetState>,
    settings_open: &mut bool,
    gpu_name: &str,
    status_error: Option<&str>,
    resources: &ResourceViewData,
) -> (Option<StartAction>, bool) {
    let mut action = None;
    let mut resource_open = false;
    let pal = UiPalette::from_visuals(ui.visuals());

    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (theme_icon, theme_tip) = match config.theme {
                ThemeMode::Dark => (Icon::Sun, "Switch to light theme"),
                ThemeMode::Light => (Icon::Moon, "Switch to dark theme"),
            };
            if icon_button(ui, theme_icon, 28.0, false, true, theme_tip).clicked() {
                action = Some(StartAction::ToggleTheme);
            }
            let settings_popup_id = ui.make_persistent_id("start-memory-settings");
            let settings_is_open = egui::Popup::is_id_open(ui.ctx(), settings_popup_id);
            let settings_resp = icon_button(
                ui,
                Icon::Settings,
                28.0,
                settings_is_open,
                true,
                "Memory settings",
            );
            let mut settings_shown = false;
            egui::Popup::from_toggle_button_response(&settings_resp)
                .id(settings_popup_id)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    settings_shown = true;
                    let popup_w =
                        360.0_f32.min((ui.ctx().content_rect().width() - 32.0).max(220.0));
                    ui.set_width(popup_w);
                    section_heading(ui, "Memory");
                    ui.add_space(4.0);
                    if show_memory_controls(
                        ui,
                        &mut config.budgets,
                        &mut config.auto_memory,
                        resources.detected_vram,
                    ) {
                        config.save();
                    }
                    ui.add_space(6.0);
                    show_resource_usage_block(ui, resources);
                });
            *settings_open = settings_shown;
            if settings_shown {
                resource_open = true;
            }
            if show_resource_popover_button(ui, "start-resources", resources, 28.0) {
                resource_open = true;
            }
        });
    });

    let avail = ui.available_rect_before_wrap();
    let footer_h = 20.0;
    let footer_gap = 6.0;
    let footer_top = (avail.bottom() - footer_h).clamp(avail.top(), avail.bottom());
    let stage_bottom = (footer_top - footer_gap).max(avail.top());

    if let Some(open_state) = open_dataset {
        let stage_w = avail.width().min(720.0);
        let stage_left = avail.left() + ((avail.width() - stage_w) * 0.5).max(0.0);
        let stage_rect = Rect::from_min_max(
            Pos2::new(
                stage_left,
                avail.top() + 8.0_f32.min((stage_bottom - avail.top()).max(0.0)),
            ),
            Pos2::new(stage_left + stage_w, stage_bottom),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(stage_rect), |ui| {
            ui.set_clip_rect(stage_rect.intersect(ui.clip_rect()));
            ui.set_width(stage_w);
            if let Some(act) = show_open_dataset_screen(ui, open_state, status_error, &pal) {
                action = Some(act);
            }
        });
    } else {
        let stage_avail_h = (stage_bottom - avail.top()).max(0.0);
        let top_pad = 24.0_f32.min(stage_avail_h * 0.06);
        let stage_w = avail.width().min(640.0);
        let stage_left = avail.left() + ((avail.width() - stage_w) * 0.5).max(0.0);
        let stage_rect = Rect::from_min_max(
            Pos2::new(stage_left, (avail.top() + top_pad).min(stage_bottom)),
            Pos2::new(stage_left + stage_w, stage_bottom),
        );

        ui.scope_builder(egui::UiBuilder::new().max_rect(stage_rect), |ui| {
            ui.set_clip_rect(stage_rect.intersect(ui.clip_rect()));
            ui.set_width(stage_w);

            ui.vertical_centered(|ui| {
                let (emblem_rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
                paint_brand_emblem(ui.painter(), emblem_rect, &pal);
                ui.add_space(8.0);
                let mut job = egui::text::LayoutJob::default();
                let font = FontId::new(28.0, semibold_family());
                job.append(
                    "Mirante",
                    0.0,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: pal.text_primary,
                        ..Default::default()
                    },
                );
                job.append(
                    "4D",
                    0.0,
                    egui::TextFormat {
                        font_id: font,
                        color: pal.indicator,
                        ..Default::default()
                    },
                );
                ui.label(job);
            });

            if let Some(err) = status_error {
                ui.add_space(12.0);
                egui::Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0, pal.error))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.colored_label(pal.error, err);
                    });
            }

            ui.add_space(24.0);
            let card_gap = 12.0;
            let card_w = ((stage_w - card_gap) * 0.5).max(160.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = card_gap;
                if action_card(
                    ui,
                    &pal,
                    Icon::Layers,
                    "Set up a new dataset",
                    Vec2::new(card_w, 76.0),
                )
                .clicked()
                {
                    action = Some(StartAction::OpenImport);
                }
                if action_card(
                    ui,
                    &pal,
                    Icon::FolderOpen,
                    "Open a dataset",
                    Vec2::new(card_w, 76.0),
                )
                .clicked()
                {
                    action = Some(StartAction::OpenDatasetScreen);
                }
            });

            if !config.recent_packages.is_empty() {
                let row_h = (ui.text_style_height(&egui::TextStyle::Button)
                    + ui.spacing().button_padding.y * 2.0
                    + 3.0)
                    .max(ui.spacing().interact_size.y)
                    .max(25.0);
                let spacing_y = ui.spacing().item_spacing.y;
                let visible_rows = config.recent_packages.len().min(6) as f32;
                let desired_rows_h =
                    row_h * visible_rows + spacing_y * (visible_rows - 1.0).max(0.0) + 2.0;
                let heading_chrome = 24.0 + 22.0 + 6.0 + 14.0;
                let avail_list_h = (ui.available_height() - heading_chrome).max(0.0);
                if avail_list_h >= row_h {
                    ui.add_space(24.0);
                    section_heading(ui, "Recent datasets");
                    ui.add_space(6.0);
                    let list_h = desired_rows_h.min(avail_list_h);
                    egui::Frame::new()
                        .fill(pal.surface)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("recent-datasets-scroll")
                                .max_height(list_h)
                                .min_scrolled_height(0.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for (idx, path) in config.recent_packages.iter().enumerate() {
                                        ui.push_id(idx, |ui| {
                                            let full_path = path.display().to_string();
                                            let name = path
                                                .file_name()
                                                .map(|n| n.to_string_lossy().into_owned())
                                                .unwrap_or_else(|| full_path.clone());
                                            ui.horizontal(|ui| {
                                                ui.set_min_height(row_h);
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if icon_button(
                                                            ui,
                                                            Icon::Close,
                                                            20.0,
                                                            false,
                                                            true,
                                                            "Remove from recent",
                                                        )
                                                        .clicked()
                                                        {
                                                            action =
                                                                Some(StartAction::RemoveRecent(
                                                                    path.clone(),
                                                                ));
                                                        }
                                                        if ui.small_button("Load").clicked() {
                                                            action =
                                                                Some(StartAction::LoadPreviewed(
                                                                    path.clone(),
                                                                ));
                                                        }
                                                        ui.with_layout(
                                                            egui::Layout::left_to_right(
                                                                egui::Align::Center,
                                                            ),
                                                            |ui| {
                                                                if ui
                                                                    .add(
                                                                        egui::Button::new(&name)
                                                                            .truncate(),
                                                                    )
                                                                    .on_hover_text(&full_path)
                                                                    .clicked()
                                                                {
                                                                    action = Some(
                                                                        StartAction::PreviewPath(
                                                                            path.clone(),
                                                                        ),
                                                                    );
                                                                }
                                                                ui.with_layout(
                                                                    egui::Layout::right_to_left(
                                                                        egui::Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                RichText::new(
                                                                                    &full_path,
                                                                                )
                                                                                .size(11.5)
                                                                                .color(
                                                                                    pal.text_muted,
                                                                                ),
                                                                            )
                                                                            .truncate(),
                                                                        )
                                                                        .on_hover_text(&full_path);
                                                                    },
                                                                );
                                                            },
                                                        );
                                                    },
                                                );
                                            });
                                        });
                                    }
                                });
                        });
                }
            }
        });
    }

    let footer_rect = Rect::from_min_max(Pos2::new(avail.left(), footer_top), avail.max);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(footer_rect)
            .layout(egui::Layout::bottom_up(egui::Align::LEFT)),
        |ui| {
            ui.set_clip_rect(footer_rect.intersect(ui.clip_rect()));
            ui.add(
                egui::Label::new(RichText::new(gpu_name).size(11.0).color(pal.text_muted))
                    .truncate(),
            )
            .on_hover_text(gpu_name);
        },
    );
    (action, resource_open)
}

fn action_card(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    icon: Icon,
    title: &str,
    size: Vec2,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    if ui.is_rect_visible(rect) {
        let bg = if resp.hovered() {
            pal.highlight
        } else {
            pal.surface
        };
        let border = if resp.hovered() {
            pal.indicator
        } else {
            pal.border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            bg,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        let icon_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 18.0, rect.center().y - 14.0),
            Vec2::splat(28.0),
        );
        paint_icon(
            ui.painter(),
            icon_rect,
            icon,
            if resp.hovered() {
                pal.text_primary
            } else {
                pal.indicator
            },
        );
        ui.painter().text(
            Pos2::new(icon_rect.right() + 14.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            title,
            FontId::new(14.5, semibold_family()),
            pal.text_primary,
        );
    }
    resp
}

fn show_open_dataset_screen(
    ui: &mut egui::Ui,
    open_state: &OpenDatasetState,
    status_error: Option<&str>,
    pal: &UiPalette,
) -> Option<StartAction> {
    let mut action = None;
    let stage_w = ui.available_width();

    egui::ScrollArea::vertical()
        .id_salt("open-dataset-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(stage_w);
            ui.horizontal(|ui| {
                ui.label(semibold_text("Open a dataset", 18.0).color(pal.text_primary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Back").clicked() {
                        action = Some(StartAction::CancelPreview);
                    }
                });
            });
            ui.add_space(10.0);

            let drop = path_drop_zone(
                ui,
                "open-dataset-drop-zone",
                pal,
                open_state.preview.as_ref().map(|p| p.path.as_path()),
                "Drop a .m4d dataset here, or click to browse",
                true,
                !ui.is_enabled(),
            );
            if drop.browse_clicked {
                action = Some(StartAction::BrowsePackage);
            } else if drop.clear_clicked {
                action = Some(StartAction::ClearSelectedPackage);
            }

            if let Some(err) = open_state.error.as_deref() {
                ui.add_space(8.0);
                ui.colored_label(pal.error, err);
            }
            if let Some(err) = status_error
                && open_state.error.as_deref() != Some(err)
            {
                ui.add_space(8.0);
                ui.colored_label(pal.error, err);
            }

            if let Some(prev) = &open_state.preview {
                let m = &prev.manifest;
                ui.add_space(12.0);
                egui::Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::Grid::new("preview-meta")
                            .num_columns(2)
                            .spacing([18.0, 6.0])
                            .max_col_width((ui.available_width() - 140.0).max(160.0))
                            .show(ui, |ui| {
                                ui.label(RichText::new("Dataset name").color(pal.text_secondary));
                                ui.add(
                                    egui::Label::new(
                                        semibold_text(&m.dataset_name, 13.5)
                                            .color(pal.text_primary),
                                    )
                                    .wrap(),
                                );
                                ui.end_row();

                                if !m.dataset_description.trim().is_empty() {
                                    ui.label(
                                        RichText::new("Description").color(pal.text_secondary),
                                    );
                                    ui.add(egui::Label::new(&m.dataset_description).wrap());
                                    ui.end_row();
                                }

                                let path_str = prev.path.display().to_string();
                                ui.label(RichText::new("Path").color(pal.text_secondary));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&path_str).size(12.0).color(pal.text_muted),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(&path_str);
                                ui.end_row();

                                ui.label(RichText::new("Dimensions XYZ").color(pal.text_secondary));
                                ui.label(format!(
                                    "{} × {} × {}",
                                    m.dimensions_xyz[0], m.dimensions_xyz[1], m.dimensions_xyz[2]
                                ));
                                ui.end_row();

                                ui.label(RichText::new("Timepoints").color(pal.text_secondary));
                                ui.label(m.timepoint_count.to_string());
                                ui.end_row();

                                ui.label(
                                    RichText::new("Voxel spacing XYZ").color(pal.text_secondary),
                                );
                                ui.label(format_spacing(
                                    m.voxel_spacing_micrometers,
                                    m.preferred_physical_unit,
                                ));
                                ui.end_row();
                            });

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);
                        section_heading(ui, "Channels");
                        ui.add_space(4.0);
                        for ch in &m.channels {
                            ui.horizontal(|ui| {
                                ui.label(&ch.label);
                                ui.label(
                                    RichText::new(format!("Intensity ({})", ch.source_type))
                                        .size(11.5)
                                        .color(pal.text_muted),
                                );
                            });
                        }
                        for seg in &m.packaged_segmentations {
                            ui.horizontal(|ui| {
                                ui.label(&seg.label);
                                ui.label(
                                    RichText::new("Segmentation")
                                        .size(11.5)
                                        .color(pal.text_muted),
                                );
                            });
                        }
                    });

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized(
                            [160.0, 34.0],
                            egui::Button::new(semibold_text("Load dataset", 13.0))
                                .fill(pal.highlight)
                                .stroke(Stroke::new(1.0, pal.indicator)),
                        )
                        .clicked()
                    {
                        action = Some(StartAction::LoadPreviewed(prev.path.clone()));
                    }
                    if ui
                        .add_sized([140.0, 34.0], egui::Button::new("Choose another"))
                        .clicked()
                    {
                        action = Some(StartAction::BrowsePackage);
                    }
                });
            }
        });
    action
}

pub fn format_spacing(spacing_um: Option<[f64; 3]>, unit: Option<PhysicalUnit>) -> String {
    let Some(sp) = spacing_um else {
        return "Unknown".to_string();
    };
    let u = unit.unwrap_or(PhysicalUnit::Micrometer);
    let factor = 1.0 / u.micrometers_per_unit();
    format!(
        "{:.4} × {:.4} × {:.4} {}",
        sp[0] * factor,
        sp[1] * factor,
        sp[2] * factor,
        u.symbol()
    )
}
