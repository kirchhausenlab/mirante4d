use crate::theme::UiPalette;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use m4d_viewer::MemoryBudgets;

pub const COLOR_PRESETS: [(&str, [f32; 3]); 7] = [
    ("Green", [0.0, 1.0, 0.0]),
    ("Magenta", [1.0, 0.0, 1.0]),
    ("Cyan", [0.0, 1.0, 1.0]),
    ("Yellow", [1.0, 1.0, 0.0]),
    ("Red", [1.0, 0.0, 0.0]),
    ("Blue", [0.0, 0.0, 1.0]),
    ("White", [1.0, 1.0, 1.0]),
];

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
    Color32::from_rgb(
        (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

pub fn show_color_swatch_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    rgb: &mut [f32; 3],
    enabled: bool,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 20.0), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Color"));
    if ui.is_rect_visible(rect) {
        let border = if enabled && resp.hovered() {
            pal.indicator
        } else {
            pal.border_strong
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(3),
            srgb_to_color32(*rgb),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }
    let resp = resp.on_hover_text("Change color");
    if !enabled {
        return false;
    }

    let popup_id = ui.make_persistent_id(id_salt);
    let mut changed = false;
    egui::Popup::from_toggle_button_response(&resp)
        .id(popup_id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(222.0);
            changed = show_hsv_color_picker(ui, rgb);
        });
    changed
}

pub fn show_hsv_color_picker(ui: &mut egui::Ui, rgb: &mut [f32; 3]) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (name, preset) in COLOR_PRESETS {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
            let selected = (rgb[0] - preset[0]).abs()
                + (rgb[1] - preset[1]).abs()
                + (rgb[2] - preset[2]).abs()
                < 0.08;
            ui.painter()
                .rect_filled(rect, CornerRadius::same(3), srgb_to_color32(preset));
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(3),
                Stroke::new(
                    if selected { 2.0 } else { 1.0 },
                    if selected {
                        pal.text_primary
                    } else {
                        pal.border_strong
                    },
                ),
                StrokeKind::Inside,
            );
            if resp.on_hover_text(name).clicked() {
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
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(wheel_size), Sense::click_and_drag());
        let center = rect.center();
        let radius = wheel_size * 0.46;
        let painter = ui.painter();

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
            changed = true;
        }

        let ang = h.to_radians();
        let handle = Pos2::new(
            center.x + ang.cos() * s * radius,
            center.y + ang.sin() * s * radius,
        );
        painter.circle_filled(handle, 5.0, srgb_to_color32(*rgb));
        painter.circle_stroke(handle, 5.0, Stroke::new(1.5, Color32::WHITE));
        painter.circle_stroke(handle, 6.2, Stroke::new(1.0, Color32::BLACK));

        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("H");
                if ui
                    .add(
                        egui::DragValue::new(&mut h)
                            .range(0.0..=360.0)
                            .speed(1.0)
                            .fixed_decimals(0)
                            .suffix("°"),
                    )
                    .changed()
                {
                    *rgb = hsv_to_rgb(h, s, v_eff);
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("S");
                let mut s_pct = s * 100.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut s_pct)
                            .range(0.0..=100.0)
                            .speed(1.0)
                            .fixed_decimals(0)
                            .suffix("%"),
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

pub fn show_dual_range_slider(
    ui: &mut egui::Ui,
    id_salt: &str,
    low: &mut f32,
    high: &mut f32,
    min: f32,
    max: f32,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let span = (max - min).max(1e-6);
    let desired = Vec2::new(ui.available_width().max(100.0), 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let track_y = rect.center().y;
    let pad = 8.0;
    let x0 = rect.left() + pad;
    let x1 = (rect.right() - pad).max(x0 + 1.0);
    let track_w = x1 - x0;

    let mut changed = false;
    let state_id = ui.make_persistent_id(id_salt).with("active_handle");
    let mut active: Option<u8> = ui.data_mut(|d| d.get_temp::<u8>(state_id));

    let norm_lo = ((*low - min) / span).clamp(0.0, 1.0);
    let norm_hi = ((*high - min) / span).clamp(0.0, 1.0);
    let hx_lo = x0 + norm_lo * track_w;
    let hx_hi = x0 + norm_hi * track_w;

    if (resp.drag_started() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let chosen = if (hx_hi - hx_lo).abs() < 2.0 {
            if pos.x >= hx_hi { 1u8 } else { 0u8 }
        } else {
            let d_lo = (pos.x - hx_lo).abs();
            let d_hi = (pos.x - hx_hi).abs();
            if d_lo <= d_hi { 0u8 } else { 1u8 }
        };
        active = Some(chosen);
        ui.data_mut(|d| d.insert_temp::<u8>(state_id, chosen));
    }
    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let t = ((pos.x - x0) / track_w).clamp(0.0, 1.0);
        let v = min + t * span;
        match active.unwrap_or(0) {
            0 => {
                *low = v.min(*high);
                changed = true;
            }
            _ => {
                *high = v.max(*low);
                changed = true;
            }
        }
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<u8>(state_id));
        active = None;
    }

    let painter = ui.painter();
    let track_rect = Rect::from_min_max(Pos2::new(x0, track_y - 2.0), Pos2::new(x1, track_y + 2.0));
    painter.rect_filled(track_rect, 2.0, pal.slider_track);

    let n_lo = ((*low - min) / span).clamp(0.0, 1.0);
    let n_hi = ((*high - min) / span).clamp(0.0, 1.0);
    let lo_x = x0 + n_lo * track_w;
    let hi_x = x0 + n_hi * track_w;
    let fill_rect = Rect::from_min_max(
        Pos2::new(lo_x, track_y - 2.0),
        Pos2::new(hi_x, track_y + 2.0),
    );
    painter.rect_filled(fill_rect, 2.0, pal.slider_fill);

    let r = 6.5;
    paint_half_handle(
        painter,
        Pos2::new(lo_x, track_y),
        r,
        true,
        active == Some(0),
        &pal,
    );
    paint_half_handle(
        painter,
        Pos2::new(hi_x, track_y),
        r,
        false,
        active == Some(1),
        &pal,
    );

    if *low < min - span * 1e-4 {
        painter.text(
            Pos2::new(rect.left() + 1.0, track_y),
            egui::Align2::LEFT_CENTER,
            "‹",
            egui::FontId::proportional(11.0),
            pal.indicator,
        );
    }
    if *high > max + span * 1e-4 {
        painter.text(
            Pos2::new(rect.right() - 1.0, track_y),
            egui::Align2::RIGHT_CENTER,
            "›",
            egui::FontId::proportional(11.0),
            pal.indicator,
        );
    }
    changed
}

fn paint_half_handle(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    left_half: bool,
    is_active: bool,
    pal: &UiPalette,
) {
    let mut pts = Vec::with_capacity(14);
    let steps = 10;
    for i in 0..=steps {
        let frac = i as f32 / steps as f32;
        let angle = if left_half {
            std::f32::consts::FRAC_PI_2 + frac * std::f32::consts::PI
        } else {
            -std::f32::consts::FRAC_PI_2 + frac * std::f32::consts::PI
        };
        pts.push(Pos2::new(
            center.x + angle.cos() * radius,
            center.y + angle.sin() * radius,
        ));
    }
    let fill = if is_active {
        pal.text_primary
    } else if pal.dark {
        Color32::from_rgb(206, 215, 220)
    } else {
        Color32::from_rgb(252, 253, 254)
    };
    let stroke_col = if is_active {
        pal.indicator
    } else {
        pal.border_strong
    };
    painter.add(Shape::convex_polygon(
        pts,
        fill,
        Stroke::new(1.0, stroke_col),
    ));
}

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
) -> bool {
    let mut changed = false;
    let mut vram_gb = budgets.vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let mut ram_gb = budgets.ram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);

    labeled_row(ui, "Graphics cap (GB)", |ui| {
        if ui
            .add(
                egui::DragValue::new(&mut vram_gb)
                    .range(0.25..=32.0)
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
                    .range(0.5..=128.0)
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
    let is_auto = *auto_memory && *budgets == MemoryBudgets::auto_detect();
    let auto_lbl = if is_auto {
        format!("Automatic ({:.1} / {:.1} GB)", vram_gb, ram_gb)
    } else {
        "Automatic".to_string()
    };
    if ui
        .add_enabled(!is_auto, egui::Button::new(auto_lbl))
        .clicked()
    {
        *budgets = MemoryBudgets::auto_detect();
        *auto_memory = true;
        changed = true;
    }
    changed
}

pub fn labeled_row(ui: &mut egui::Ui, label: &str, add_right: impl FnOnce(&mut egui::Ui)) {
    let pal = UiPalette::from_visuals(ui.visuals());
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_right);
    });
}

pub fn labeled_slider_f32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    format_val: impl FnOnce(f32) -> String,
    logarithmic: bool,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let value_text = format_val(*value);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value_text)
                    .monospace()
                    .size(11.5)
                    .color(pal.text_primary),
            );
        });
    });
    let w = ui.available_width();
    let prev_w = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = (w - 8.0).max(80.0);
    let mut slider = egui::Slider::new(value, range).show_value(false);
    if logarithmic {
        slider = slider.logarithmic(true);
    }
    let changed = ui.add(slider).changed();
    ui.spacing_mut().slider_width = prev_w;
    changed
}

pub fn labeled_slider_i32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    format_val: impl FnOnce(i32) -> String,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let value_text = format_val(*value);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value_text)
                    .monospace()
                    .size(11.5)
                    .color(pal.text_primary),
            );
        });
    });
    let w = ui.available_width();
    let prev_w = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = (w - 8.0).max(80.0);
    let changed = ui
        .add(egui::Slider::new(value, range).show_value(false))
        .changed();
    ui.spacing_mut().slider_width = prev_w;
    changed
}

pub fn labeled_slider_u32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    format_val: impl FnOnce(u32) -> String,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    let value_text = format_val(*value);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value_text)
                    .monospace()
                    .size(11.5)
                    .color(pal.text_primary),
            );
        });
    });
    let w = ui.available_width();
    let prev_w = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = (w - 8.0).max(80.0);
    let changed = ui
        .add(egui::Slider::new(value, range).show_value(false))
        .changed();
    ui.spacing_mut().slider_width = prev_w;
    changed
}

pub fn segmented_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    width: f32,
) -> egui::Response {
    let pal = UiPalette::from_visuals(ui.visuals());
    let btn = egui::Button::new(egui::RichText::new(label).color(if selected {
        pal.text_primary
    } else {
        pal.text_secondary
    }))
    .fill(if selected { pal.highlight } else { pal.control })
    .stroke(Stroke::new(
        1.0,
        if selected { pal.indicator } else { pal.border },
    ))
    .min_size(Vec2::new(width, 24.0));
    ui.add(btn)
}
