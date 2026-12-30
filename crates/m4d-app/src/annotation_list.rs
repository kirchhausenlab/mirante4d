use crate::icons::{Icon, icon_button};
use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, allocate_hover_exact_size, tip_allocate_interactive};
use crate::viewer_bar::truncate_to_width;
use crate::widgets::srgb_to_color32;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Stroke, StrokeKind, Vec2};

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
            let row_h = ui.spacing().interact_size.y.max(20.0) + 4.0;
            let min_list_h = 5.0 * row_h + 4.0 * 2.0;
            egui::ScrollArea::vertical()
                .id_salt("ann-list")
                .min_scrolled_height(min_list_h)
                .max_height(186.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_min_height(min_list_h);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let lbl_font = FontId::proportional(12.0);
                    for (idx, item) in items.iter().enumerate() {
                        let is_sel = selected_id == Some(item.id);
                        let mut prepared = egui::Frame::new()
                            .corner_radius(CornerRadius::same(2))
                            .inner_margin(egui::Margin::symmetric(4, 2))
                            .begin(ui);
                        let mut lbl_hovered = false;
                        {
                            let ui = &mut prepared.content_ui;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let (sw_rect, _) = allocate_hover_exact_size(ui, Vec2::splat(12.0));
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
                                let select_tip = format!("Select {}", item.name);
                                let ((), lbl_resp) = tip_allocate_interactive(
                                    ui,
                                    Vec2::new(text_w, 20.0),
                                    InteractiveSense::Click,
                                    &select_tip,
                                    |ui, lbl_rect, _| {
                                        if ui.is_rect_visible(lbl_rect) {
                                            let (shown, _) = truncate_to_width(
                                                ui.painter(),
                                                &label_text,
                                                &lbl_font,
                                                text_w,
                                            );
                                            let fg = if item.visible {
                                                pal.text_primary
                                            } else {
                                                pal.text_muted
                                            };
                                            ui.painter_at(lbl_rect).text(
                                                Pos2::new(lbl_rect.left(), lbl_rect.center().y),
                                                Align2::LEFT_CENTER,
                                                &shown,
                                                lbl_font.clone(),
                                                fg,
                                            );
                                        }
                                        (
                                            (),
                                            egui::WidgetInfo::selected(
                                                egui::Role::Button,
                                                ui.is_enabled(),
                                                is_sel,
                                                &label_text,
                                            ),
                                        )
                                    },
                                );
                                lbl_hovered = lbl_resp.hovered();
                                if lbl_resp.clicked() {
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
                                                event = Some(AnnotationListEvent::ToggleLocked(
                                                    item.id,
                                                ));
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
                                            event =
                                                Some(AnnotationListEvent::ToggleVisible(item.id));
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
                                                event =
                                                    Some(AnnotationListEvent::MoveDown(item.id));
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
                                                event = Some(AnnotationListEvent::MoveUp(item.id));
                                            }
                                        }
                                    },
                                );
                            });
                        }
                        let row_resp = prepared.allocate_space(ui);
                        let hovered = row_resp.hovered() || lbl_hovered;
                        prepared.frame.fill = if is_sel && hovered {
                            pal.highlight_hover
                        } else if is_sel {
                            pal.highlight
                        } else if hovered {
                            pal.control_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        prepared.paint(ui);
                    }
                });
        });
    event
}
