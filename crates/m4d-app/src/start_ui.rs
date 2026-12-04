use crate::config::{AppConfig, ThemeMode};
use crate::icons::{Icon, icon_button, paint_brand_emblem, paint_icon};
use crate::resource_ui::{
    ResourceViewData, show_resource_popover_button, show_resource_usage_block,
};
use crate::theme::{UiPalette, section_heading, semibold_family, semibold_text};
use crate::widgets::show_memory_controls;
use egui::{CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use m4d_format::{Manifest, PackageReader, PhysicalUnit};
use std::path::{Path, PathBuf};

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

pub enum StartAction {
    OpenDialog,
    PreviewPath(PathBuf),
    LoadPreviewed(PathBuf),
    CancelPreview,
    OpenImport,
    ToggleTheme,
}

pub fn show_start_screen(
    ui: &mut egui::Ui,
    config: &mut AppConfig,
    preview: Option<&OpenPreviewState>,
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
            if icon_button(
                ui,
                Icon::Settings,
                28.0,
                *settings_open,
                true,
                "Memory settings",
            )
            .clicked()
            {
                *settings_open = !*settings_open;
            }
            resource_open = show_resource_popover_button(ui, "start-resources", resources, 28.0);
        });
    });

    if *settings_open {
        resource_open = true;
        let max_w = ui.available_width().min(420.0);
        ui.horizontal(|ui| {
            let pad = (ui.available_width() - max_w).max(0.0);
            if pad > 0.0 {
                ui.add_space(pad);
            }
            egui::Frame::new()
                .fill(pal.surface)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width((max_w - 26.0).max(200.0));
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
        });
        ui.add_space(8.0);
    }

    if let Some(prev) = preview {
        if let Some(act) = show_open_preview(ui, prev, status_error, &pal) {
            action = Some(act);
        }
        return (action, resource_open);
    }

    let stage_w = ui.available_width().min(640.0);
    let side_pad = ((ui.available_width() - stage_w) * 0.5).max(0.0);

    ui.add_space(28.0);
    ui.horizontal(|ui| {
        if side_pad > 0.0 {
            ui.add_space(side_pad);
        }
        ui.vertical(|ui| {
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

            ui.add_space(26.0);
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
                    action = Some(StartAction::OpenDialog);
                }
            });

            if !config.recent_packages.is_empty() {
                ui.add_space(26.0);
                section_heading(ui, "Recent datasets");
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for path in &config.recent_packages {
                                    let name = path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| path.display().to_string());
                                    ui.horizontal(|ui| {
                                        if ui.button(&name).clicked() {
                                            action = Some(StartAction::PreviewPath(path.clone()));
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("Load").clicked() {
                                                    action = Some(StartAction::LoadPreviewed(
                                                        path.clone(),
                                                    ));
                                                }
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(path.display().to_string())
                                                            .size(11.5)
                                                            .color(pal.text_muted),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    });
                                }
                            });
                    });
            }
        });
    });

    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        ui.label(RichText::new(gpu_name).size(11.0).color(pal.text_muted));
    });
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

fn show_open_preview(
    ui: &mut egui::Ui,
    prev: &OpenPreviewState,
    status_error: Option<&str>,
    pal: &UiPalette,
) -> Option<StartAction> {
    let mut action = None;
    let m = &prev.manifest;
    let stage_w = ui.available_width().min(720.0);
    let side_pad = ((ui.available_width() - stage_w) * 0.5).max(0.0);

    ui.horizontal(|ui| {
        if side_pad > 0.0 {
            ui.add_space(side_pad);
        }
        ui.vertical(|ui| {
            ui.set_width(stage_w);
            ui.horizontal(|ui| {
                ui.label(semibold_text("Open dataset", 18.0).color(pal.text_primary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Back").clicked() {
                        action = Some(StartAction::CancelPreview);
                    }
                });
            });
            ui.add_space(8.0);

            if let Some(err) = status_error {
                ui.colored_label(pal.error, err);
                ui.add_space(6.0);
            }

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
                        .show(ui, |ui| {
                            ui.label(RichText::new("Dataset name").color(pal.text_secondary));
                            ui.label(semibold_text(&m.dataset_name, 13.5).color(pal.text_primary));
                            ui.end_row();

                            if !m.dataset_description.trim().is_empty() {
                                ui.label(RichText::new("Description").color(pal.text_secondary));
                                ui.label(&m.dataset_description);
                                ui.end_row();
                            }

                            ui.label(RichText::new("Path").color(pal.text_secondary));
                            ui.label(
                                RichText::new(prev.path.display().to_string())
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );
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

                            ui.label(RichText::new("Voxel spacing XYZ").color(pal.text_secondary));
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
                    action = Some(StartAction::OpenDialog);
                }
            });
        });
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

pub fn detect_dropped_package(ctx: &egui::Context) -> Option<PathBuf> {
    ctx.input(|i| {
        i.raw.dropped_files.iter().find_map(|f| {
            let p = f.path();
            is_m4d_dir(p).then(|| p.to_path_buf())
        })
    })
}

fn is_m4d_dir(p: &Path) -> bool {
    p.is_dir() && p.join("manifest.json").exists()
}
