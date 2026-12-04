use crate::icons::{Icon, icon_button};
use crate::intensity_window::{
    cdf_pkg_to_pos, cdf_pos_to_pkg, compute_brightness_contrast, is_integer_source,
    min_source_width, observed_package_range, observed_source_range, source_window_to_pkg,
    window_from_brightness, window_from_contrast,
};
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::widgets::{
    labeled_row, labeled_slider_f32, segmented_button, show_color_swatch_popover,
    show_dual_range_slider, srgb_to_color32,
};
use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Stroke, StrokeKind, Vec2};
use m4d_render::{Colormap, RenderMode};
use m4d_viewer::{ViewerCommand, ViewerSession};

pub fn show_channel_panel(ui: &mut egui::Ui, session: &mut ViewerSession) {
    let ch_count = session.state().channels.len();
    if ch_count == 0 {
        return;
    }
    let pal = UiPalette::from_visuals(ui.visuals());
    let ch = session.state().active_channel.min(ch_count - 1);
    let ch_info = session.manifest().channels[ch].clone();
    let app = session.state().channels[ch];
    let log_scale = session.state().histogram_log_scale;
    let rescale_sliders = session.state().rescale_sliders;
    let hist = session.histogram(ch).to_vec();

    let [obs_src_lo, obs_src_hi] = observed_source_range(&ch_info, &hist);
    let [obs_pkg_lo, obs_pkg_hi] = observed_package_range(&ch_info, &hist);
    let obs_pkg_lo_f32 = obs_pkg_lo as f32;
    let obs_pkg_hi_f32 = (obs_pkg_hi as f32).max(obs_pkg_lo_f32 + 1.0);
    let src_step = ((obs_src_hi - obs_src_lo) * 0.002).max(min_source_width(&ch_info) * 0.5);
    let src_span = (obs_src_hi - obs_src_lo).abs();
    let decimals = if is_integer_source(&ch_info) {
        0
    } else if src_span < 0.1 {
        4
    } else if src_span < 1.0 {
        3
    } else if src_span < 100.0 {
        2
    } else {
        1
    };

    ui.horizontal(|ui| {
        let mut rgb = app.color;
        if show_color_swatch_popover(ui, "ch-color-pop", &mut rgb, true) {
            session.dispatch(ViewerCommand::SetChannelColor {
                ch,
                color_srgb: rgb,
            });
        }
        ui.label(semibold_text(&ch_info.label, 14.0).color(pal.text_primary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let eye = if app.visible { Icon::Eye } else { Icon::EyeOff };
            if icon_button(
                ui,
                eye,
                24.0,
                app.visible,
                true,
                "Toggle channel visibility",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetChannelVisible {
                    ch,
                    visible: !app.visible,
                });
            }
        });
    });

    ui.add_space(6.0);
    draw_histogram(ui, &hist, &app, obs_pkg_lo, obs_pkg_hi, log_scale, &pal);

    ui.add_space(4.0);
    let avail = ui.available_width();
    let btn_w = ((avail - 12.0) * 0.25).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(ui, "Auto", false, btn_w).clicked() {
            session.auto_contrast(ch);
        }
        if segmented_button(ui, "Invert", app.invert, btn_w).clicked() {
            session.dispatch(ViewerCommand::SetChannelInvert {
                ch,
                invert: !app.invert,
            });
        }
        if segmented_button(ui, "Reset", false, btn_w).clicked() {
            session.reset_channel_window(ch);
        }
        if segmented_button(ui, "Log", log_scale, btn_w).clicked() {
            session.dispatch(ViewerCommand::SetHistogramLogScale(!log_scale));
        }
    });

    ui.add_space(6.0);
    let mut lo_src = ch_info.package_to_source(f64::from(app.window_low));
    let mut hi_src = ch_info.package_to_source(f64::from(app.window_high));
    let min_src_w = min_source_width(&ch_info);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Minimum")
                .size(11.5)
                .color(pal.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new("Maximum")
                    .size(11.5)
                    .color(pal.text_secondary),
            );
        });
    });
    ui.horizontal(|ui| {
        let lo_ch = ui
            .add(
                egui::DragValue::new(&mut lo_src)
                    .range(ch_info.source_range[0]..=ch_info.source_range[1])
                    .speed(src_step)
                    .min_decimals(decimals)
                    .max_decimals(decimals),
            )
            .changed();
        let mut hi_ch = false;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            hi_ch = ui
                .add(
                    egui::DragValue::new(&mut hi_src)
                        .range(ch_info.source_range[0]..=ch_info.source_range[1])
                        .speed(src_step)
                        .min_decimals(decimals)
                        .max_decimals(decimals),
                )
                .changed();
        });
        if lo_ch || hi_ch {
            let [new_lo, new_hi] =
                source_window_to_pkg(&ch_info, lo_src.min(hi_src), hi_src.max(lo_src + min_src_w));
            session.dispatch(ViewerCommand::SetChannelWindow {
                ch,
                low: new_lo,
                high: new_hi,
            });
        }
    });

    let mut lo_pkg = app.window_low;
    let mut hi_pkg = app.window_high;
    if rescale_sliders {
        let mut s_lo = cdf_pkg_to_pos(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(lo_pkg)) as f32;
        let mut s_hi = cdf_pkg_to_pos(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(hi_pkg)) as f32;
        if show_dual_range_slider(ui, "win-range-cdf", &mut s_lo, &mut s_hi, 0.0, 1.0) {
            lo_pkg = cdf_pos_to_pkg(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(s_lo)) as f32;
            hi_pkg = (cdf_pos_to_pkg(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(s_hi)) as f32)
                .max(lo_pkg + 1.0);
            session.dispatch(ViewerCommand::SetChannelWindow {
                ch,
                low: lo_pkg,
                high: hi_pkg,
            });
        }
    } else if show_dual_range_slider(
        ui,
        "win-range",
        &mut lo_pkg,
        &mut hi_pkg,
        obs_pkg_lo_f32,
        obs_pkg_hi_f32,
    ) {
        session.dispatch(ViewerCommand::SetChannelWindow {
            ch,
            low: lo_pkg,
            high: hi_pkg.max(lo_pkg + 1.0),
        });
    }

    ui.add_space(4.0);
    let bc =
        compute_brightness_contrast(&ch_info, &hist, app.window_low, app.window_high, app.invert);
    let mut brightness = (bc.brightness_pct as f32).clamp(-100.0, 100.0);
    if labeled_slider_f32(
        ui,
        "Brightness",
        &mut brightness,
        -100.0..=100.0,
        |v| format!("{v:.1}%"),
        false,
    ) {
        let [n_lo, n_hi] = window_from_brightness(
            &ch_info,
            &hist,
            app.window_low,
            app.window_high,
            app.invert,
            f64::from(brightness),
        );
        session.dispatch(ViewerCommand::SetChannelWindow {
            ch,
            low: n_lo,
            high: n_hi,
        });
    }

    let mut contrast = (bc.contrast as f32).clamp(0.05, bc.max_contrast as f32);
    if labeled_slider_f32(
        ui,
        "Contrast",
        &mut contrast,
        0.05..=(bc.max_contrast as f32),
        |v| format!("{v:.2}×"),
        true,
    ) {
        let [n_lo, n_hi] = window_from_contrast(
            &ch_info,
            &hist,
            app.window_low,
            app.window_high,
            f64::from(contrast),
        );
        session.dispatch(ViewerCommand::SetChannelWindow {
            ch,
            low: n_lo,
            high: n_hi,
        });
    }

    let mut gamma = app.gamma;
    if labeled_slider_f32(
        ui,
        "Gamma",
        &mut gamma,
        0.1..=10.0,
        |v| format!("{v:.2}"),
        true,
    ) {
        session.dispatch(ViewerCommand::SetChannelGamma { ch, gamma });
    }

    let mut opacity = app.opacity;
    if labeled_slider_f32(
        ui,
        "Opacity",
        &mut opacity,
        0.0..=1.0,
        |v| format!("{:.0}%", v * 100.0),
        false,
    ) {
        session.dispatch(ViewerCommand::SetChannelOpacity { ch, opacity });
    }

    ui.add_space(4.0);
    labeled_row(ui, "LUT", |ui| {
        egui::ComboBox::from_id_salt("ch-lut")
            .width(128.0)
            .selected_text(app.colormap.name())
            .show_ui(ui, |ui| {
                for lut in Colormap::ALL {
                    if ui
                        .selectable_label(app.colormap == lut, lut.name())
                        .clicked()
                    {
                        session.dispatch(ViewerCommand::SetChannelColormap { ch, colormap: lut });
                    }
                }
            });
    });

    let mut rescale = rescale_sliders;
    if ui.checkbox(&mut rescale, "Rescale sliders").changed() {
        session.dispatch(ViewerCommand::SetRescaleSliders(rescale));
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    section_heading(ui, "3D Mode");
    let mode_w = ((ui.available_width() - 8.0) / 3.0).max(52.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (m, lbl) in [
            (RenderMode::Mip, "MIP"),
            (RenderMode::Dvr, "DVR"),
            (RenderMode::Iso, "ISO"),
        ] {
            if segmented_button(ui, lbl, app.mode == m, mode_w).clicked() {
                session.dispatch(ViewerCommand::SetChannelMode { ch, mode: m });
            }
        }
    });

    match app.mode {
        RenderMode::Mip => {}
        RenderMode::Dvr => {
            ui.add_space(4.0);
            let mut dens = app.dvr_density;
            if labeled_slider_f32(
                ui,
                "DVR density",
                &mut dens,
                0.001..=100.0,
                |v| format!("{v:.3}"),
                true,
            ) {
                session.dispatch(ViewerCommand::SetChannelDvrDensity { ch, density: dens });
            }
        }
        RenderMode::Iso => {
            ui.add_space(4.0);
            let mut iso_lo_src = ch_info.package_to_source(f64::from(app.iso_low));
            let mut iso_hi_src = ch_info.package_to_source(f64::from(app.iso_high));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("ISO min")
                        .size(11.5)
                        .color(pal.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("ISO max")
                            .size(11.5)
                            .color(pal.text_secondary),
                    );
                });
            });
            ui.horizontal(|ui| {
                let c1 = ui
                    .add(
                        egui::DragValue::new(&mut iso_lo_src)
                            .range(ch_info.source_range[0]..=ch_info.source_range[1])
                            .speed(src_step)
                            .max_decimals(decimals),
                    )
                    .changed();
                let mut c2 = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    c2 = ui
                        .add(
                            egui::DragValue::new(&mut iso_hi_src)
                                .range(ch_info.source_range[0]..=ch_info.source_range[1])
                                .speed(src_step)
                                .max_decimals(decimals),
                        )
                        .changed();
                });
                if c1 || c2 {
                    let lo_p = ch_info.source_to_package(iso_lo_src.min(iso_hi_src)) as f32;
                    let hi_p = ch_info.source_to_package(iso_hi_src.max(iso_lo_src)) as f32;
                    session.dispatch(ViewerCommand::SetChannelIso {
                        ch,
                        low: lo_p,
                        high: hi_p,
                    });
                }
            });

            let mut iso_lo_pkg = app.iso_low;
            let mut iso_hi_pkg = app.iso_high;
            if rescale_sliders {
                let mut s_lo =
                    cdf_pkg_to_pos(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(iso_lo_pkg)) as f32;
                let mut s_hi =
                    cdf_pkg_to_pos(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(iso_hi_pkg)) as f32;
                if show_dual_range_slider(ui, "iso-range-cdf", &mut s_lo, &mut s_hi, 0.0, 1.0) {
                    iso_lo_pkg =
                        cdf_pos_to_pkg(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(s_lo)) as f32;
                    iso_hi_pkg = (cdf_pos_to_pkg(&hist, obs_pkg_lo, obs_pkg_hi, f64::from(s_hi))
                        as f32)
                        .max(iso_lo_pkg);
                    session.dispatch(ViewerCommand::SetChannelIso {
                        ch,
                        low: iso_lo_pkg,
                        high: iso_hi_pkg,
                    });
                }
            } else if show_dual_range_slider(
                ui,
                "iso-range",
                &mut iso_lo_pkg,
                &mut iso_hi_pkg,
                obs_pkg_lo_f32,
                obs_pkg_hi_f32,
            ) {
                session.dispatch(ViewerCommand::SetChannelIso {
                    ch,
                    low: iso_lo_pkg,
                    high: iso_hi_pkg.max(iso_lo_pkg),
                });
            }
        }
    }
}

fn draw_histogram(
    ui: &mut egui::Ui,
    hist: &[u64],
    app: &m4d_render::ChannelAppearance,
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

    let inner = rect.shrink(2.0);
    let pkg_span = (obs_pkg_hi - obs_pkg_lo).max(1.0);

    if !hist.is_empty() {
        let cols = 128usize;
        let mut buckets = [0u64; 128];
        let i0 = (obs_pkg_lo.floor() as usize).min(hist.len().saturating_sub(1));
        let i1 = (obs_pkg_hi.ceil() as usize).min(hist.len().saturating_sub(1));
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

    let lo_f = ((f64::from(app.window_low) - obs_pkg_lo) / pkg_span).clamp(0.0, 1.0) as f32;
    let hi_f = ((f64::from(app.window_high) - obs_pkg_lo) / pkg_span).clamp(0.0, 1.0) as f32;
    let inv_gamma = 1.0 / app.gamma.clamp(0.1, 10.0);
    let mut curve_pts = Vec::with_capacity(65);
    for i in 0..=64 {
        let u = i as f32 / 64.0;
        let t = ((u - lo_f) / (hi_f - lo_f).max(1e-5)).clamp(0.0, 1.0);
        let y_norm = if app.invert {
            1.0 - t.powf(inv_gamma)
        } else {
            t.powf(inv_gamma)
        };
        curve_pts.push(Pos2::new(
            inner.left() + u * inner.width(),
            inner.bottom() - y_norm * (inner.height() - 4.0) - 1.0,
        ));
    }
    painter.add(egui::Shape::line(
        curve_pts,
        Stroke::new(1.5, pal.text_primary.gamma_multiply(0.9)),
    ));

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
