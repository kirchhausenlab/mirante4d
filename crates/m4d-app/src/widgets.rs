pub use crate::color_widgets::{
    paint_channel_swatch, show_channel_color_popover, show_color_swatch_popover, srgb_to_color32,
};
pub use crate::slider_widgets::{
    DualRangeHandle, SLIDER_TRACK_PAD, clamped_drag_unclamped_type_f64, labeled_slider_f32,
    labeled_slider_f64_text, labeled_slider_i32, labeled_slider_u32, show_dual_range_slider,
    show_dual_range_slider_with_overflow, show_slider_u32,
};
use crate::theme::UiPalette;
use egui::class::HasClasses as _;
use egui::{Color32, Pos2, RichText, Sense, Stroke, Vec2};
use m4d_format::telemetry::GpuMemoryInfo;
use m4d_viewer::MemoryBudgets;

pub fn show_iso_light_sphere(ui: &mut egui::Ui, dir: &mut [f32; 3], disabled: bool) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let size = 104.0;
    let mut changed = false;

    ui.horizontal(|ui| {
        let pad = ((ui.available_width() - size) * 0.5).max(0.0);
        if pad > 0.0 {
            ui.add_space(pad);
        }
        let sense = if disabled {
            Sense::hover()
        } else {
            Sense::click_and_drag()
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
        let center = rect.center();
        let radius = size * 0.44;

        if !disabled
            && (resp.clicked() || resp.dragged())
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let mut nx = (pos.x - center.x) / radius;
            let mut ny = -(pos.y - center.y) / radius;
            let r2 = nx * nx + ny * ny;
            let nz = if r2 <= 1.0 {
                (1.0 - r2).sqrt()
            } else {
                let inv = 1.0 / r2.sqrt();
                nx *= inv;
                ny *= inv;
                0.0
            };
            *dir = [nx, ny, nz];
            changed = true;
        }

        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2])
            .sqrt()
            .max(1e-5);
        let lx = dir[0] / len;
        let ly = dir[1] / len;
        let lz = dir[2] / len;

        let painter = ui.painter();
        let alpha_mul = if disabled { 0.45 } else { 1.0 };
        let base_col = if pal.dark {
            Color32::from_rgb(30, 34, 37)
        } else {
            Color32::from_rgb(214, 220, 224)
        };
        painter.circle_filled(center, radius, base_col.gamma_multiply(alpha_mul));

        for ring in (1..=8).rev() {
            let frac = ring as f32 / 8.0;
            let off = Vec2::new(
                lx * radius * 0.42 * (1.0 - frac),
                -ly * radius * 0.42 * (1.0 - frac),
            );
            let shade = if pal.dark {
                (38.0 + 160.0 * (1.0 - frac) * lz.max(0.18)).clamp(30.0, 225.0) as u8
            } else {
                (180.0 + 70.0 * (1.0 - frac) * lz.max(0.18)).clamp(150.0, 250.0) as u8
            };
            painter.circle_filled(
                center + off,
                radius * frac,
                Color32::from_gray(shade).gamma_multiply(alpha_mul),
            );
        }

        let grid_col = pal.border_strong.gamma_multiply(0.45 * alpha_mul);
        painter.line_segment(
            [
                Pos2::new(center.x - radius, center.y),
                Pos2::new(center.x + radius, center.y),
            ],
            Stroke::new(1.0, grid_col),
        );
        painter.line_segment(
            [
                Pos2::new(center.x, center.y - radius),
                Pos2::new(center.x, center.y + radius),
            ],
            Stroke::new(1.0, grid_col),
        );
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.0, pal.border_strong.gamma_multiply(alpha_mul)),
        );

        let dot = Pos2::new(center.x + lx * radius * 0.82, center.y - ly * radius * 0.82);
        painter.line_segment(
            [center, dot],
            Stroke::new(1.5, pal.indicator.gamma_multiply(alpha_mul)),
        );
        let dot_fill = if lz >= 0.0 {
            Color32::from_rgb(245, 212, 108).gamma_multiply(alpha_mul)
        } else {
            pal.text_muted.gamma_multiply(alpha_mul)
        };
        painter.circle_filled(dot, 4.5, dot_fill);
        painter.circle_stroke(
            dot,
            4.5,
            Stroke::new(1.0, pal.text_primary.gamma_multiply(alpha_mul)),
        );
    });
    changed
}

pub fn show_memory_controls(
    ui: &mut egui::Ui,
    budgets: &mut MemoryBudgets,
    auto_memory: &mut bool,
    detected_vram: Option<GpuMemoryInfo>,
) -> bool {
    let mut changed = false;
    let mut vram_gb = budgets.vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let mut ram_gb = budgets.ram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);

    labeled_row(ui, "Graphics cap (GB)", |ui| {
        if ui
            .add(
                egui::DragValue::new(&mut vram_gb)
                    .range(0.25..=16.0)
                    .speed(0.1)
                    .fixed_decimals(2),
            )
            .changed()
        {
            budgets.vram_bytes =
                ((vram_gb * 1024.0 * 1024.0 * 1024.0) as u64).max(MemoryBudgets::MIN_VRAM_BYTES);
            *auto_memory = false;
            changed = true;
        }
    });
    labeled_row(ui, "RAM budget (GB)", |ui| {
        if ui
            .add(
                egui::DragValue::new(&mut ram_gb)
                    .range(0.5..=512.0)
                    .speed(0.25)
                    .fixed_decimals(2),
            )
            .changed()
        {
            budgets.ram_bytes =
                ((ram_gb * 1024.0 * 1024.0 * 1024.0) as u64).max(MemoryBudgets::MIN_RAM_BYTES);
            *auto_memory = false;
            changed = true;
        }
    });
    if ui.button("Automatic").clicked() {
        *budgets = MemoryBudgets::auto_detect_for_gpu(detected_vram);
        *auto_memory = true;
        changed = true;
    }
    changed
}

pub fn labeled_row(ui: &mut egui::Ui, label: &str, add_right: impl FnOnce(&mut egui::Ui)) {
    let pal = UiPalette::from_visuals(ui.visuals());
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_right);
    });
}

pub fn toggle_button(
    ui: &mut egui::Ui,
    text: RichText,
    selected: bool,
    min_size: Vec2,
) -> egui::Response {
    let pal = UiPalette::from_visuals(ui.visuals());
    let prev_widgets = ui.visuals().widgets.clone();
    let prev_override = ui.visuals().override_text_color;
    {
        let visuals = ui.visuals_mut();
        visuals.override_text_color = None;
        let w = &mut visuals.widgets;
        if selected {
            w.inactive.bg_fill = pal.highlight;
            w.inactive.weak_bg_fill = pal.highlight;
            w.inactive.bg_stroke = Stroke::new(1.0, pal.indicator);
            w.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
            w.hovered.bg_fill = pal.highlight_hover;
            w.hovered.weak_bg_fill = pal.highlight_hover;
            w.hovered.bg_stroke = Stroke::new(1.0, pal.text_primary);
            w.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
            w.active.bg_fill = pal.highlight_hover;
            w.active.weak_bg_fill = pal.highlight_hover;
            w.active.bg_stroke = Stroke::new(1.0, pal.text_primary);
            w.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
        } else {
            w.inactive.bg_fill = pal.control;
            w.inactive.weak_bg_fill = pal.control;
            w.inactive.bg_stroke = Stroke::new(1.0, pal.border);
            w.inactive.fg_stroke = Stroke::new(1.0, pal.text_secondary);
            w.hovered.bg_fill = pal.control_hover;
            w.hovered.weak_bg_fill = pal.control_hover;
            w.hovered.bg_stroke = Stroke::new(1.0, pal.border_strong);
            w.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
            w.active.bg_fill = pal.highlight;
            w.active.weak_bg_fill = pal.highlight;
            w.active.bg_stroke = Stroke::new(1.0, pal.indicator);
            w.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
        }
        w.noninteractive = w.inactive;
    }
    let mut btn = egui::Button::new(text)
        .selected(selected)
        .min_size(min_size);
    btn.remove_class(egui::Button::CLASS_SELECTED);
    let resp = ui.add(btn);
    {
        let visuals = ui.visuals_mut();
        visuals.widgets = prev_widgets;
        visuals.override_text_color = prev_override;
    }
    resp
}

pub fn emphasized_button(ui: &mut egui::Ui, text: RichText, min_size: Vec2) -> egui::Response {
    let pal = UiPalette::from_visuals(ui.visuals());
    let prev_widgets = ui.visuals().widgets.clone();
    let prev_override = ui.visuals().override_text_color;
    {
        let visuals = ui.visuals_mut();
        visuals.override_text_color = None;
        let w = &mut visuals.widgets;
        w.inactive.bg_fill = pal.highlight;
        w.inactive.weak_bg_fill = pal.highlight;
        w.inactive.bg_stroke = Stroke::new(1.0, pal.indicator);
        w.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
        w.hovered.bg_fill = pal.highlight_hover;
        w.hovered.weak_bg_fill = pal.highlight_hover;
        w.hovered.bg_stroke = Stroke::new(1.0, pal.text_primary);
        w.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
        w.active.bg_fill = pal.highlight_hover;
        w.active.weak_bg_fill = pal.highlight_hover;
        w.active.bg_stroke = Stroke::new(1.0, pal.text_primary);
        w.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
        w.noninteractive = w.inactive;
    }
    let resp = ui.add(egui::Button::new(text).min_size(min_size));
    {
        let visuals = ui.visuals_mut();
        visuals.widgets = prev_widgets;
        visuals.override_text_color = prev_override;
    }
    resp
}

pub fn segmented_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    width: f32,
) -> egui::Response {
    toggle_button(ui, RichText::new(label), selected, Vec2::new(width, 24.0))
}

pub fn selectable_item(
    ui: &mut egui::Ui,
    selected: bool,
    text: impl Into<RichText>,
) -> egui::Response {
    let pal = UiPalette::from_visuals(ui.visuals());
    let prev_widgets = ui.visuals().widgets.clone();
    let prev_override = ui.visuals().override_text_color;
    {
        let visuals = ui.visuals_mut();
        visuals.override_text_color = None;
        let w = &mut visuals.widgets;
        w.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
        w.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
        w.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
        if selected {
            w.inactive.bg_fill = pal.highlight;
            w.inactive.weak_bg_fill = pal.highlight;
            w.hovered.bg_fill = pal.highlight_hover;
            w.hovered.weak_bg_fill = pal.highlight_hover;
            w.active.bg_fill = pal.highlight_hover;
            w.active.weak_bg_fill = pal.highlight_hover;
        } else {
            w.inactive.bg_fill = Color32::TRANSPARENT;
            w.inactive.weak_bg_fill = Color32::TRANSPARENT;
            w.inactive.bg_stroke = Stroke::NONE;
            w.hovered.bg_fill = pal.control_hover;
            w.hovered.weak_bg_fill = pal.control_hover;
            w.active.bg_fill = pal.highlight_hover;
            w.active.weak_bg_fill = pal.highlight_hover;
        }
        w.noninteractive = w.inactive;
    }
    let mut btn = egui::Button::new(text.into())
        .selected(selected)
        .frame_when_inactive(selected)
        .frame(true);
    btn.remove_class(egui::Button::CLASS_SELECTED);
    let resp = ui.add(btn);
    {
        let visuals = ui.visuals_mut();
        visuals.widgets = prev_widgets;
        visuals.override_text_color = prev_override;
    }
    resp
}

pub fn selectable_value_item<T: PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    value: T,
    text: impl Into<RichText>,
) -> egui::Response {
    let mut resp = selectable_item(ui, *current == value, text);
    if resp.clicked() && *current != value {
        *current = value;
        resp.mark_changed();
    }
    resp
}
