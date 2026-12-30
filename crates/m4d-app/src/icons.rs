use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, tip_allocate_interactive, tip_interact};
use egui::{Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use std::f32::consts::{PI, TAU};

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
    Activity,
    Plus,
    Close,
    Temp,
    ChevronLeft,
    ChevronRight,
}

pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    icon_button_labeled(ui, icon, size, selected, enabled, tooltip, tooltip)
}

pub fn icon_button_labeled(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    selected: bool,
    enabled: bool,
    accessible_label: &str,
    tooltip: &str,
) -> egui::Response {
    let kind = if enabled {
        InteractiveSense::Click
    } else {
        InteractiveSense::Hover
    };
    tip_allocate_interactive(ui, Vec2::splat(size), kind, tooltip, |ui, rect, resp| {
        if ui.is_rect_visible(rect) {
            let pal = UiPalette::from_visuals(ui.visuals());
            let bg = if selected && enabled && resp.hovered() {
                pal.highlight_hover
            } else if selected {
                pal.highlight
            } else if enabled && resp.hovered() {
                pal.control_hover
            } else {
                Color32::TRANSPARENT
            };
            let border = if selected && enabled && resp.hovered() {
                Stroke::new(1.0, pal.text_primary)
            } else if selected {
                Stroke::new(1.0, pal.indicator)
            } else if enabled && resp.hovered() {
                Stroke::new(1.0, pal.border_strong)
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
        (
            (),
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, accessible_label),
        )
    })
    .1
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
    let kind = if spec.enabled {
        InteractiveSense::Click
    } else {
        InteractiveSense::Hover
    };
    tip_allocate_interactive(
        ui,
        Vec2::splat(spec.size),
        kind,
        spec.tooltip,
        |ui, rect, resp| {
            if ui.is_rect_visible(rect) {
                let pal = UiPalette::from_visuals(ui.visuals());
                let bg = if spec.selected && spec.enabled && resp.hovered() {
                    pal.highlight_hover
                } else if spec.selected {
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
                } else if spec.selected && spec.enabled && resp.hovered() {
                    pal.text_primary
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
            (
                (),
                egui::WidgetInfo::labeled(egui::Role::Button, spec.enabled, spec.accessible_label),
            )
        },
    )
    .1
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
    tip_interact(
        ui,
        rect,
        id,
        InteractiveSense::Click,
        tooltip,
        |ui, resp| {
            if ui.is_rect_visible(rect) {
                let bg = if active && resp.hovered() {
                    Color32::from_rgba_unmultiplied(80, 96, 106, 232)
                } else if active {
                    Color32::from_rgba_unmultiplied(64, 76, 84, 220)
                } else if resp.hovered() {
                    Color32::from_rgba_unmultiplied(46, 52, 58, 220)
                } else {
                    Color32::from_rgba_unmultiplied(18, 20, 22, 175)
                };
                let border = if active && resp.hovered() {
                    Color32::from_rgba_unmultiplied(215, 226, 232, 235)
                } else if active {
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
            (
                (),
                egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip),
            )
        },
    )
    .1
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
            let d = rect.width().min(rect.height()) * 1.10;
            let sun_s = (d * 0.095).clamp(1.3, 1.8);
            let sun_stroke = Stroke::new(sun_s, color);
            painter.circle_stroke(c, 0.215 * d, sun_stroke);
            let r0 = 0.36 * d;
            let r1 = 0.50 * d;
            for i in 0..8 {
                let a = (i as f32 / 8.0) * TAU;
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([c + dir * r0, c + dir * r1], sun_stroke);
            }
        }
        Icon::Moon => {
            let c = rect.center();
            let d = rect.width().min(rect.height());
            let o1 = c;
            let r1 = 0.44 * d;
            let o2 = c + Vec2::new(0.28 * d, -0.24 * d);
            let r2 = 0.36 * d;
            let delta = o2 - o1;
            let dist = delta.length();
            if dist > 1e-4 {
                let u = delta / dist;
                let v = Vec2::new(-u.y, u.x);
                let a = (r1 * r1 - r2 * r2 + dist * dist) / (2.0 * dist);
                let h = (r1 * r1 - a * a).max(0.0).sqrt();
                let mid = o1 + u * a;
                let p1 = mid + v * h;
                let p2 = mid - v * h;

                let a1_start = (p1 - o1).y.atan2((p1 - o1).x);
                let a1_end = (p2 - o1).y.atan2((p2 - o1).x);
                let sweep1 = (a1_end - a1_start).rem_euclid(TAU);
                let mut outer_pts = Vec::with_capacity(21);
                for i in 0..=20 {
                    if i == 0 {
                        outer_pts.push(p1);
                    } else if i == 20 {
                        outer_pts.push(p2);
                    } else {
                        let ang = a1_start + (i as f32 / 20.0) * sweep1;
                        outer_pts.push(Pos2::new(o1.x + ang.cos() * r1, o1.y + ang.sin() * r1));
                    }
                }

                let a2_start = (p2 - o2).y.atan2((p2 - o2).x);
                let a2_end = (p1 - o2).y.atan2((p1 - o2).x);
                let sweep2 = ((a2_end - a2_start + PI).rem_euclid(TAU)) - PI;
                let mut inner_pts = Vec::with_capacity(15);
                for i in 0..=14 {
                    if i == 0 {
                        inner_pts.push(p2);
                    } else if i == 14 {
                        inner_pts.push(p1);
                    } else {
                        let ang = a2_start + (i as f32 / 14.0) * sweep2;
                        inner_pts.push(Pos2::new(o2.x + ang.cos() * r2, o2.y + ang.sin() * r2));
                    }
                }

                painter.add(Shape::line(outer_pts, stroke));
                painter.add(Shape::line(inner_pts, stroke));
            }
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
        Icon::ChevronLeft => {
            painter.add(Shape::line(
                vec![p(0.64, 0.18), p(0.32, 0.50), p(0.64, 0.82)],
                stroke,
            ));
        }
        Icon::ChevronRight => {
            painter.add(Shape::line(
                vec![p(0.36, 0.18), p(0.68, 0.50), p(0.36, 0.82)],
                stroke,
            ));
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
