use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, tip_allocate_interactive, tip_drag_value, with_tooltip};
use crate::widgets::segmented_button;
use egui::{
    Color32, CornerRadius, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, epaint::Vertex,
};
use m4d_render::{Colormap, sample_colormap_srgb};

pub const COLOR_PRESETS: [(&str, [f32; 3]); 7] = [
    ("Green", [0.0, 1.0, 0.0]),
    ("Magenta", [1.0, 0.0, 1.0]),
    ("Cyan", [0.0, 1.0, 1.0]),
    ("Yellow", [1.0, 1.0, 0.0]),
    ("Red", [1.0, 0.0, 0.0]),
    ("Blue", [0.0, 0.0, 1.0]),
    ("White", [1.0, 1.0, 1.0]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChannelColorTab {
    Tint,
    Colormap,
}

pub fn rgb_to_hsv(rgb: [f32; 3]) -> [f32; 3] {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { d / max };
    [h, s, max]
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r + m, g + m, b + m]
}

pub fn srgb_to_color32(rgb: [f32; 3]) -> Color32 {
    let r = if rgb[0].is_finite() {
        rgb[0].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let g = if rgb[1].is_finite() {
        rgb[1].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let b = if rgb[2].is_finite() {
        rgb[2].clamp(0.0, 1.0)
    } else {
        0.0
    };
    Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

pub fn paint_channel_swatch(
    painter: &egui::Painter,
    rect: Rect,
    corner_radius: f32,
    rgb: [f32; 3],
    colormap: Colormap,
    stroke: Stroke,
) {
    if !rect.is_positive() {
        return;
    }
    let r = corner_radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if colormap == Colormap::Tint {
        painter.rect_filled(rect, r, srgb_to_color32(rgb));
        if stroke.width > 0.0 {
            painter.rect_stroke(rect, r, stroke, StrokeKind::Inside);
        }
        return;
    }

    const STEPS: usize = 28;
    let w = rect.width();
    let mut xs = Vec::with_capacity(STEPS + 3);
    for i in 0..=STEPS {
        xs.push(rect.left() + (i as f32 / STEPS as f32) * w);
    }
    if r > 0.0 {
        xs.push(rect.left() + r);
        xs.push(rect.right() - r);
    }
    xs.sort_by(f32::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1e-3);

    let mut mesh = Mesh::default();
    mesh.vertices.reserve(xs.len() * 2);
    mesh.indices.reserve(xs.len().saturating_sub(1) * 6);

    for (idx, &x) in xs.iter().enumerate() {
        let dy = if r > 0.0 && x < rect.left() + r {
            let dx = (rect.left() + r) - x;
            r - (r * r - dx * dx).max(0.0).sqrt()
        } else if r > 0.0 && x > rect.right() - r {
            let dx = x - (rect.right() - r);
            r - (r * r - dx * dx).max(0.0).sqrt()
        } else {
            0.0
        };
        let t = ((x - rect.left()) / w).clamp(0.0, 1.0);
        let col = srgb_to_color32(sample_colormap_srgb(colormap, t));
        let top = (rect.top() + dy).min(rect.center().y);
        let bot = (rect.bottom() - dy).max(rect.center().y);
        let base = (idx * 2) as u32;
        mesh.vertices
            .push(Vertex::untextured(Pos2::new(x, top), col));
        mesh.vertices
            .push(Vertex::untextured(Pos2::new(x, bot), col));
        if idx > 0 {
            let prev = base - 2;
            mesh.indices
                .extend_from_slice(&[prev, prev + 1, base, prev + 1, base + 1, base]);
        }
    }

    painter.add(Shape::mesh(mesh));
    if stroke.width > 0.0 {
        painter.rect_stroke(rect, r, stroke, StrokeKind::Inside);
    }
}

pub fn show_color_swatch_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    rgb: &mut [f32; 3],
    enabled: bool,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let eff_enabled = enabled && ui.is_enabled();
    let kind = if eff_enabled {
        InteractiveSense::Click
    } else {
        InteractiveSense::Hover
    };
    let ((), resp) = tip_allocate_interactive(
        ui,
        Vec2::new(26.0, 20.0),
        kind,
        "Change color",
        |ui, rect, resp| {
            if ui.is_rect_visible(rect) {
                let border = if eff_enabled && resp.hovered() {
                    pal.indicator
                } else {
                    pal.border_strong
                };
                paint_channel_swatch(
                    ui.painter(),
                    rect,
                    3.0,
                    *rgb,
                    Colormap::Tint,
                    Stroke::new(1.0, border),
                );
            }
            (
                (),
                egui::WidgetInfo::labeled(egui::Role::Button, eff_enabled, "Color"),
            )
        },
    );
    let popup_id = ui.make_persistent_id(id_salt);
    if !eff_enabled {
        egui::Popup::close_id(ui.ctx(), popup_id);
        return false;
    }

    let mut changed = false;
    egui::Popup::from_toggle_button_response(&resp)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(222.0);
            changed = show_hsv_color_picker(ui, rgb);
        });
    changed
}

pub fn show_channel_color_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    rgb: &mut [f32; 3],
    colormap: &mut Colormap,
    enabled: bool,
) -> (bool, bool) {
    let pal = UiPalette::from_visuals(ui.visuals());
    let eff_enabled = enabled && ui.is_enabled();
    let kind = if eff_enabled {
        InteractiveSense::Click
    } else {
        InteractiveSense::Hover
    };
    let ((), resp) = tip_allocate_interactive(
        ui,
        Vec2::new(26.0, 20.0),
        kind,
        "Change color or colormap",
        |ui, rect, resp| {
            if ui.is_rect_visible(rect) {
                let border = if eff_enabled && resp.hovered() {
                    pal.indicator
                } else {
                    pal.border_strong
                };
                paint_channel_swatch(
                    ui.painter(),
                    rect,
                    3.0,
                    *rgb,
                    *colormap,
                    Stroke::new(1.0, border),
                );
            }
            (
                (),
                egui::WidgetInfo::labeled(egui::Role::Button, eff_enabled, "Color"),
            )
        },
    );
    let popup_id = ui.make_persistent_id(id_salt);
    let tab_key = popup_id.with("tab");
    if !eff_enabled {
        egui::Popup::close_id(ui.ctx(), popup_id);
        ui.ctx().data_mut(|d| d.remove::<ChannelColorTab>(tab_key));
        return (false, false);
    }

    if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        ui.ctx().data_mut(|d| d.remove::<ChannelColorTab>(tab_key));
    }

    let mut rgb_changed = false;
    let mut cmap_changed = false;
    egui::Popup::from_toggle_button_response(&resp)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(222.0);
            let mut tab = ui
                .ctx()
                .data(|d| d.get_temp::<ChannelColorTab>(tab_key))
                .unwrap_or(if *colormap == Colormap::Tint {
                    ChannelColorTab::Tint
                } else {
                    ChannelColorTab::Colormap
                });

            let half_w = (222.0 - 4.0) * 0.5;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(
                    ui,
                    "Tint",
                    tab == ChannelColorTab::Tint,
                    half_w,
                    "Colorize channel with a single tint color",
                )
                .clicked()
                {
                    tab = ChannelColorTab::Tint;
                    if *colormap != Colormap::Tint {
                        *colormap = Colormap::Tint;
                        cmap_changed = true;
                    }
                }
                if segmented_button(
                    ui,
                    "Colormap",
                    tab == ChannelColorTab::Colormap,
                    half_w,
                    "Colorize channel with a gradient colormap",
                )
                .clicked()
                {
                    tab = ChannelColorTab::Colormap;
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(tab_key, tab));

            ui.add_space(6.0);
            match tab {
                ChannelColorTab::Tint => {
                    if show_hsv_color_picker(ui, rgb) {
                        rgb_changed = true;
                        if *colormap != Colormap::Tint {
                            *colormap = Colormap::Tint;
                            cmap_changed = true;
                        }
                    }
                }
                ChannelColorTab::Colormap => {
                    let pal = UiPalette::from_visuals(ui.visuals());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for cmap in Colormap::GRADIENT_MAPS {
                            let selected = *colormap == cmap;
                            let ((), sq_resp) = tip_allocate_interactive(
                                ui,
                                Vec2::splat(26.0),
                                InteractiveSense::Click,
                                cmap.name(),
                                |ui, sq, sq_resp| {
                                    let stroke = if selected {
                                        Stroke::new(2.0, pal.text_primary)
                                    } else if sq_resp.hovered() {
                                        Stroke::new(1.5, pal.indicator)
                                    } else {
                                        Stroke::new(1.0, pal.border_strong)
                                    };
                                    paint_channel_swatch(
                                        ui.painter(),
                                        sq,
                                        3.0,
                                        [1.0; 3],
                                        cmap,
                                        stroke,
                                    );
                                    (
                                        (),
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Button,
                                            true,
                                            cmap.name(),
                                        ),
                                    )
                                },
                            );
                            if sq_resp.clicked() {
                                *colormap = cmap;
                                cmap_changed = true;
                            }
                        }
                    });
                }
            }
        });

    if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        ui.ctx().data_mut(|d| d.remove::<ChannelColorTab>(tab_key));
    }

    (rgb_changed, cmap_changed)
}

pub fn show_hsv_color_picker(ui: &mut egui::Ui, rgb: &mut [f32; 3]) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (name, preset) in COLOR_PRESETS {
            let selected = (rgb[0] - preset[0]).abs()
                + (rgb[1] - preset[1]).abs()
                + (rgb[2] - preset[2]).abs()
                < 0.08;
            let ((), resp) = tip_allocate_interactive(
                ui,
                Vec2::splat(26.0),
                InteractiveSense::Click,
                name,
                |ui, rect, resp| {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(3), srgb_to_color32(preset));
                    let stroke = if selected {
                        Stroke::new(2.0, pal.text_primary)
                    } else if resp.hovered() {
                        Stroke::new(1.5, pal.indicator)
                    } else {
                        Stroke::new(1.0, pal.border_strong)
                    };
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(3),
                        stroke,
                        StrokeKind::Inside,
                    );
                    (
                        (),
                        egui::WidgetInfo::labeled(egui::Role::Button, true, name),
                    )
                },
            );
            if resp.clicked() {
                *rgb = preset;
                changed = true;
            }
        }
    });

    ui.add_space(6.0);
    let [mut h, mut s, v] = rgb_to_hsv(*rgb);
    let v_eff = v.max(0.95);
    ui.horizontal(|ui| {
        let wheel_size = 112.0;
        let (wheel_changed, _) = tip_allocate_interactive(
            ui,
            Vec2::splat(wheel_size),
            InteractiveSense::ClickAndDrag,
            "Drag on color wheel to choose hue and saturation",
            |ui, rect, resp| {
                let center = rect.center();
                let radius = wheel_size * 0.46;
                let painter = ui.painter();
                let mut local_changed = false;

                let segs = 48;
                let rings = 10;
                for r_i in 0..rings {
                    let r0 = radius * (r_i as f32 / rings as f32);
                    let r1 = radius * ((r_i + 1) as f32 / rings as f32);
                    let sat_mid = (r_i as f32 + 0.5) / rings as f32;
                    for i in 0..segs {
                        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
                        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
                        let hue_deg = ((i as f32 + 0.5) / segs as f32) * 360.0;
                        let col = srgb_to_color32(hsv_to_rgb(hue_deg, sat_mid, 1.0));
                        let pts = vec![
                            Pos2::new(center.x + a0.cos() * r0, center.y + a0.sin() * r0),
                            Pos2::new(center.x + a0.cos() * r1, center.y + a0.sin() * r1),
                            Pos2::new(center.x + a1.cos() * r1, center.y + a1.sin() * r1),
                            Pos2::new(center.x + a1.cos() * r0, center.y + a1.sin() * r0),
                        ];
                        painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
                    }
                }
                painter.circle_stroke(center, radius, Stroke::new(1.0, pal.border_strong));

                if (resp.clicked() || resp.dragged())
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    let d = pos - center;
                    let dist = d.length();
                    h = d.y.atan2(d.x).to_degrees().rem_euclid(360.0);
                    s = (dist / radius).clamp(0.0, 1.0);
                    *rgb = hsv_to_rgb(h, s, v_eff);
                    local_changed = true;
                    resp.mark_changed();
                }

                let ang = h.to_radians();
                let handle = Pos2::new(
                    center.x + ang.cos() * s * radius,
                    center.y + ang.sin() * s * radius,
                );
                painter.circle_filled(handle, 5.0, srgb_to_color32(*rgb));
                painter.circle_stroke(handle, 5.0, Stroke::new(1.5, Color32::WHITE));
                painter.circle_stroke(handle, 6.2, Stroke::new(1.0, Color32::BLACK));
                (
                    local_changed,
                    egui::WidgetInfo::labeled(egui::Role::Slider, true, "Color wheel"),
                )
            },
        );
        changed |= wheel_changed;

        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let h_tip = "Hue angle in degrees (0–360)";
                with_tooltip(ui.add_sized([14.0, 22.0], egui::Label::new("H")), h_tip);
                if tip_drag_value(
                    ui,
                    &mut h,
                    |dv| {
                        dv.range(0.0..=360.0)
                            .speed(1.0)
                            .fixed_decimals(0)
                            .suffix("°")
                            .min_size(Vec2::new(72.0, 22.0))
                            .clip_text(true)
                    },
                    h_tip,
                )
                .changed()
                {
                    *rgb = hsv_to_rgb(h, s, v_eff);
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                let s_tip = "Color saturation percentage (0–100%)";
                with_tooltip(ui.add_sized([14.0, 22.0], egui::Label::new("S")), s_tip);
                let mut s_pct = s * 100.0;
                if tip_drag_value(
                    ui,
                    &mut s_pct,
                    |dv| {
                        dv.range(0.0..=100.0)
                            .speed(1.0)
                            .fixed_decimals(0)
                            .suffix("%")
                            .min_size(Vec2::new(72.0, 22.0))
                            .clip_text(true)
                    },
                    s_tip,
                )
                .changed()
                {
                    s = s_pct / 100.0;
                    *rgb = hsv_to_rgb(h, s, v_eff);
                    changed = true;
                }
            });
        });
    });
    changed
}
