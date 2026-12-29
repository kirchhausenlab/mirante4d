use crate::theme::UiPalette;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use m4d_viewer::RoiToolKind;
use std::f32::consts::TAU;

pub fn roi_tool_button(
    ui: &mut egui::Ui,
    kind: RoiToolKind,
    selected: bool,
    size: f32,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let pal = UiPalette::from_visuals(ui.visuals());
        let bg = if selected && resp.hovered() {
            pal.highlight_hover
        } else if selected {
            pal.highlight
        } else if resp.hovered() {
            pal.control_hover
        } else {
            Color32::TRANSPARENT
        };
        let border = if selected && resp.hovered() {
            Stroke::new(1.0, pal.text_primary)
        } else if selected {
            Stroke::new(1.0, pal.indicator)
        } else if resp.hovered() {
            Stroke::new(1.0, pal.border_strong)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, CornerRadius::same(3), bg, border, StrokeKind::Inside);
        let fg = if selected || resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        paint_roi_icon(ui.painter(), rect.shrink((size * 0.22).max(3.0)), kind, fg);
    }
    resp.on_hover_text(tooltip)
}

pub fn paint_roi_icon(painter: &egui::Painter, rect: Rect, kind: RoiToolKind, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let p = |u: f32, v: f32| -> Pos2 {
        Pos2::new(
            rect.left() + u * rect.width(),
            rect.top() + v * rect.height(),
        )
    };
    match kind {
        RoiToolKind::Line => {
            painter.line_segment([p(0.16, 0.84), p(0.84, 0.16)], stroke);
            painter.circle_filled(p(0.16, 0.84), 2.0, color);
            painter.circle_filled(p(0.84, 0.16), 2.0, color);
        }
        RoiToolKind::Box => {
            let r = Rect::from_min_max(p(0.16, 0.20), p(0.84, 0.80));
            painter.rect_stroke(r, CornerRadius::same(1), stroke, StrokeKind::Middle);
        }
        RoiToolKind::Ellipsoid => {
            let c = rect.center();
            let rx = rect.width() * 0.36;
            let ry = rect.height() * 0.28;
            let segs = 24usize;
            let pts: Vec<Pos2> = (0..=segs)
                .map(|i| {
                    let a = TAU * (i as f32 / segs as f32);
                    Pos2::new(c.x + rx * a.cos(), c.y + ry * a.sin())
                })
                .collect();
            painter.add(Shape::line(pts, stroke));
        }
    }
}
