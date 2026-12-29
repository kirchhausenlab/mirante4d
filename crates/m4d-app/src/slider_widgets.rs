use crate::theme::UiPalette;
use egui::{
    Color32, Event, EventFilter, ImeEvent, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke, Vec2,
};

pub const SLIDER_TRACK_PAD: f32 = 6.0;
const SLIDER_HEIGHT: f32 = 22.0;
const SLIDER_HANDLE_RADIUS: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualRangeHandle {
    Low,
    High,
}

fn dim_if(color: Color32, dim: Option<f32>) -> Color32 {
    match dim {
        Some(alpha) => color.gamma_multiply(alpha),
        None => color,
    }
}

fn slider_handle_style(
    pal: &UiPalette,
    is_active: bool,
    is_hovered: bool,
    is_overflow: bool,
    dim: Option<f32>,
) -> (Color32, Stroke) {
    let fill = if is_active {
        if pal.dark {
            Color32::WHITE
        } else {
            Color32::from_rgb(252, 253, 254)
        }
    } else if is_hovered {
        if pal.dark {
            Color32::WHITE
        } else {
            Color32::from_rgb(236, 242, 246)
        }
    } else if is_overflow {
        pal.indicator
    } else if pal.dark {
        Color32::from_rgb(206, 215, 220)
    } else {
        Color32::from_rgb(252, 253, 254)
    };
    let (stroke_w, stroke_col) = if is_active || is_hovered || is_overflow {
        (1.5, pal.indicator)
    } else {
        (1.0, pal.border_strong)
    };
    (
        dim_if(fill, dim),
        Stroke::new(stroke_w, dim_if(stroke_col, dim)),
    )
}

pub fn show_dual_range_slider(
    ui: &mut egui::Ui,
    id_salt: &str,
    low: &mut f32,
    high: &mut f32,
    min: f32,
    max: f32,
) -> Option<DualRangeHandle> {
    let span = (max - min).max(1e-6);
    let overflow = [*low < min - span * 1e-4, *high > max + span * 1e-4];
    show_dual_range_slider_with_overflow(ui, id_salt, low, high, min, max, overflow)
}

pub fn show_dual_range_slider_with_overflow(
    ui: &mut egui::Ui,
    id_salt: &str,
    low: &mut f32,
    high: &mut f32,
    min: f32,
    max: f32,
    overflow: [bool; 2],
) -> Option<DualRangeHandle> {
    let pal = UiPalette::from_visuals(ui.visuals());
    let degenerate = !min.is_finite() || !max.is_finite() || max <= min;
    let enabled = ui.is_enabled() && !degenerate;
    let dim = (ui.is_enabled() && degenerate).then(|| ui.visuals().disabled_alpha());
    let span = if degenerate {
        1.0
    } else {
        (max - min).max(1e-6)
    };
    let desired = Vec2::new(ui.available_width().max(80.0), SLIDER_HEIGHT);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    resp.widget_info(|| egui::WidgetInfo::new(egui::Role::Slider));
    let track_y = rect.center().y;
    let x0 = rect.left() + SLIDER_TRACK_PAD;
    let x1 = (rect.right() - SLIDER_TRACK_PAD).max(x0 + 1.0);
    let track_w = x1 - x0;

    let mut changed = None;
    let state_id = ui.make_persistent_id(id_salt).with("active_handle");
    let mut active: Option<u8> = if enabled {
        ui.data_mut(|d| d.get_temp::<u8>(state_id))
    } else {
        ui.data_mut(|d| d.remove::<u8>(state_id));
        None
    };

    let norm_of = |v: f32, fallback: f32| -> f32 {
        if degenerate || !v.is_finite() {
            fallback
        } else {
            ((v - min) / span).clamp(0.0, 1.0)
        }
    };
    let hx_lo = x0 + norm_of(*low, 0.0) * track_w;
    let hx_hi = x0 + norm_of(*high, 1.0) * track_w;

    let pick_handle = |px: f32| -> u8 {
        if (hx_hi - hx_lo).abs() < 2.0 {
            if px >= hx_hi { 1u8 } else { 0u8 }
        } else if (px - hx_lo).abs() <= (px - hx_hi).abs() {
            0u8
        } else {
            1u8
        }
    };

    if enabled {
        if (resp.drag_started() || resp.clicked())
            && let Some(pos) = ui
                .input(|i| i.pointer.press_origin())
                .or_else(|| resp.interact_pointer_pos())
        {
            let chosen = pick_handle(pos.x);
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
                    let hi_bound = if high.is_finite() { *high } else { max };
                    *low = v.min(hi_bound);
                    changed = Some(DualRangeHandle::Low);
                }
                _ => {
                    let lo_bound = if low.is_finite() { *low } else { min };
                    *high = v.max(lo_bound);
                    changed = Some(DualRangeHandle::High);
                }
            }
        }
        if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            ui.data_mut(|d| d.remove::<u8>(state_id));
            active = None;
        }
    }

    let hovered_handle = if enabled && resp.hovered() && active.is_none() {
        resp.hover_pos().map(|pos| pick_handle(pos.x))
    } else {
        None
    };

    let painter = ui.painter();
    let track_rect = Rect::from_min_max(Pos2::new(x0, track_y - 2.0), Pos2::new(x1, track_y + 2.0));
    painter.rect_filled(track_rect, 2.0, dim_if(pal.slider_track, dim));

    let lo_x = x0 + norm_of(*low, 0.0) * track_w;
    let hi_x = x0 + norm_of(*high, 1.0) * track_w;
    let fill_rect = Rect::from_min_max(
        Pos2::new(lo_x.min(hi_x), track_y - 2.0),
        Pos2::new(lo_x.max(hi_x), track_y + 2.0),
    );
    painter.rect_filled(fill_rect, 2.0, dim_if(pal.slider_fill, dim));

    paint_half_handle(
        painter,
        Pos2::new(lo_x, track_y),
        SLIDER_HANDLE_RADIUS,
        true,
        active == Some(0),
        hovered_handle == Some(0),
        overflow[0],
        dim,
        &pal,
    );
    paint_half_handle(
        painter,
        Pos2::new(hi_x, track_y),
        SLIDER_HANDLE_RADIUS,
        false,
        active == Some(1),
        hovered_handle == Some(1),
        overflow[1],
        dim,
        &pal,
    );
    changed
}

#[allow(clippy::too_many_arguments)]
fn paint_half_handle(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    left_half: bool,
    is_active: bool,
    is_hovered: bool,
    is_overflow: bool,
    dim: Option<f32>,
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
    let (fill, stroke) = slider_handle_style(pal, is_active, is_hovered, is_overflow, dim);
    painter.add(Shape::convex_polygon(pts, fill, stroke));
}

#[allow(clippy::too_many_arguments)]
fn show_single_slider_f64(
    ui: &mut egui::Ui,
    value: &mut f64,
    min: f64,
    max: f64,
    width: f32,
    logarithmic: bool,
    integer: bool,
    label: &str,
) -> egui::Response {
    let pal = UiPalette::from_visuals(ui.visuals());
    let degenerate = !min.is_finite() || !max.is_finite() || max <= min;
    let enabled = ui.is_enabled() && !degenerate;
    let dim = (ui.is_enabled() && degenerate).then(|| ui.visuals().disabled_alpha());
    let use_log = logarithmic && !degenerate && min > 0.0;

    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(width.max(40.0), SLIDER_HEIGHT), sense);
    let track_y = rect.center().y;
    let x0 = rect.left() + SLIDER_TRACK_PAD;
    let x1 = (rect.right() - SLIDER_TRACK_PAD).max(x0 + 1.0);
    let track_w = x1 - x0;

    let value_to_t = |v: f64| -> f64 {
        if degenerate || !v.is_finite() {
            return 0.0;
        }
        let clamped = v.clamp(min, max);
        if use_log {
            ((clamped.ln() - min.ln()) / (max.ln() - min.ln())).clamp(0.0, 1.0)
        } else {
            ((clamped - min) / (max - min)).clamp(0.0, 1.0)
        }
    };
    let t_to_value = |t: f64| -> f64 {
        if degenerate {
            return if min.is_finite() { min } else { 0.0 };
        }
        if t <= 0.0 {
            min
        } else if t >= 1.0 {
            max
        } else if use_log {
            (min.ln() + t * (max.ln() - min.ln())).exp()
        } else {
            min + t * (max - min)
        }
    };

    let orig = *value;
    let mut changed = false;

    if enabled {
        if (resp.clicked() || resp.dragged())
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let t = f64::from(((pos.x - x0) / track_w).clamp(0.0, 1.0));
            let mut next = t_to_value(t);
            if integer {
                next = next.round();
            }
            next = next.clamp(min, max);
            if !orig.is_finite() || (next - orig).abs() > 0.0 {
                *value = next;
                changed = true;
            }
        }

        if resp.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    resp.id,
                    EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
            let (dec, inc, home, end) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::ArrowLeft)
                        || i.consume_key(Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(Modifiers::NONE, Key::ArrowRight)
                        || i.consume_key(Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(Modifiers::NONE, Key::Home),
                    i.consume_key(Modifiers::NONE, Key::End),
                )
            });
            let next_opt = if home {
                Some(min)
            } else if end {
                Some(max)
            } else if dec || inc {
                let delta = if inc { 1.0 } else { -1.0 };
                let cur = *value;
                if (delta > 0.0 && cur.is_finite() && cur >= max)
                    || (delta < 0.0 && cur.is_finite() && cur <= min)
                {
                    None
                } else if integer {
                    let base = if cur.is_finite() { cur } else { min };
                    Some((base + delta).round().clamp(min, max))
                } else {
                    let next_t = (value_to_t(cur) + delta * 0.01).clamp(0.0, 1.0);
                    Some(t_to_value(next_t).clamp(min, max))
                }
            } else {
                None
            };
            if let Some(next) = next_opt
                && (!value.is_finite() || (next - *value).abs() > 0.0)
            {
                *value = next;
                changed = true;
            }
        }
    }

    if changed {
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::slider(enabled, *value, label));

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let t = value_to_t(*value) as f32;
        let hx = x0 + t * track_w;

        let track_rect =
            Rect::from_min_max(Pos2::new(x0, track_y - 2.0), Pos2::new(x1, track_y + 2.0));
        painter.rect_filled(track_rect, 2.0, dim_if(pal.slider_track, dim));

        if hx > x0 + 0.5 {
            let fill_rect =
                Rect::from_min_max(Pos2::new(x0, track_y - 2.0), Pos2::new(hx, track_y + 2.0));
            painter.rect_filled(fill_rect, 2.0, dim_if(pal.slider_fill, dim));
        }

        let center = Pos2::new(hx, track_y);
        if enabled && resp.has_focus() {
            painter.circle_filled(
                center,
                SLIDER_HANDLE_RADIUS + 3.0,
                pal.indicator.gamma_multiply(0.35),
            );
        }
        let is_active = enabled && (resp.dragged() || resp.has_focus());
        let is_hovered = enabled && resp.hovered();
        let (fill, stroke) = slider_handle_style(&pal, is_active, is_hovered, false, dim);
        painter.circle(center, SLIDER_HANDLE_RADIUS, fill, stroke);
    }

    resp
}

fn paint_slider_header(ui: &mut egui::Ui, label: &str, value_text: &str, pal: &UiPalette) {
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
}

fn input_has_edit_event(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.events.iter().any(|ev| match ev {
            Event::Text(_)
            | Event::Paste(_)
            | Event::Cut
            | Event::MiddleClickPaste { .. }
            | Event::AccessKitActionRequest(_) => true,
            Event::Ime(ImeEvent::Preedit { text, .. }) => !text.is_empty(),
            Event::Ime(ImeEvent::Commit(s)) => !s.is_empty(),
            Event::Ime(ImeEvent::DeleteSurrounding { .. }) => true,
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                matches!(
                    key,
                    Key::Backspace | Key::Delete | Key::ArrowUp | Key::ArrowDown
                ) || (modifiers.command && matches!(key, Key::Z | Key::Y))
                    || (modifiers.ctrl && matches!(key, Key::H | Key::K | Key::U | Key::W))
            }
            _ => false,
        })
    })
}

pub fn clamped_drag_unclamped_type_f64(
    ui: &mut egui::Ui,
    val: &mut f64,
    drag_range: [f64; 2],
    speed: f64,
    decimals: usize,
) -> bool {
    let orig_val = *val;
    let id = ui.next_auto_id();
    let grace_id = id.with("kb_grace_pass");
    let rendered_id = id.with("kb_rendered_pass");
    let bounds_id = id.with("drag_bounds");
    let dirty_id = id.with("kb_dirty");

    let had_edit_input = input_has_edit_event(ui);
    let pass = ui.ctx().cumulative_pass_nr();
    let was_unmounted = ui
        .data(|d| d.get_temp::<u64>(rendered_id))
        .is_some_and(|p| pass > p.saturating_add(1));
    let within_grace = !was_unmounted
        && ui
            .data(|d| d.get_temp::<u64>(grace_id))
            .is_some_and(|p| pass.saturating_sub(p) <= 2);
    let kb_unclamped = ui.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id))
        || within_grace
        || ui.input(|i| i.key_pressed(Key::Tab));

    let lo_b = drag_range[0].min(drag_range[1]);
    let hi_b = drag_range[0].max(drag_range[1]);
    let fresh_bounds = (orig_val.min(lo_b), orig_val.max(hi_b));
    let drag_bounds = if !ui.ctx().is_being_dragged(id) || ui.ctx().drag_started_id() == Some(id) {
        ui.data_mut(|d| d.insert_temp(bounds_id, fresh_bounds));
        fresh_bounds
    } else {
        ui.data(|d| d.get_temp::<(f64, f64)>(bounds_id))
            .unwrap_or(fresh_bounds)
    };

    let range = if kb_unclamped {
        f64::NEG_INFINITY..=f64::INFINITY
    } else {
        drag_bounds.0..=drag_bounds.1
    };

    let resp = ui.add(
        egui::DragValue::new(val)
            .range(range)
            .clamp_existing_to_range(false)
            .update_while_editing(false)
            .speed(speed)
            .min_decimals(decimals)
            .max_decimals(decimals),
    );

    let focused_now = ui.memory(|m| m.has_focus(resp.id));
    let gained_focus = resp.gained_focus();
    let lost_focus = resp.lost_focus();
    let dragged = resp.dragged();
    ui.data_mut(|d| {
        d.insert_temp(rendered_id, pass);
        if focused_now || gained_focus {
            d.insert_temp(grace_id, pass);
        } else if lost_focus || !within_grace {
            d.remove::<u64>(grace_id);
        }
        if dragged && let Some(p) = d.get_temp::<f64>(resp.id) {
            d.insert_temp::<f64>(resp.id, p.clamp(drag_bounds.0, drag_bounds.1));
        }
    });

    if was_unmounted {
        ui.data_mut(|d| d.remove::<bool>(dirty_id));
        if lost_focus && resp.changed() && !dragged {
            *val = orig_val;
            return false;
        }
    }

    let prev_dirty = ui.data(|d| d.get_temp::<bool>(dirty_id).unwrap_or(false));
    if gained_focus {
        ui.data_mut(|d| d.insert_temp(dirty_id, had_edit_input));
    } else if focused_now && had_edit_input {
        ui.data_mut(|d| d.insert_temp(dirty_id, true));
    }

    if lost_focus {
        let dirty = prev_dirty || had_edit_input;
        ui.data_mut(|d| d.remove::<bool>(dirty_id));
        let initial_parsed = egui::emath::round_to_decimals(orig_val, decimals);
        if resp.changed()
            && !dragged
            && !dirty
            && (*val - initial_parsed).abs() <= 1e-12 * initial_parsed.abs().max(1.0)
        {
            *val = orig_val;
            return false;
        }
    }

    resp.changed()
}

pub fn show_slider_u32(
    ui: &mut egui::Ui,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    width: f32,
    label: &str,
) -> egui::Response {
    let mut v = f64::from(*value);
    let resp = show_single_slider_f64(
        ui,
        &mut v,
        f64::from(*range.start()),
        f64::from(*range.end()),
        width,
        false,
        true,
        label,
    );
    if resp.changed() {
        *value = (v.round() as u32).clamp(*range.start(), *range.end());
    }
    resp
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
    if !value.is_finite() {
        *value = *range.start();
    }
    let value_text = format_val(*value);
    paint_slider_header(ui, label, &value_text, &pal);
    let mut v = f64::from(*value);
    let changed = show_single_slider_f64(
        ui,
        &mut v,
        f64::from(*range.start()),
        f64::from(*range.end()),
        ui.available_width(),
        logarithmic,
        false,
        label,
    )
    .changed();
    if changed {
        *value = v as f32;
    }
    changed
}

pub fn labeled_slider_f64_text(
    ui: &mut egui::Ui,
    label: &str,
    value_text: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    logarithmic: bool,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    if !value.is_finite() {
        *value = *range.start();
    }
    paint_slider_header(ui, label, value_text, &pal);
    show_single_slider_f64(
        ui,
        value,
        *range.start(),
        *range.end(),
        ui.available_width(),
        logarithmic,
        false,
        label,
    )
    .changed()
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
    paint_slider_header(ui, label, &value_text, &pal);
    let mut v = f64::from(*value);
    let changed = show_single_slider_f64(
        ui,
        &mut v,
        f64::from(*range.start()),
        f64::from(*range.end()),
        ui.available_width(),
        false,
        true,
        label,
    )
    .changed();
    if changed {
        *value = (v.round() as i32).clamp(*range.start(), *range.end());
    }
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
    paint_slider_header(ui, label, &value_text, &pal);
    show_slider_u32(ui, value, range, ui.available_width(), label).changed()
}
