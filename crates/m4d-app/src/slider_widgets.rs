use crate::theme::UiPalette;
use egui::{Color32, Event, ImeEvent, Key, Pos2, Rect, Sense, Shape, Stroke, Vec2};

pub const DUAL_RANGE_TRACK_PAD: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualRangeHandle {
    Low,
    High,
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
    let span = (max - min).max(1e-6);
    let desired = Vec2::new(ui.available_width().max(100.0), 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let track_y = rect.center().y;
    let x0 = rect.left() + DUAL_RANGE_TRACK_PAD;
    let x1 = (rect.right() - DUAL_RANGE_TRACK_PAD).max(x0 + 1.0);
    let track_w = x1 - x0;

    let mut changed = None;
    let state_id = ui.make_persistent_id(id_salt).with("active_handle");
    let mut active: Option<u8> = ui.data_mut(|d| d.get_temp::<u8>(state_id));

    let norm_lo = ((*low - min) / span).clamp(0.0, 1.0);
    let norm_hi = ((*high - min) / span).clamp(0.0, 1.0);
    let hx_lo = x0 + norm_lo * track_w;
    let hx_hi = x0 + norm_hi * track_w;

    if (resp.drag_started() || resp.clicked())
        && let Some(pos) = ui
            .input(|i| i.pointer.press_origin())
            .or_else(|| resp.interact_pointer_pos())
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
                changed = Some(DualRangeHandle::Low);
            }
            _ => {
                *high = v.max(*low);
                changed = Some(DualRangeHandle::High);
            }
        }
    }
    if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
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

    let r = 5.5;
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

    if overflow[0] {
        painter.text(
            Pos2::new(rect.left() + 1.0, track_y),
            egui::Align2::LEFT_CENTER,
            "‹",
            egui::FontId::proportional(11.0),
            pal.indicator,
        );
    }
    if overflow[1] {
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
    let mut slider = egui::Slider::new(value, range)
        .clamping(egui::SliderClamping::Edits)
        .show_value(false);
    if logarithmic {
        slider = slider.logarithmic(true);
    }
    let changed = ui.add(slider).changed();
    ui.spacing_mut().slider_width = prev_w;
    changed
}

pub fn labeled_slider_f64_text(
    ui: &mut egui::Ui,
    label: &str,
    value_text: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    logarithmic: bool,
    smart_aim: bool,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    if !value.is_finite() {
        *value = *range.start();
    }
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
    let mut slider = egui::Slider::new(value, range)
        .clamping(egui::SliderClamping::Edits)
        .smart_aim(smart_aim)
        .show_value(false);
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
        .add(
            egui::Slider::new(value, range)
                .clamping(egui::SliderClamping::Edits)
                .show_value(false),
        )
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
        .add(
            egui::Slider::new(value, range)
                .clamping(egui::SliderClamping::Edits)
                .show_value(false),
        )
        .changed();
    ui.spacing_mut().slider_width = prev_w;
    changed
}
