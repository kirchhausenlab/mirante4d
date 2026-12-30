use crate::intensity_window::HistogramScale;
use crate::theme::UiPalette;
use crate::tooltips::{allocate_hover_exact_size, with_tooltip};
use crate::widgets::SLIDER_TRACK_PAD;
use egui::{Color32, CornerRadius, Mesh, Pos2, Shape, Stroke, StrokeKind, Vec2, epaint::Vertex};
use m4d_render::{ChannelAppearance, Colormap, RenderMode, sample_colormap_srgb};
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

fn clamp_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn composite_bar_color(bar_srgb: [f32; 3], opacity: f32, pal: &UiPalette) -> Color32 {
    let bg = [
        f32::from(pal.background.r()) / 255.0,
        f32::from(pal.background.g()) / 255.0,
        f32::from(pal.background.b()) / 255.0,
    ];
    let neutral = if pal.dark {
        [0.65, 0.69, 0.71]
    } else {
        [0.27, 0.31, 0.35]
    };
    let clean = [
        clamp_unit(bar_srgb[0]),
        clamp_unit(bar_srgb[1]),
        clamp_unit(bar_srgb[2]),
    ];
    let fill_alpha = opacity * if pal.dark { 0.55 } else { 0.72 };
    let over_bg = lerp_rgb(bg, clean, fill_alpha);
    let out = lerp_rgb(over_bg, neutral, 0.15);
    Color32::from_rgb(
        (out[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (out[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (out[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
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
    let (rect, resp) = allocate_hover_exact_size(ui, desired);
    with_tooltip(
        resp,
        "Channel intensity histogram and display transfer curve",
    );
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        CornerRadius::same(3),
        pal.background,
        Stroke::new(1.0, pal.border),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(SLIDER_TRACK_PAD, 2.0));
    let pkg_span = (obs_pkg_hi - obs_pkg_lo).max(1e-9);
    let lo_f = (f64::from(app.window_low) - obs_pkg_lo) / pkg_span;
    let hi_f = (f64::from(app.window_high) - obs_pkg_lo) / pkg_span;
    let span_f = (hi_f - lo_f).max(1e-12);
    let inv_gamma = 1.0 / f64::from(app.gamma.clamp(0.1, 10.0));
    let opacity = if app.opacity.is_finite() {
        app.opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };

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
        let mut mesh = Mesh::default();
        let tint_col = composite_bar_color(app.color, opacity, pal);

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
            let x1 = inner.left() + ((i + 1) as f32) * bar_w;
            let y0 = inner.bottom() - h_frac * (inner.height() - 4.0);
            if y0 >= inner.bottom() {
                continue;
            }
            let fill = if app.colormap == Colormap::Tint {
                tint_col
            } else {
                let u = (i as f64 + 0.5) / (cols as f64);
                let mut t = ((u - lo_f) / span_f).clamp(0.0, 1.0);
                if app.invert {
                    t = 1.0 - t;
                }
                let mapped = t.powf(inv_gamma) as f32;
                composite_bar_color(sample_colormap_srgb(app.colormap, mapped), opacity, pal)
            };
            let base = mesh.vertices.len() as u32;
            mesh.vertices
                .push(Vertex::untextured(Pos2::new(x0, y0), fill));
            mesh.vertices
                .push(Vertex::untextured(Pos2::new(x1, y0), fill));
            mesh.vertices
                .push(Vertex::untextured(Pos2::new(x1, inner.bottom()), fill));
            mesh.vertices
                .push(Vertex::untextured(Pos2::new(x0, inner.bottom()), fill));
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        if !mesh.indices.is_empty() {
            painter.add(Shape::mesh(mesh));
        }
    }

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
    painter.add(Shape::line(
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
