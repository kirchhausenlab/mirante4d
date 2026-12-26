use crate::theme::UiPalette;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Sun,
    Moon,
    SkipBack,
    Play,
    Stop,
    SkipForward,
    Maximize,
    Pair3D,
    FourPanelLeft,
    FourPanelRight,
    Eye,
    EyeOff,
    Lock,
    LockOpen,
    Trash,
    Hand,
    Brush,
    Eraser,
    Pipette,
    Undo,
    Redo,
    ArrowUp,
    ArrowDown,
    Layers,
    FolderOpen,
    Settings,
    Activity,
    Plus,
    Close,
    Temp,
}

pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));

    if ui.is_rect_visible(rect) {
        let pal = UiPalette::from_visuals(ui.visuals());
        let bg = if selected {
            pal.highlight
        } else if enabled && resp.hovered() {
            pal.control_hover
        } else {
            Color32::TRANSPARENT
        };
        let border = if selected {
            Stroke::new(1.0, pal.indicator)
        } else if enabled && resp.hovered() {
            Stroke::new(1.0, pal.border)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, CornerRadius::same(3), bg, border, StrokeKind::Inside);

        let fg = if !enabled {
            pal.text_muted.gamma_multiply(0.55)
        } else if selected || resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        let icon_rect = rect.shrink((size * 0.22).max(3.0));
        paint_icon(ui.painter(), icon_rect, icon, fg);
    }

    resp.on_hover_text(tooltip)
}

pub struct IconButtonSpec<'a> {
    pub icon: Icon,
    pub size: f32,
    pub selected: bool,
    pub enabled: bool,
    pub accessible_label: &'a str,
    pub tooltip: &'a str,
    pub accent: Option<Color32>,
}

pub fn toolbar_icon_button_styled(ui: &mut egui::Ui, spec: &IconButtonSpec<'_>) -> egui::Response {
    let sense = if spec.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(spec.size), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, spec.enabled, spec.accessible_label)
    });

    if ui.is_rect_visible(rect) {
        let pal = UiPalette::from_visuals(ui.visuals());
        let bg = if spec.selected {
            pal.highlight
        } else if spec.enabled && resp.hovered() {
            pal.control_hover
        } else {
            pal.control
        };
        let border_col = if spec.enabled
            && let Some(col) = spec.accent
        {
            col
        } else if spec.selected {
            pal.indicator
        } else if spec.enabled && resp.hovered() {
            pal.border_strong
        } else {
            pal.border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(3),
            bg,
            Stroke::new(1.0, border_col),
            StrokeKind::Inside,
        );

        let fg = if !spec.enabled {
            pal.text_muted.gamma_multiply(0.5)
        } else if let Some(col) = spec.accent {
            col
        } else if spec.selected || resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        let icon_rect = rect.shrink((spec.size * 0.24).max(4.0));
        paint_icon(ui.painter(), icon_rect, spec.icon, fg);
    }

    resp.on_hover_text(spec.tooltip)
}

pub fn toolbar_icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    toolbar_icon_button_styled(
        ui,
        &IconButtonSpec {
            icon,
            size,
            selected,
            enabled,
            accessible_label: tooltip,
            tooltip,
            accent: None,
        },
    )
}

pub fn overlay_icon_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    icon: Icon,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let bg = if active {
            Color32::from_rgba_unmultiplied(64, 76, 84, 220)
        } else if resp.hovered() {
            Color32::from_rgba_unmultiplied(46, 52, 58, 220)
        } else {
            Color32::from_rgba_unmultiplied(18, 20, 22, 175)
        };
        let border = if active {
            Color32::from_rgba_unmultiplied(169, 186, 194, 210)
        } else if resp.hovered() {
            Color32::from_rgba_unmultiplied(140, 152, 160, 180)
        } else {
            Color32::from_rgba_unmultiplied(90, 98, 104, 130)
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(3),
            bg,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        let fg = if active || resp.hovered() {
            Color32::from_rgb(235, 240, 244)
        } else {
            Color32::from_rgb(195, 204, 210)
        };
        paint_icon(ui.painter(), rect.shrink(5.0), icon, fg);
    }
    resp.on_hover_text(tooltip)
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let p = |u: f32, v: f32| -> Pos2 {
        Pos2::new(
            rect.left() + u * rect.width(),
            rect.top() + v * rect.height(),
        )
    };
    let s = (rect.width().min(rect.height()) * 0.11).clamp(1.2, 2.0);
    let stroke = Stroke::new(s, color);

    match icon {
        Icon::Sun => {
            let c = rect.center();
            let r = rect.width().min(rect.height()) * 0.22;
            painter.circle_stroke(c, r, stroke);
            let r0 = rect.width().min(rect.height()) * 0.35;
            let r1 = rect.width().min(rect.height()) * 0.48;
            for i in 0..8 {
                let a = (i as f32 / 8.0) * TAU;
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([c + dir * r0, c + dir * r1], stroke);
            }
        }
        Icon::Moon => {
            let c = rect.center();
            let r = rect.width().min(rect.height()) * 0.40;
            let mut pts = Vec::with_capacity(20);
            for i in 0..=16 {
                let a =
                    -0.35 * std::f32::consts::PI + (i as f32 / 16.0) * 1.45 * std::f32::consts::PI;
                pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
            }
            let c2 = Pos2::new(c.x + r * 0.45, c.y - r * 0.32);
            let r2 = r * 0.78;
            for i in (0..=10).rev() {
                let a =
                    0.40 * std::f32::consts::PI + (i as f32 / 10.0) * 0.85 * std::f32::consts::PI;
                pts.push(Pos2::new(c2.x + a.cos() * r2, c2.y + a.sin() * r2));
            }
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
            painter.add(Shape::line(pts, stroke));
        }
        Icon::SkipBack => {
            painter.line_segment([p(0.22, 0.18), p(0.22, 0.82)], stroke);
            painter.add(Shape::convex_polygon(
                vec![p(0.80, 0.20), p(0.32, 0.50), p(0.80, 0.80)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::SkipForward => {
            painter.line_segment([p(0.78, 0.18), p(0.78, 0.82)], stroke);
            painter.add(Shape::convex_polygon(
                vec![p(0.20, 0.20), p(0.68, 0.50), p(0.20, 0.80)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![p(0.24, 0.16), p(0.84, 0.50), p(0.24, 0.84)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            let sq = Rect::from_min_max(p(0.20, 0.20), p(0.80, 0.80));
            painter.rect_filled(sq, 1.5, color);
        }
        Icon::Maximize => {
            let sq = Rect::from_min_max(p(0.14, 0.14), p(0.86, 0.86));
            painter.rect_stroke(sq, 1.5, stroke, StrokeKind::Middle);
        }
        Icon::Pair3D => {
            let outer = Rect::from_min_max(p(0.10, 0.14), p(0.90, 0.86));
            painter.rect_stroke(outer, 1.5, stroke, StrokeKind::Middle);
            painter.line_segment([p(0.50, 0.14), p(0.50, 0.86)], stroke);
        }
        Icon::FourPanelRight => {
            let outer = Rect::from_min_max(p(0.10, 0.14), p(0.90, 0.86));
            painter.rect_stroke(outer, 1.5, stroke, StrokeKind::Middle);
            painter.line_segment([p(0.50, 0.14), p(0.50, 0.86)], stroke);
            painter.line_segment([p(0.10, 0.50), p(0.90, 0.50)], stroke);
            let br = Rect::from_min_max(p(0.55, 0.55), p(0.85, 0.81));
            painter.rect_filled(br, 1.0, color.gamma_multiply(0.55));
        }
        Icon::FourPanelLeft => {
            let outer = Rect::from_min_max(p(0.10, 0.14), p(0.90, 0.86));
            painter.rect_stroke(outer, 1.5, stroke, StrokeKind::Middle);
            painter.line_segment([p(0.50, 0.14), p(0.50, 0.86)], stroke);
            painter.line_segment([p(0.10, 0.50), p(0.90, 0.50)], stroke);
            let bl = Rect::from_min_max(p(0.15, 0.55), p(0.45, 0.81));
            painter.rect_filled(bl, 1.0, color.gamma_multiply(0.55));
        }
        Icon::Eye => {
            draw_eye_arcs(painter, rect, stroke);
            painter.circle_filled(rect.center(), rect.width().min(rect.height()) * 0.14, color);
        }
        Icon::EyeOff => {
            draw_eye_arcs(painter, rect, Stroke::new(s, color.gamma_multiply(0.6)));
            painter.line_segment([p(0.14, 0.86), p(0.86, 0.14)], stroke);
        }
        Icon::Lock => {
            let body = Rect::from_min_max(p(0.18, 0.46), p(0.82, 0.90));
            painter.rect_stroke(body, 1.5, stroke, StrokeKind::Middle);
            let mut shackle = Vec::with_capacity(11);
            let cx = rect.center().x;
            let cy = p(0.5, 0.46).y;
            let rx = rect.width() * 0.20;
            let ry = rect.height() * 0.24;
            shackle.push(Pos2::new(cx - rx, cy));
            for i in 0..=8 {
                let a = std::f32::consts::PI * (1.0 - i as f32 / 8.0);
                shackle.push(Pos2::new(
                    cx + a.cos() * rx,
                    cy - 0.10 * rect.height() - a.sin() * ry,
                ));
            }
            shackle.push(Pos2::new(cx + rx, cy));
            painter.add(Shape::line(shackle, stroke));
        }
        Icon::LockOpen => {
            let body = Rect::from_min_max(p(0.18, 0.46), p(0.82, 0.90));
            painter.rect_stroke(body, 1.5, stroke, StrokeKind::Middle);
            let mut shackle = Vec::with_capacity(10);
            let cx = rect.center().x;
            let cy = p(0.5, 0.46).y;
            let rx = rect.width() * 0.20;
            let ry = rect.height() * 0.24;
            shackle.push(Pos2::new(cx - rx, cy));
            for i in 0..=6 {
                let a = std::f32::consts::PI * (1.0 - i as f32 / 8.0);
                shackle.push(Pos2::new(
                    cx + a.cos() * rx,
                    cy - 0.10 * rect.height() - a.sin() * ry,
                ));
            }
            painter.add(Shape::line(shackle, stroke));
        }
        Icon::Trash => {
            painter.line_segment([p(0.15, 0.26), p(0.85, 0.26)], stroke);
            painter.line_segment([p(0.36, 0.14), p(0.64, 0.14)], stroke);
            painter.line_segment([p(0.36, 0.14), p(0.36, 0.26)], stroke);
            painter.line_segment([p(0.64, 0.14), p(0.64, 0.26)], stroke);
            let pts = vec![p(0.24, 0.26), p(0.28, 0.88), p(0.72, 0.88), p(0.76, 0.26)];
            painter.add(Shape::line(pts, stroke));
            painter.line_segment([p(0.42, 0.42), p(0.43, 0.74)], stroke);
            painter.line_segment([p(0.58, 0.42), p(0.57, 0.74)], stroke);
        }
        Icon::Hand => {
            let pts = vec![
                p(0.22, 0.56),
                p(0.22, 0.42),
                p(0.32, 0.42),
                p(0.32, 0.22),
                p(0.43, 0.22),
                p(0.43, 0.15),
                p(0.55, 0.15),
                p(0.55, 0.20),
                p(0.67, 0.20),
                p(0.67, 0.30),
                p(0.78, 0.30),
                p(0.78, 0.66),
                p(0.66, 0.86),
                p(0.34, 0.86),
                p(0.22, 0.66),
                p(0.22, 0.56),
            ];
            painter.add(Shape::line(pts, stroke));
            painter.line_segment([p(0.43, 0.22), p(0.43, 0.52)], stroke);
            painter.line_segment([p(0.55, 0.20), p(0.55, 0.52)], stroke);
            painter.line_segment([p(0.67, 0.30), p(0.67, 0.54)], stroke);
        }
        Icon::Brush => {
            let handle = vec![
                p(0.78, 0.14),
                p(0.88, 0.24),
                p(0.48, 0.64),
                p(0.38, 0.54),
                p(0.78, 0.14),
            ];
            painter.add(Shape::line(handle, stroke));
            let tip = vec![
                p(0.38, 0.54),
                p(0.48, 0.64),
                p(0.34, 0.82),
                p(0.14, 0.86),
                p(0.22, 0.66),
                p(0.38, 0.54),
            ];
            painter.add(Shape::line(tip, stroke));
        }
        Icon::Eraser => {
            let body = vec![
                p(0.52, 0.18),
                p(0.86, 0.52),
                p(0.54, 0.84),
                p(0.26, 0.84),
                p(0.14, 0.72),
                p(0.52, 0.18),
            ];
            painter.add(Shape::line(body, stroke));
            painter.line_segment([p(0.34, 0.44), p(0.62, 0.72)], stroke);
            painter.line_segment([p(0.20, 0.84), p(0.86, 0.84)], stroke);
        }
        Icon::Pipette => {
            let body = vec![
                p(0.20, 0.80),
                p(0.64, 0.36),
                p(0.74, 0.46),
                p(0.30, 0.90),
                p(0.14, 0.86),
                p(0.20, 0.80),
            ];
            painter.add(Shape::line(body, stroke));
            painter.line_segment([p(0.54, 0.26), p(0.76, 0.48)], stroke);
            let bulb = vec![p(0.62, 0.34), p(0.76, 0.16), p(0.86, 0.26), p(0.72, 0.44)];
            painter.add(Shape::line(bulb, stroke));
        }
        Icon::Undo => {
            painter.add(Shape::line(
                vec![p(0.38, 0.22), p(0.16, 0.40), p(0.38, 0.58)],
                stroke,
            ));
            let arc = vec![
                p(0.18, 0.40),
                p(0.64, 0.40),
                p(0.80, 0.48),
                p(0.84, 0.62),
                p(0.76, 0.76),
                p(0.58, 0.82),
                p(0.36, 0.82),
            ];
            painter.add(Shape::line(arc, stroke));
        }
        Icon::Redo => {
            painter.add(Shape::line(
                vec![p(0.62, 0.22), p(0.84, 0.40), p(0.62, 0.58)],
                stroke,
            ));
            let arc = vec![
                p(0.82, 0.40),
                p(0.36, 0.40),
                p(0.20, 0.48),
                p(0.16, 0.62),
                p(0.24, 0.76),
                p(0.42, 0.82),
                p(0.64, 0.82),
            ];
            painter.add(Shape::line(arc, stroke));
        }
        Icon::ArrowUp => {
            painter.line_segment([p(0.50, 0.82), p(0.50, 0.18)], stroke);
            painter.add(Shape::line(
                vec![p(0.24, 0.44), p(0.50, 0.18), p(0.76, 0.44)],
                stroke,
            ));
        }
        Icon::ArrowDown => {
            painter.line_segment([p(0.50, 0.18), p(0.50, 0.82)], stroke);
            painter.add(Shape::line(
                vec![p(0.24, 0.56), p(0.50, 0.82), p(0.76, 0.56)],
                stroke,
            ));
        }
        Icon::Layers => {
            let top = vec![
                p(0.50, 0.14),
                p(0.88, 0.34),
                p(0.50, 0.54),
                p(0.12, 0.34),
                p(0.50, 0.14),
            ];
            painter.add(Shape::line(top, stroke));
            painter.add(Shape::line(
                vec![p(0.12, 0.54), p(0.50, 0.72), p(0.88, 0.54)],
                stroke,
            ));
            painter.add(Shape::line(
                vec![p(0.12, 0.72), p(0.50, 0.90), p(0.88, 0.72)],
                stroke,
            ));
        }
        Icon::FolderOpen => {
            let pts = vec![
                p(0.12, 0.78),
                p(0.12, 0.24),
                p(0.40, 0.24),
                p(0.48, 0.36),
                p(0.84, 0.36),
                p(0.84, 0.48),
            ];
            painter.add(Shape::line(pts, stroke));
            let front = vec![
                p(0.12, 0.78),
                p(0.24, 0.48),
                p(0.90, 0.48),
                p(0.78, 0.78),
                p(0.12, 0.78),
            ];
            painter.add(Shape::line(front, stroke));
        }
        Icon::Settings => {
            let c = rect.center();
            let d = rect.width().min(rect.height());
            let r_in = d * 0.16;
            let r_mid = d * 0.31;
            let r_out = d * 0.48;
            painter.circle_stroke(c, r_in, stroke);
            painter.circle_stroke(c, r_mid, stroke);
            let tooth_stroke = Stroke::new((s * 1.25).min(2.4), color);
            for i in 0..8 {
                let a = (i as f32 / 8.0) * TAU;
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([c + dir * r_mid, c + dir * r_out], tooth_stroke);
            }
        }
        Icon::Activity => {
            let pts = vec![
                p(0.10, 0.56),
                p(0.28, 0.56),
                p(0.40, 0.20),
                p(0.58, 0.80),
                p(0.72, 0.44),
                p(0.90, 0.44),
            ];
            painter.add(Shape::line(pts, stroke));
        }
        Icon::Plus => {
            painter.line_segment([p(0.50, 0.18), p(0.50, 0.82)], stroke);
            painter.line_segment([p(0.18, 0.50), p(0.82, 0.50)], stroke);
        }
        Icon::Close => {
            painter.line_segment([p(0.22, 0.22), p(0.78, 0.78)], stroke);
            painter.line_segment([p(0.78, 0.22), p(0.22, 0.78)], stroke);
        }
        Icon::Temp => {
            painter.line_segment([p(0.22, 0.16), p(0.78, 0.16)], stroke);
            painter.line_segment([p(0.22, 0.84), p(0.78, 0.84)], stroke);
            painter.line_segment([p(0.28, 0.16), p(0.72, 0.84)], stroke);
            painter.line_segment([p(0.72, 0.16), p(0.28, 0.84)], stroke);
        }
    }
}

fn draw_eye_arcs(painter: &egui::Painter, rect: Rect, stroke: Stroke) {
    let c = rect.center();
    let rx = rect.width() * 0.45;
    let ry = rect.height() * 0.30;
    let mut top = Vec::with_capacity(9);
    let mut bot = Vec::with_capacity(9);
    for i in 0..=8 {
        let t = (i as f32 / 8.0) * 2.0 - 1.0;
        let x = c.x + t * rx;
        let y_off = (1.0 - t * t) * ry;
        top.push(Pos2::new(x, c.y - y_off));
        bot.push(Pos2::new(x, c.y + y_off));
    }
    painter.add(Shape::line(top, stroke));
    painter.add(Shape::line(bot, stroke));
}

pub fn paint_brand_emblem(painter: &egui::Painter, rect: Rect, pal: &UiPalette) {
    let p = |u: f32, v: f32| -> Pos2 {
        Pos2::new(
            rect.left() + u * rect.width(),
            rect.top() + v * rect.height(),
        )
    };
    let stroke = Stroke::new(1.5, pal.indicator);
    let left_face = vec![p(0.14, 0.32), p(0.50, 0.52), p(0.50, 0.90), p(0.14, 0.70)];
    let right_face = vec![p(0.50, 0.52), p(0.86, 0.32), p(0.86, 0.70), p(0.50, 0.90)];
    let top_face = vec![p(0.50, 0.12), p(0.86, 0.32), p(0.50, 0.52), p(0.14, 0.32)];

    painter.add(Shape::convex_polygon(
        left_face.clone(),
        pal.highlight.gamma_multiply(0.85),
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        right_face.clone(),
        pal.control,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        top_face.clone(),
        pal.indicator.gamma_multiply(0.32),
        Stroke::NONE,
    ));

    let slice_mid = vec![p(0.50, 0.28), p(0.76, 0.42), p(0.50, 0.56), p(0.24, 0.42)];
    painter.add(Shape::convex_polygon(
        slice_mid,
        pal.indicator.gamma_multiply(0.45),
        Stroke::new(1.0, pal.indicator),
    ));

    let mut outline = vec![
        p(0.50, 0.12),
        p(0.86, 0.32),
        p(0.86, 0.70),
        p(0.50, 0.90),
        p(0.14, 0.70),
        p(0.14, 0.32),
        p(0.50, 0.12),
    ];
    painter.add(Shape::line(outline.split_off(0), stroke));
    painter.line_segment([p(0.14, 0.32), p(0.50, 0.52)], stroke);
    painter.line_segment([p(0.86, 0.32), p(0.50, 0.52)], stroke);
    painter.line_segment([p(0.50, 0.52), p(0.50, 0.90)], stroke);
}
