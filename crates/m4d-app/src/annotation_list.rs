use crate::icons::{Icon, icon_button};
use crate::theme::UiPalette;
use crate::widgets::srgb_to_color32;
use egui::{CornerRadius, RichText, Sense, Stroke, StrokeKind, Vec2};

pub struct AnnotationListItem {
    pub id: u32,
    pub index_label: String,
    pub name: String,
    pub color_srgb: [f32; 3],
    pub visible: bool,
    pub locked: bool,
}

pub enum AnnotationListEvent {
    Select(u32),
    ToggleVisible(u32),
    ToggleLocked(u32),
    MoveUp(u32),
    MoveDown(u32),
    Delete(u32),
}

pub fn show_annotation_list(
    ui: &mut egui::Ui,
    items: &[AnnotationListItem],
    selected_id: Option<u32>,
    read_only: bool,
) -> Option<AnnotationListEvent> {
    let mut event = None;
    let pal = UiPalette::from_visuals(ui.visuals());
    let count = items.len();

    egui::Frame::new()
        .fill(pal.background)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("ann-list")
                .max_height(186.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (idx, item) in items.iter().enumerate() {
                        let is_sel = selected_id == Some(item.id);
                        let row_bg = if is_sel {
                            pal.highlight
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        egui::Frame::new()
                            .fill(row_bg)
                            .corner_radius(CornerRadius::same(2))
                            .inner_margin(egui::Margin::symmetric(4, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let (sw_rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                    ui.painter().rect_filled(
                                        sw_rect,
                                        2.0,
                                        srgb_to_color32(item.color_srgb),
                                    );
                                    ui.painter().rect_stroke(
                                        sw_rect,
                                        2.0,
                                        Stroke::new(1.0, pal.border_strong),
                                        StrokeKind::Inside,
                                    );

                                    let actions_w = if read_only { 24.0 } else { 112.0 };
                                    let text_w = (ui.available_width() - actions_w).max(52.0);
                                    let label_text = format!("{} {}", item.index_label, item.name);
                                    let mut clicked = false;
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(text_w, 20.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            let text_resp = ui.add(
                                                egui::Label::new(
                                                    RichText::new(label_text).size(12.0).color(
                                                        if item.visible {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    ),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            );
                                            clicked = text_resp.clicked();
                                        },
                                    );
                                    if clicked {
                                        event = Some(AnnotationListEvent::Select(item.id));
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            if !read_only
                                                && icon_button(
                                                    ui,
                                                    Icon::Trash,
                                                    20.0,
                                                    false,
                                                    !item.locked,
                                                    "Delete",
                                                )
                                                .clicked()
                                            {
                                                event = Some(AnnotationListEvent::Delete(item.id));
                                            }
                                            if !read_only {
                                                let lock_icon = if item.locked {
                                                    Icon::Lock
                                                } else {
                                                    Icon::LockOpen
                                                };
                                                let lock_tip =
                                                    if item.locked { "Unlock" } else { "Lock" };
                                                if icon_button(
                                                    ui,
                                                    lock_icon,
                                                    20.0,
                                                    item.locked,
                                                    true,
                                                    lock_tip,
                                                )
                                                .clicked()
                                                {
                                                    event = Some(
                                                        AnnotationListEvent::ToggleLocked(item.id),
                                                    );
                                                }
                                            }
                                            let eye_icon = if item.visible {
                                                Icon::Eye
                                            } else {
                                                Icon::EyeOff
                                            };
                                            if icon_button(
                                                ui,
                                                eye_icon,
                                                20.0,
                                                false,
                                                true,
                                                "Toggle visibility",
                                            )
                                            .clicked()
                                            {
                                                event = Some(AnnotationListEvent::ToggleVisible(
                                                    item.id,
                                                ));
                                            }
                                            if !read_only {
                                                if icon_button(
                                                    ui,
                                                    Icon::ArrowDown,
                                                    20.0,
                                                    false,
                                                    idx + 1 < count,
                                                    "Move down",
                                                )
                                                .clicked()
                                                {
                                                    event = Some(AnnotationListEvent::MoveDown(
                                                        item.id,
                                                    ));
                                                }
                                                if icon_button(
                                                    ui,
                                                    Icon::ArrowUp,
                                                    20.0,
                                                    false,
                                                    idx > 0,
                                                    "Move up",
                                                )
                                                .clicked()
                                                {
                                                    event =
                                                        Some(AnnotationListEvent::MoveUp(item.id));
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                    }
                });
        });
    event
}
