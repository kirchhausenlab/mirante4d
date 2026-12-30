use crate::slider_widgets::{
    SLIDER_HANDLE_RADIUS, SLIDER_HEIGHT, SLIDER_TRACK_PAD, dim_if, slider_handle_style,
};
use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, tip_allocate_interactive};
use egui::{Pos2, Rect, Shape, Vec2};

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
    tooltip: &str,
) -> Option<DualRangeHandle> {
    let span = (max - min).max(1e-6);
    let overflow = [*low < min - span * 1e-4, *high > max + span * 1e-4];
    show_dual_range_slider_with_overflow(ui, id_salt, low, high, min, max, overflow, tooltip)
}

#[allow(clippy::too_many_arguments)]
pub fn show_dual_range_slider_with_overflow(
    ui: &mut egui::Ui,
    id_salt: &str,
    low: &mut f32,
    high: &mut f32,
    min: f32,
    max: f32,
    overflow: [bool; 2],
    tooltip: &str,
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
    let kind = if enabled {
        InteractiveSense::ClickAndDrag
    } else {
        InteractiveSense::Hover
    };

    let (changed, _) = tip_allocate_interactive(ui, desired, kind, tooltip, |ui, rect, resp| {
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
        if changed.is_some() {
            resp.mark_changed();
        }

        let hovered_handle = if enabled && resp.hovered() && active.is_none() {
            resp.hover_pos().map(|pos| pick_handle(pos.x))
        } else {
            None
        };

        let painter = ui.painter();
        let track_rect =
            Rect::from_min_max(Pos2::new(x0, track_y - 2.0), Pos2::new(x1, track_y + 2.0));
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
        (changed, egui::WidgetInfo::new(egui::Role::Slider))
    });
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
