use crate::histogram_ui::{cached_histogram_scale, draw_histogram};
use crate::icons::{Icon, icon_button};
use crate::intensity_window::{
    compute_brightness_contrast, contrast_from_slider_pos, format_contrast, is_integer_source,
    min_source_width, observed_package_range, observed_source_range, slider_pos_from_contrast,
    source_to_package_unclamped, source_window_to_pkg, window_from_brightness,
    window_from_contrast,
};
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::tooltips::{tip_checkbox, tip_drag_value};
use crate::widgets::{
    DualRangeHandle, clamped_drag_unclamped_type_f64, labeled_slider_f32, labeled_slider_f64_text,
    segmented_button, show_channel_color_popover, show_dual_range_slider_with_overflow,
};
use egui::RichText;
use m4d_render::RenderMode;
use m4d_viewer::{ViewerCommand, ViewerSession};
use uuid::Uuid;

pub fn show_channel_panel(ui: &mut egui::Ui, session: &mut ViewerSession) {
    let ch_count = session.state().channels.len();
    if ch_count == 0 {
        return;
    }
    let ch = session.state().active_channel.min(ch_count - 1);
    let pkg_id = session.manifest().package_identifier;
    ui.push_id((pkg_id, ch), |ui| {
        show_channel_panel_inner(ui, session, pkg_id, ch);
    });
}

fn show_channel_panel_inner(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    pkg_id: Uuid,
    ch: usize,
) {
    let pal = UiPalette::from_visuals(ui.visuals());
    let ch_info = session.manifest().channels[ch].clone();
    let mut app = session.state().channels[ch];
    let log_scale = session.state().histogram_log_scale;
    let mut rescale_sliders = session.state().rescale_sliders;
    let hist = session.histogram(ch).to_vec();

    let [obs_src_lo, obs_src_hi] = observed_source_range(&ch_info, &hist);
    let [obs_pkg_lo, obs_pkg_hi] = observed_package_range(&ch_info, &hist);
    let obs_pkg_lo_f32 = obs_pkg_lo as f32;
    let obs_pkg_hi_f32 = (obs_pkg_hi as f32).max(
        (obs_pkg_lo_f32 + (obs_pkg_lo_f32.abs() * 1e-5).max(2e-4)).max(obs_pkg_lo_f32.next_up()),
    );
    let obs_span_f32 = (obs_pkg_hi_f32 - obs_pkg_lo_f32).max(2e-4);
    let min_src_w = min_source_width(&ch_info);
    let src_step = ((obs_src_hi - obs_src_lo) * 0.002).max(min_src_w * 0.5);
    let drag_speed = if is_integer_source(&ch_info) {
        src_step.max(1.0)
    } else {
        src_step
    };
    let src_span = (obs_src_hi - obs_src_lo).abs();
    let decimals = if is_integer_source(&ch_info) {
        0
    } else if src_span.is_finite() && src_span > 0.0 {
        (-src_span.log10().floor() as i32 + 2).clamp(1, 10) as usize
    } else {
        2
    };

    ui.horizontal(|ui| {
        let mut rgb = app.color;
        let mut cmap = app.colormap;
        let (rgb_ch, cmap_ch) =
            show_channel_color_popover(ui, "ch-color-pop", &mut rgb, &mut cmap, true);
        if rgb_ch {
            session.dispatch(ViewerCommand::SetChannelColor {
                ch,
                color_srgb: rgb,
            });
            app = session.state().channels[ch];
        }
        if cmap_ch {
            session.dispatch(ViewerCommand::SetChannelColormap { ch, colormap: cmap });
            app = session.state().channels[ch];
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
                app = session.state().channels[ch];
            }
        });
    });

    ui.add_space(6.0);
    draw_histogram(ui, &hist, &app, obs_pkg_lo, obs_pkg_hi, log_scale, &pal);

    ui.add_space(4.0);
    let mut discard_window_edits = false;
    let avail = ui.available_width();
    let btn_w = ((avail - 8.0) / 3.0).max(48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(
            ui,
            "Auto",
            false,
            btn_w,
            "Auto-adjust intensity window from histogram percentiles",
        )
        .clicked()
        {
            session.auto_contrast(ch);
            app = session.state().channels[ch];
            discard_window_edits = true;
        }
        if segmented_button(
            ui,
            "Invert",
            app.invert,
            btn_w,
            "Invert channel intensity mapping",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetChannelInvert {
                ch,
                invert: !app.invert,
            });
            app = session.state().channels[ch];
        }
        if segmented_button(
            ui,
            "Reset",
            false,
            btn_w,
            "Reset channel window to full observed range",
        )
        .clicked()
        {
            session.reset_channel_window(ch);
            app = session.state().channels[ch];
            discard_window_edits = true;
        }
    });

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let mut rescale = rescale_sliders;
        if tip_checkbox(
            ui,
            &mut rescale,
            "Rescale sliders",
            "Map range sliders non-linearly by histogram density",
        )
        .changed()
        {
            session.dispatch(ViewerCommand::SetRescaleSliders(rescale));
            rescale_sliders = session.state().rescale_sliders;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut log_on = log_scale;
            if tip_checkbox(ui, &mut log_on, "Log scale", "Histogram log scale").changed() {
                session.dispatch(ViewerCommand::SetHistogramLogScale(log_on));
            }
        });
    });

    ui.add_space(6.0);
    let mut lo_src = ch_info.package_to_source(f64::from(app.window_low));
    let mut hi_src = ch_info.package_to_source(f64::from(app.window_high));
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
        let lo_ch = clamped_drag_unclamped_type_f64(
            ui,
            &mut lo_src,
            ch_info.source_range,
            drag_speed,
            decimals,
            "Minimum displayed intensity value",
        );
        let mut hi_ch = false;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            hi_ch = clamped_drag_unclamped_type_f64(
                ui,
                &mut hi_src,
                ch_info.source_range,
                drag_speed,
                decimals,
                "Maximum displayed intensity value",
            );
        });
        if !discard_window_edits {
            let next_pair = if lo_ch && lo_src.is_finite() {
                Some((lo_src, hi_src.max(lo_src + min_src_w)))
            } else if hi_ch && hi_src.is_finite() {
                Some((lo_src.min(hi_src - min_src_w), hi_src))
            } else {
                None
            };
            if let Some((n_lo_src, n_hi_src)) = next_pair
                && let Some([new_lo, new_hi]) = source_window_to_pkg(&ch_info, n_lo_src, n_hi_src)
            {
                session.dispatch(ViewerCommand::SetChannelWindow {
                    ch,
                    low: new_lo,
                    high: new_hi,
                });
                app = session.state().channels[ch];
            }
        }
    });

    let min_pkg_w = ((source_to_package_unclamped(&ch_info, obs_src_lo + min_src_w) - obs_pkg_lo)
        .abs() as f32)
        .clamp(1e-4, (obs_span_f32 * 0.5).max(1e-4));
    let mut lo_pkg = app.window_low;
    let mut hi_pkg = app.window_high;
    let win_overflow = [
        lo_pkg < obs_pkg_lo_f32 - obs_span_f32 * 1e-4,
        hi_pkg > obs_pkg_hi_f32 + obs_span_f32 * 1e-4,
    ];
    let win_drag = if rescale_sliders {
        let scale = cached_histogram_scale(ui, pkg_id, ch, &hist, obs_pkg_lo, obs_pkg_hi);
        let mut s_lo = scale.pkg_to_pos(f64::from(lo_pkg)) as f32;
        let mut s_hi = scale.pkg_to_pos(f64::from(hi_pkg)) as f32;
        match show_dual_range_slider_with_overflow(
            ui,
            "win-range-cdf",
            &mut s_lo,
            &mut s_hi,
            0.0,
            1.0,
            win_overflow,
            "Adjust minimum and maximum display intensity window",
        ) {
            Some(DualRangeHandle::Low) => Some((
                DualRangeHandle::Low,
                scale.pos_to_pkg(f64::from(s_lo)) as f32,
            )),
            Some(DualRangeHandle::High) => Some((
                DualRangeHandle::High,
                scale.pos_to_pkg(f64::from(s_hi)) as f32,
            )),
            None => None,
        }
    } else {
        match show_dual_range_slider_with_overflow(
            ui,
            "win-range",
            &mut lo_pkg,
            &mut hi_pkg,
            obs_pkg_lo_f32,
            obs_pkg_hi_f32,
            win_overflow,
            "Adjust minimum and maximum display intensity window",
        ) {
            Some(DualRangeHandle::Low) => Some((DualRangeHandle::Low, lo_pkg)),
            Some(DualRangeHandle::High) => Some((DualRangeHandle::High, hi_pkg)),
            None => None,
        }
    };
    if let Some((handle, cand)) = win_drag {
        match handle {
            DualRangeHandle::Low => {
                let min_gap_lo = min_pkg_w.max((app.window_high.abs() * 1.1e-5).max(1.1e-4));
                let mut max_lo = (app.window_high - min_gap_lo)
                    .max(-f32::MAX)
                    .min(app.window_high.next_down());
                while max_lo.is_finite()
                    && (max_lo + (max_lo.abs() * 1e-5).max(1e-4)).max(max_lo.next_up())
                        > app.window_high
                {
                    max_lo = max_lo.next_down();
                }
                let new_lo = cand.min(max_lo);
                if new_lo.is_finite() {
                    session.dispatch(ViewerCommand::SetChannelWindow {
                        ch,
                        low: new_lo,
                        high: app.window_high,
                    });
                    app = session.state().channels[ch];
                }
            }
            DualRangeHandle::High => {
                let min_gap_hi = min_pkg_w.max((app.window_low.abs() * 1.1e-5).max(1.1e-4));
                let min_hi = (app.window_low + min_gap_hi)
                    .min(f32::MAX)
                    .max(app.window_low.next_up());
                let new_hi = cand.max(min_hi);
                if new_hi.is_finite() {
                    session.dispatch(ViewerCommand::SetChannelWindow {
                        ch,
                        low: app.window_low,
                        high: new_hi,
                    });
                    app = session.state().channels[ch];
                }
            }
        }
    }

    ui.add_space(4.0);
    let bc =
        compute_brightness_contrast(&ch_info, &hist, app.window_low, app.window_high, app.invert);
    let mut b_slider = bc.brightness_pct;
    let b_text = format!("{:.1}%", bc.brightness_pct);
    if labeled_slider_f64_text(
        ui,
        "Brightness",
        &b_text,
        &mut b_slider,
        -100.0..=100.0,
        false,
        "Shift display intensity window center",
    ) && let Some([n_lo, n_hi]) = window_from_brightness(
        &ch_info,
        &hist,
        app.window_low,
        app.window_high,
        app.invert,
        b_slider,
    ) {
        session.dispatch(ViewerCommand::SetChannelWindow {
            ch,
            low: n_lo,
            high: n_hi,
        });
        app = session.state().channels[ch];
    }

    let bc =
        compute_brightness_contrast(&ch_info, &hist, app.window_low, app.window_high, app.invert);
    let mut c_pos = slider_pos_from_contrast(bc.contrast, bc.max_contrast);
    let c_text = format_contrast(bc.contrast);
    if labeled_slider_f64_text(
        ui,
        "Contrast",
        &c_text,
        &mut c_pos,
        0.0..=1.0,
        false,
        "Widen or narrow display intensity window",
    ) {
        if (c_pos - 0.5).abs() < 0.004 {
            c_pos = 0.5;
        }
        let next_contrast = contrast_from_slider_pos(c_pos, bc.max_contrast);
        if let Some([n_lo, n_hi]) = window_from_contrast(
            &ch_info,
            &hist,
            app.window_low,
            app.window_high,
            next_contrast,
        ) {
            session.dispatch(ViewerCommand::SetChannelWindow {
                ch,
                low: n_lo,
                high: n_hi,
            });
            app = session.state().channels[ch];
        }
    }

    let mut gamma = app.gamma;
    if labeled_slider_f32(
        ui,
        "Gamma",
        &mut gamma,
        0.1..=10.0,
        |v| format!("{v:.2}"),
        true,
        "Adjust non-linear display gamma curve",
    ) {
        session.dispatch(ViewerCommand::SetChannelGamma { ch, gamma });
        app = session.state().channels[ch];
    }

    let mut opacity = app.opacity;
    if labeled_slider_f32(
        ui,
        "Opacity",
        &mut opacity,
        0.0..=1.0,
        |v| format!("{:.0}%", v * 100.0),
        false,
        "Adjust channel blend opacity",
    ) {
        session.dispatch(ViewerCommand::SetChannelOpacity { ch, opacity });
        app = session.state().channels[ch];
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    section_heading(ui, "3D Mode");
    let mode_w = ((ui.available_width() - 8.0) / 3.0).max(52.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (m, lbl, tip) in [
            (RenderMode::Mip, "MIP", "Maximum intensity projection in 3D"),
            (RenderMode::Dvr, "DVR", "Direct volume rendering in 3D"),
            (RenderMode::Iso, "ISO", "Shaded isosurface rendering in 3D"),
        ] {
            if segmented_button(ui, lbl, app.mode == m, mode_w, tip).clicked() {
                session.dispatch(ViewerCommand::SetChannelMode { ch, mode: m });
                app = session.state().channels[ch];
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
                "Adjust direct volume rendering optical density",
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
                let c1 = tip_drag_value(
                    ui,
                    &mut iso_lo_src,
                    |dv| {
                        dv.range(ch_info.source_range[0]..=ch_info.source_range[1])
                            .clamp_existing_to_range(false)
                            .update_while_editing(false)
                            .speed(drag_speed)
                            .min_decimals(decimals)
                            .max_decimals(decimals)
                    },
                    "Minimum isosurface threshold value",
                )
                .changed();
                let mut c2 = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    c2 = tip_drag_value(
                        ui,
                        &mut iso_hi_src,
                        |dv| {
                            dv.range(ch_info.source_range[0]..=ch_info.source_range[1])
                                .clamp_existing_to_range(false)
                                .update_while_editing(false)
                                .speed(drag_speed)
                                .min_decimals(decimals)
                                .max_decimals(decimals)
                        },
                        "Maximum isosurface threshold value",
                    )
                    .changed();
                });
                let next_iso = if c1 && iso_lo_src.is_finite() {
                    Some((iso_lo_src, iso_hi_src.max(iso_lo_src)))
                } else if c2 && iso_hi_src.is_finite() {
                    Some((iso_lo_src.min(iso_hi_src), iso_hi_src))
                } else {
                    None
                };
                if let Some((n_lo, n_hi)) = next_iso {
                    let lo_p = ch_info.source_to_package(n_lo) as f32;
                    let hi_p = (ch_info.source_to_package(n_hi) as f32).max(lo_p);
                    session.dispatch(ViewerCommand::SetChannelIso {
                        ch,
                        low: lo_p,
                        high: hi_p,
                    });
                    app = session.state().channels[ch];
                }
            });

            let mut iso_lo_pkg = app.iso_low;
            let mut iso_hi_pkg = app.iso_high;
            let iso_overflow = [
                iso_lo_pkg < obs_pkg_lo_f32 - obs_span_f32 * 1e-4,
                iso_hi_pkg > obs_pkg_hi_f32 + obs_span_f32 * 1e-4,
            ];
            let iso_drag = if rescale_sliders {
                let scale = cached_histogram_scale(ui, pkg_id, ch, &hist, obs_pkg_lo, obs_pkg_hi);
                let mut s_lo = scale.pkg_to_pos(f64::from(iso_lo_pkg)) as f32;
                let mut s_hi = scale.pkg_to_pos(f64::from(iso_hi_pkg)) as f32;
                match show_dual_range_slider_with_overflow(
                    ui,
                    "iso-range-cdf",
                    &mut s_lo,
                    &mut s_hi,
                    0.0,
                    1.0,
                    iso_overflow,
                    "Adjust isosurface minimum and maximum thresholds",
                ) {
                    Some(DualRangeHandle::Low) => Some((
                        DualRangeHandle::Low,
                        scale.pos_to_pkg(f64::from(s_lo)) as f32,
                    )),
                    Some(DualRangeHandle::High) => Some((
                        DualRangeHandle::High,
                        scale.pos_to_pkg(f64::from(s_hi)) as f32,
                    )),
                    None => None,
                }
            } else {
                match show_dual_range_slider_with_overflow(
                    ui,
                    "iso-range",
                    &mut iso_lo_pkg,
                    &mut iso_hi_pkg,
                    obs_pkg_lo_f32,
                    obs_pkg_hi_f32,
                    iso_overflow,
                    "Adjust isosurface minimum and maximum thresholds",
                ) {
                    Some(DualRangeHandle::Low) => Some((DualRangeHandle::Low, iso_lo_pkg)),
                    Some(DualRangeHandle::High) => Some((DualRangeHandle::High, iso_hi_pkg)),
                    None => None,
                }
            };
            if let Some((handle, cand)) = iso_drag {
                match handle {
                    DualRangeHandle::Low => {
                        let new_lo = cand.min(app.iso_high);
                        if new_lo.is_finite() {
                            session.dispatch(ViewerCommand::SetChannelIso {
                                ch,
                                low: new_lo,
                                high: app.iso_high,
                            });
                        }
                    }
                    DualRangeHandle::High => {
                        let new_hi = cand.max(app.iso_low);
                        if new_hi.is_finite() {
                            session.dispatch(ViewerCommand::SetChannelIso {
                                ch,
                                low: app.iso_low,
                                high: new_hi,
                            });
                        }
                    }
                }
            }
        }
    }
}
