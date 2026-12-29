use crate::intensity_window::HistogramScale;
use crate::theme::UiPalette;
use crate::widgets::{DUAL_RANGE_TRACK_PAD, srgb_to_color32};
use egui::{Color32, CornerRadius, Pos2, Sense, Stroke, StrokeKind, Vec2};
use m4d_render::{ChannelAppearance, RenderMode};
use std::sync::Arc;
use uuid::Uuid;

pub fn cached_histogram_scale(
    ui: &egui::Ui,
    pkg_id: Uuid,
    ch: usize,
    hist: &[u64],
    obs_pkg_lo: f64,
    obs_pkg_hi: f64,
) -> Arc<HistogramScale> {
    let cache_id = egui::Id::unique("m4d_histogram_scale_cache");
    if let Some((cached_pkg, cached_ch, scale)) = ui
        .ctx()
        .data(|d| d.get_temp::<(Uuid, usize, Arc<HistogramScale>)>(cache_id))
        && cached_pkg == pkg_id
        && cached_ch == ch
    {
        return scale;
    }
    let scale = Arc::new(HistogramScale::build(hist, obs_pkg_lo, obs_pkg_hi));
    ui.ctx()
        .data_mut(|d| d.insert_temp(cache_id, (pkg_id, ch, Arc::clone(&scale))));
    scale
}

pub fn draw_histogram(
    ui: &mut egui::Ui,
    hist: &[u64],
    app: &ChannelAppearance,
    obs_pkg_lo: f64,
    obs_pkg_hi: f64,
    log_scale: bool,
    pal: &UiPalette,
) {
    let desired = Vec2::new(ui.available_width().max(120.0), 84.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        CornerRadius::same(3),
        pal.background,
        Stroke::new(1.0, pal.border),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(DUAL_RANGE_TRACK_PAD, 2.0));
    let pkg_span = (obs_pkg_hi - obs_pkg_lo).max(1e-9);

    if !hist.is_empty() {
        let cols = 128usize;
        let mut buckets = [0u64; 128];
        let i0 = (obs_pkg_lo.max(0.0).floor() as usize).min(hist.len().saturating_sub(1));
        let i1 = (obs_pkg_hi.max(0.0).ceil() as usize).min(hist.len().saturating_sub(1));
        for (i, &cnt) in hist.iter().enumerate().take(i1 + 1).skip(i0) {
            if cnt == 0 {
                continue;
            }
            let norm = ((i as f64 - obs_pkg_lo) / pkg_span).clamp(0.0, 0.999999);
            let b = (norm * cols as f64) as usize;
            buckets[b] = buckets[b].saturating_add(cnt);
        }
        let max_b = buckets.iter().copied().max().unwrap_or(1).max(1) as f64;
        let denom = if log_scale { (max_b + 1.0).ln() } else { max_b };
        let bar_w = inner.width() / (cols as f32);
        let fill = srgb_to_color32(app.color).gamma_multiply(if pal.dark { 0.55 } else { 0.72 });

        for (i, &cnt) in buckets.iter().enumerate() {
            if cnt == 0 {
                continue;
            }
            let num = if log_scale {
                ((cnt as f64) + 1.0).ln()
            } else {
                cnt as f64
            };
            let h_frac = (num / denom).clamp(0.0, 1.0) as f32;
            let x0 = inner.left() + (i as f32) * bar_w;
            let y0 = inner.bottom() - h_frac * (inner.height() - 4.0);
            painter.rect_filled(
                egui::Rect::from_min_max(
                    Pos2::new(x0, y0),
                    Pos2::new(x0 + bar_w + 0.5, inner.bottom()),
                ),
                0.0,
                fill,
            );
        }
    }

    let lo_f = (f64::from(app.window_low) - obs_pkg_lo) / pkg_span;
    let hi_f = (f64::from(app.window_high) - obs_pkg_lo) / pkg_span;
    let span_f = (hi_f - lo_f).max(1e-12);
    let inv_gamma = 1.0 / f64::from(app.gamma.clamp(0.1, 10.0));
    let mut u_samples = Vec::with_capacity(131);
    for i in 0..=128 {
        u_samples.push(i as f64 / 128.0);
    }
    if lo_f > 0.0 && lo_f < 1.0 {
        u_samples.push(lo_f);
    }
    if hi_f > 0.0 && hi_f < 1.0 {
        u_samples.push(hi_f);
    }
    u_samples.sort_by(f64::total_cmp);

    let mut curve_pts = Vec::with_capacity(u_samples.len());
    for u in u_samples {
        let mut t = ((u - lo_f) / span_f).clamp(0.0, 1.0);
        if app.invert {
            t = 1.0 - t;
        }
        let y_norm = t.powf(inv_gamma) as f32;
        curve_pts.push(Pos2::new(
            inner.left() + (u as f32) * inner.width(),
            inner.bottom() - y_norm * (inner.height() - 4.0) - 1.0,
        ));
    }
    painter.add(egui::Shape::line(
        curve_pts,
        Stroke::new(1.5, pal.text_primary.gamma_multiply(0.9)),
    ));

    if lo_f < -1e-4 {
        painter.text(
            Pos2::new(rect.left() + 1.5, rect.top() + 8.0),
            egui::Align2::LEFT_CENTER,
            "‹",
            egui::FontId::proportional(11.0),
            pal.indicator,
        );
    }
    if hi_f > 1.0 + 1e-4 {
        painter.text(
            Pos2::new(rect.right() - 1.5, rect.top() + 8.0),
            egui::Align2::RIGHT_CENTER,
            "›",
            egui::FontId::proportional(11.0),
            pal.indicator,
        );
    }

    if app.mode == RenderMode::Iso {
        let iso_col = Color32::from_rgb(232, 178, 86);
        for v in [app.iso_low, app.iso_high] {
            let norm = ((f64::from(v) - obs_pkg_lo) / pkg_span).clamp(0.0, 1.0) as f32;
            let xf = inner.left() + norm * inner.width();
            let mut y = inner.top();
            while y < inner.bottom() {
                let y1 = (y + 4.0).min(inner.bottom());
                painter.line_segment(
                    [Pos2::new(xf, y), Pos2::new(xf, y1)],
                    Stroke::new(1.2, iso_col),
                );
                y += 7.0;
            }
        }
    }
}
