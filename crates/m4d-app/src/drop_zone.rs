use crate::theme::UiPalette;
use crate::tooltips::{
    InteractiveSense, tip_allocate_interactive, tip_button_enabled, with_tooltip,
};
use egui::{CornerRadius, Rect, RichText, Stroke, StrokeKind, Vec2};
use std::path::{Path, PathBuf};

pub struct DropZoneOutput {
    pub browse_clicked: bool,
    pub clear_clicked: bool,
    pub rect: Rect,
}

pub enum SingleDrop {
    None,
    Path(PathBuf),
    Multiple,
}

pub fn read_dropped_paths(ctx: &egui::Context) -> Vec<PathBuf> {
    ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .filter_map(|f| {
                let p = f.path();
                (!p.as_os_str().is_empty()).then(|| p.to_path_buf())
            })
            .collect()
    })
}

pub fn read_single_drop(ctx: &egui::Context) -> SingleDrop {
    SingleDrop::from_paths(read_dropped_paths(ctx))
}

impl SingleDrop {
    pub fn from_paths(mut paths: Vec<PathBuf>) -> Self {
        match paths.len() {
            0 => Self::None,
            1 => Self::Path(paths.pop().unwrap()),
            _ => Self::Multiple,
        }
    }
}

pub fn is_m4d_dir(p: &Path) -> bool {
    p.is_dir() && p.join("manifest.json").exists()
}

pub fn paint_viewer_drop_overlay(ctx: &egui::Context, pal: &UiPalette) {
    let rect = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("viewer-drop-overlay"),
    ));
    painter.rect(
        rect.shrink(4.0),
        CornerRadius::same(6),
        egui::Color32::from_rgba_unmultiplied(
            pal.indicator.r(),
            pal.indicator.g(),
            pal.indicator.b(),
            28,
        ),
        Stroke::new(2.0, pal.indicator),
        StrokeKind::Inside,
    );
    let pill = Rect::from_center_size(rect.center(), Vec2::new(280.0, 38.0));
    painter.rect(
        pill,
        CornerRadius::same(6),
        pal.surface,
        Stroke::new(1.5, pal.indicator),
        StrokeKind::Inside,
    );
    painter.text(
        pill.center(),
        egui::Align2::CENTER_CENTER,
        "Drop .m4d dataset to open in new tab",
        egui::FontId::proportional(13.0),
        pal.text_primary,
    );
}

pub fn path_drop_zone(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    pal: &UiPalette,
    path: Option<&Path>,
    prompt: &str,
    fallback_highlight: bool,
    disabled: bool,
) -> DropZoneOutput {
    let summary = path.map(|p| {
        let text = p.display().to_string();
        (text.clone(), text)
    });
    drop_zone_ui(
        ui,
        id,
        pal,
        summary.as_ref().map(|(d, h)| (d.as_str(), h.as_str())),
        prompt,
        fallback_highlight,
        disabled,
    )
}

pub fn paths_drop_zone(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    pal: &UiPalette,
    paths: &[PathBuf],
    prompt: &str,
    fallback_highlight: bool,
    disabled: bool,
) -> DropZoneOutput {
    let summary = format_paths_summary(paths);
    drop_zone_ui(
        ui,
        id,
        pal,
        summary.as_ref().map(|(d, h)| (d.as_str(), h.as_str())),
        prompt,
        fallback_highlight,
        disabled,
    )
}

fn format_paths_summary(paths: &[PathBuf]) -> Option<(String, String)> {
    match paths {
        [] => None,
        [single] => {
            let text = single.display().to_string();
            Some((text.clone(), text))
        }
        many => {
            let noun = if many.iter().all(|p| p.is_file()) {
                "files"
            } else if many.iter().all(|p| p.is_dir()) {
                "folders"
            } else {
                "items"
            };
            let label_for = |p: &Path| -> String {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string())
            };
            let first = label_for(&many[0]);
            let last = label_for(&many[many.len() - 1]);
            let display = if many.len() == 2 {
                format!("2 {noun} ({first}, {last})")
            } else {
                format!("{} {noun} ({first} \u{2026} {last})", many.len())
            };

            let shared_parent = many[0].parent().filter(|parent| {
                !parent.as_os_str().is_empty() && many.iter().all(|p| p.parent() == Some(*parent))
            });
            let mut lines = Vec::new();
            if let Some(parent) = shared_parent {
                lines.push(parent.display().to_string());
                for p in many.iter().take(20) {
                    lines.push(format!("  {}", label_for(p)));
                }
            } else {
                for p in many.iter().take(20) {
                    lines.push(p.display().to_string());
                }
            }
            if many.len() > 20 {
                lines.push(format!("  \u{2026} and {} more", many.len() - 20));
            }
            Some((display, lines.join("\n")))
        }
    }
}

fn drop_zone_ui(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    pal: &UiPalette,
    summary: Option<(&str, &str)>,
    prompt: &str,
    fallback_highlight: bool,
    disabled: bool,
) -> DropZoneOutput {
    let hovered_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
    let pointer_pos = ui.ctx().input(|i| i.pointer.latest_pos());
    let zone_id = ui.make_persistent_id(id);
    let prev_rect: Option<Rect> = ui.ctx().data(|d| d.get_temp(zone_id));
    let is_drag_hover = !disabled
        && hovered_files
        && prev_rect.is_some_and(|r| {
            r.is_positive() && pointer_pos.map_or(fallback_highlight, |p| r.contains(p))
        });

    let mut browse_clicked = false;
    let mut clear_clicked = false;

    let fill = if is_drag_hover {
        pal.highlight
    } else {
        pal.control
    };
    let stroke = if is_drag_hover {
        Stroke::new(1.5, pal.indicator)
    } else {
        Stroke::new(1.0, pal.border)
    };

    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some((display, hover)) = summary {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if tip_button_enabled(ui, !disabled, "Clear", "Clear selected path")
                            .clicked()
                        {
                            clear_clicked = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            with_tooltip(
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(display)
                                            .monospace()
                                            .size(11.5)
                                            .color(pal.text_primary),
                                    )
                                    .truncate(),
                                ),
                                hover,
                            );
                        });
                    });
                });
            } else {
                let desired = Vec2::new(ui.available_width(), 28.0);
                let kind = if disabled {
                    InteractiveSense::Hover
                } else {
                    InteractiveSense::Click
                };
                let ((), resp) =
                    tip_allocate_interactive(ui, desired, kind, prompt, |ui, rect, resp| {
                        if ui.is_rect_visible(rect) {
                            if resp.hovered() && !disabled {
                                ui.painter().rect(
                                    rect,
                                    CornerRadius::same(3),
                                    pal.control_hover,
                                    Stroke::NONE,
                                    StrokeKind::Inside,
                                );
                            }
                            let color = if is_drag_hover || (resp.hovered() && !disabled) {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            };
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                prompt,
                                egui::FontId::proportional(12.5),
                                color,
                            );
                        }
                        (
                            (),
                            egui::WidgetInfo::labeled(egui::Role::Button, !disabled, prompt),
                        )
                    });
                if resp.clicked() && !disabled {
                    browse_clicked = true;
                }
            }
        });

    let rect = frame_resp.response.rect.intersect(ui.clip_rect());
    ui.ctx().data_mut(|d| d.insert_temp(zone_id, rect));

    DropZoneOutput {
        browse_clicked,
        clear_clicked,
        rect,
    }
}
