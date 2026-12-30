use crate::common::{E2eApp, shared_fixtures};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};
use m4d_app::intensity_window::{
    HistogramScale, MIN_CONTRAST, compute_brightness_contrast, contrast_from_slider_pos,
    format_contrast, min_source_width, slider_pos_from_contrast, window_from_contrast,
};
use m4d_format::ChannelInfo;
use m4d_testkit::packages::build_float_range_pkg;
use m4d_viewer::ViewerCommand;
use tempfile::tempdir;

fn slider_rail_y(app: &E2eApp, label: &str) -> (f32, f32, f32) {
    let lbl_rect = app
        .find_exact_text(label)
        .unwrap_or_else(|| panic!("label {label:?} not found"));
    let max_rect = app
        .find_exact_text("Maximum")
        .or_else(|| app.find_exact_text("Settings"))
        .expect("sidebar anchor");
    let x_left = lbl_rect.left() + 6.0;
    let x_right = max_rect.right().max(lbl_rect.left() + 220.0) - 6.0;
    let y = lbl_rect.bottom() + 11.0;
    (x_left, x_right, y)
}

fn find_drag_value_center(app: &E2eApp, exact_text: &str, row_y: f32, left_side: bool) -> Pos2 {
    let mut matches: Vec<Rect> = app
        .last_texts
        .iter()
        .filter(|(t, r)| t == exact_text && (r.center().y - row_y).abs() < 28.0)
        .map(|(_, r)| *r)
        .collect();
    matches.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert!(
        !matches.is_empty(),
        "could not find drag value {exact_text:?} near y={row_y} in {}",
        app.all_text_joined()
    );
    if left_side {
        matches[0].center()
    } else {
        matches.last().unwrap().center()
    }
}

fn type_digits_and_enter(app: &mut E2eApp, text: &str, commit: bool) {
    for ch in text.chars() {
        app.step_events(vec![Event::Text(ch.to_string())], Modifiers::NONE);
    }
    if commit {
        app.key_tap(Key::Enter, Modifiers::NONE);
        app.step();
    }
}

#[test]
fn imagej_contrast_and_brightness_unclamped_persistence_and_histogram_curve() {
    let dir = tempdir().unwrap();
    let full_pkg =
        build_float_range_pkg(dir.path(), "full_u16_span", [0.0, 65535.0], [0.0, 65535.0]);
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&full_pkg);
    app.click_exact_text("Reset");
    app.settle(5);

    let init_ch = app.app.session().unwrap().state().channels[0];
    let init_width = init_ch.window_high - init_ch.window_low;
    assert!(init_width > 60000.0);

    let (c_left, c_right, c_y) = slider_rail_y(&app, "Contrast");
    let c_mid = (c_left + c_right) * 0.5;
    app.drag(
        &[Pos2::new(c_mid, c_y), Pos2::new(c_left + 1.0, c_y)],
        Modifiers::NONE,
    );
    for _ in 0..5 {
        app.step();
    }
    let low_c_ch = app.app.session().unwrap().state().channels[0];
    assert!(
        low_c_ch.window_low < -10000.0 && low_c_ch.window_high > 75000.0,
        "low Contrast must persist outside source_range across frames: {:?}",
        (low_c_ch.window_low, low_c_ch.window_high)
    );
    let hist_ch_info = app.app.session().unwrap().manifest().channels[0].clone();
    let hist = app.app.session().unwrap().histogram(0).to_vec();
    let bc_low = compute_brightness_contrast(
        &hist_ch_info,
        &hist,
        low_c_ch.window_low,
        low_c_ch.window_high,
        false,
    );
    assert!(
        bc_low.contrast < 0.05,
        "Contrast near left end must reach almost-horizontal slope, got {}",
        bc_low.contrast
    );

    let frame = app.read_frame_rgba8();
    let auto_rect = app.find_exact_text("Auto").expect("Auto button");
    let hist_bottom = auto_rect.top() - 4.0;
    let hist_top = hist_bottom - 84.0;
    let hist_left = auto_rect.left() + 12.0;
    let hist_right = app.find_exact_text("Reset").expect("Reset button").right() - 12.0;
    let x_near_left = (hist_left + (hist_right - hist_left) * 0.12) as u32;
    let x_near_right = (hist_left + (hist_right - hist_left) * 0.88) as u32;
    let curve_y_at = |x: u32| -> f32 {
        let mut best_y = hist_top;
        let mut best_lum = 0u16;
        for y in (hist_top as u32 + 4)..(hist_bottom as u32 - 3) {
            let px = app.frame_pixel(&frame, x, y);
            let lum = u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]);
            if lum > best_lum {
                best_lum = lum;
                best_y = y as f32;
            }
        }
        (hist_bottom - best_y) / (hist_bottom - hist_top)
    };
    let y_l = curve_y_at(x_near_left);
    let y_r = curve_y_at(x_near_right);
    assert!(
        (y_l - 0.5).abs() < 0.15 && (y_r - 0.5).abs() < 0.15,
        "low-contrast histogram line must be nearly horizontal around mid-height, got y_l={y_l:.3}, y_r={y_r:.3}"
    );

    app.click_exact_text("Reset");
    app.settle(3);
    app.drag(
        &[Pos2::new(c_mid, c_y), Pos2::new(c_right, c_y)],
        Modifiers::NONE,
    );
    for _ in 0..3 {
        app.step();
    }
    let high_c_ch = app.app.session().unwrap().state().channels[0];
    let bc_high = compute_brightness_contrast(
        &hist_ch_info,
        &hist,
        high_c_ch.window_low,
        high_c_ch.window_high,
        false,
    );
    assert!(
        bc_high.contrast > 200.0,
        "Contrast slider must exceed legacy 200x cap on 16-bit data, got {}",
        bc_high.contrast
    );

    app.click_exact_text("Reset");
    app.settle(3);
    let before_b = app.app.session().unwrap().state().channels[0];
    let width_before_b = before_b.window_high - before_b.window_low;
    let (b_left, b_right, b_y) = slider_rail_y(&app, "Brightness");
    let b_mid = (b_left + b_right) * 0.5;
    app.drag(
        &[Pos2::new(b_mid, b_y), Pos2::new(b_right, b_y)],
        Modifiers::NONE,
    );
    for _ in 0..5 {
        app.step();
    }
    let after_b_pos = app.app.session().unwrap().state().channels[0];
    let width_after_b_pos = after_b_pos.window_high - after_b_pos.window_low;
    assert!(
        (width_after_b_pos - width_before_b).abs() < 2.0,
        "Brightness drag must preserve window width without crushing contrast: before={width_before_b}, after={width_after_b_pos}"
    );
    let center_pos = (after_b_pos.window_low + after_b_pos.window_high) * 0.5;
    assert!(
        center_pos.abs() < 2000.0,
        "ImageJ +100% Brightness must shift center to obs_lo (~0), got {center_pos}"
    );

    app.drag(
        &[Pos2::new(b_right, b_y), Pos2::new(b_left, b_y)],
        Modifiers::NONE,
    );
    for _ in 0..5 {
        app.step();
    }
    let after_b_neg = app.app.session().unwrap().state().channels[0];
    assert!(
        ((after_b_neg.window_high - after_b_neg.window_low) - width_before_b).abs() < 2.0,
        "Negative Brightness drag must also preserve window width"
    );
    let center_neg = (after_b_neg.window_low + after_b_neg.window_high) * 0.5;
    assert!(
        (center_neg - 65535.0).abs() < 2000.0,
        "ImageJ -100% Brightness must shift center to obs_hi (~65535), got {center_neg}"
    );

    app.click_exact_text("Reset");
    app.click_exact_text("Invert");
    app.settle(3);
    app.drag(
        &[Pos2::new(b_mid, b_y), Pos2::new(b_right, b_y)],
        Modifiers::NONE,
    );
    for _ in 0..3 {
        app.step();
    }
    let after_b_inv = app.app.session().unwrap().state().channels[0];
    let center_inv = (after_b_inv.window_low + after_b_inv.window_high) * 0.5;
    assert!(
        center_inv > 50000.0,
        "Inverted +100% Brightness must shift center toward obs_hi, got {center_inv}"
    );
}

#[test]
fn min_max_drag_clamped_type_unclamped_crossover_blur_reset_and_channel_switch() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);
    app.click_accessible("560");
    app.click_exact_text("Reset");
    app.settle(5);

    let min_lbl = app.find_exact_text("Minimum").expect("Minimum label");
    let row_y = min_lbl.bottom() + 12.0;

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 1,
            low: 1000.0,
            high: 5000.0,
        });
    app.step();
    app.step();

    let max_box = find_drag_value_center(&app, "5000", row_y, false);
    app.click_pos(max_box);
    type_digits_and_enter(&mut app, "4000", true);
    let after_4000 = app.app.session().unwrap().state().channels[1];
    assert!(
        (after_4000.window_low - 1000.0).abs() < 1e-2
            && (after_4000.window_high - 4000.0).abs() < 1e-2,
        "typing 4000 in Maximum must not crush Minimum=1000 on first digit '4': {:?}",
        (after_4000.window_low, after_4000.window_high)
    );

    let min_box = find_drag_value_center(&app, "1000", row_y, true);
    app.click_pos(min_box);
    type_digits_and_enter(&mut app, "-5000", true);
    for _ in 0..3 {
        app.step();
    }
    let after_neg = app.app.session().unwrap().state().channels[1];
    assert!(
        (after_neg.window_low - (-5000.0)).abs() < 1e-1,
        "typing negative Minimum must be unclamped and persist, got {}",
        after_neg.window_low
    );

    let max_box = find_drag_value_center(&app, "4000", row_y, false);
    app.click_pos(max_box);
    type_digits_and_enter(&mut app, "80000", true);
    for _ in 0..3 {
        app.step();
    }
    let after_over = app.app.session().unwrap().state().channels[1];
    assert!(
        (after_over.window_high - 80000.0).abs() < 1.0,
        "typing Maximum > source_range must be unclamped and persist, got {}",
        after_over.window_high
    );

    let min_neg_box = find_drag_value_center(&app, "-5000", row_y, true);
    app.drag(
        &[
            min_neg_box,
            Pos2::new(min_neg_box.x - 10.0, min_neg_box.y),
            Pos2::new(min_neg_box.x - 24.0, min_neg_box.y),
        ],
        Modifiers::NONE,
    );
    let after_outward_drag = app.app.session().unwrap().state().channels[1];
    assert!(
        (after_outward_drag.window_low - (-5000.0)).abs() < 1e-1,
        "dragging out-of-range Minimum further outward must clamp at starting bound -5000, got {}",
        after_outward_drag.window_low
    );

    let min_neg_box = find_drag_value_center(&app, "-5000", row_y, true);
    app.drag(
        &[
            min_neg_box,
            Pos2::new(min_neg_box.x + 8.0, min_neg_box.y),
            Pos2::new(min_neg_box.x + 12.0, min_neg_box.y),
        ],
        Modifiers::NONE,
    );
    let after_small_drag = app.app.session().unwrap().state().channels[1];
    assert!(
        after_small_drag.window_low > -5000.0 && after_small_drag.window_low < 0.0,
        "dragging out-of-range Minimum inward must move smoothly without teleporting to 0, got {}",
        after_small_drag.window_low
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 1,
            low: 100.0,
            high: 5000.0,
        });
    app.step();
    app.step();
    let min_100 = find_drag_value_center(&app, "100", row_y, true);
    app.drag(
        &[min_100, Pos2::new(min_100.x - 160.0, min_100.y)],
        Modifiers::NONE,
    );
    let after_clamp_drag = app.app.session().unwrap().state().channels[1];
    assert!(
        after_clamp_drag.window_low >= 0.0 && after_clamp_drag.window_low < 1.0,
        "dragging Minimum left from inside source_range must clamp at 0, got {}",
        after_clamp_drag.window_low
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 1,
            low: 100.0,
            high: 200.0,
        });
    app.step();
    app.step();
    let max_200 = find_drag_value_center(&app, "200", row_y, false);
    app.click_pos(max_200);
    type_digits_and_enter(&mut app, "50", true);
    let after_cross = app.app.session().unwrap().state().channels[1];
    assert!(
        after_cross.window_high <= 50.1 && after_cross.window_low <= 49.1,
        "typing Maximum=50 below Minimum=100 must push Minimum down to <=49, got {:?}",
        (after_cross.window_low, after_cross.window_high)
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 1,
            low: 12.5,
            high: 200.0,
        });
    app.step();
    app.step();
    let min_12 = find_drag_value_center(&app, "12", row_y, true);
    app.click_pos(min_12);
    app.key_tap(Key::Enter, Modifiers::NONE);
    app.step();
    let after_noop_blur = app.app.session().unwrap().state().channels[1];
    assert!(
        (after_noop_blur.window_low - 12.5).abs() < 1e-3,
        "no-op click+Enter on banker-tie float 12.5 must preserve 12.5, got {}",
        after_noop_blur.window_low
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 1,
            low: 0.0,
            high: 500.0,
        });
    app.step();
    app.step();
    let min_0 = find_drag_value_center(&app, "0", row_y, true);
    app.click_pos(min_0);
    type_digits_and_enter(&mut app, "999", false);
    app.click_exact_text("Reset");
    app.step();
    let after_reset_race = app.app.session().unwrap().state().channels[1];
    assert!(
        (after_reset_race.window_low - 1000.0).abs() < 2.0
            && (after_reset_race.window_high - 50000.0).abs() < 2.0,
        "Reset clicked while Minimum has uncommitted draft must win over lost_focus, got {:?}",
        (after_reset_race.window_low, after_reset_race.window_high)
    );

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetChannelWindow {
            ch: 1,
            low: 100.0,
            high: 500.0,
        });
        s.dispatch(ViewerCommand::SetChannelWindow {
            ch: 0,
            low: 0.0,
            high: 5000.0,
        });
    }
    app.step();
    app.step();
    let ch1_min_100 = find_drag_value_center(&app, "100", row_y, true);
    app.click_pos(ch1_min_100);
    type_digits_and_enter(&mut app, "777", false);
    app.click_accessible("488");
    app.step();
    let ch0_after_switch = app.app.session().unwrap().state().channels[0];
    assert!(
        ch0_after_switch.window_low.abs() < 1e-2,
        "switching to channel 0 must not leak channel 1's uncommitted draft, got {}",
        ch0_after_switch.window_low
    );
    app.click_accessible("560");
    app.step();
    let ch1_after_return = app.app.session().unwrap().state().channels[1];
    assert!(
        (ch1_after_return.window_low - 100.0).abs() < 1e-2,
        "immediate 1-frame return to channel 1 must not ghost-commit stale draft, got {}",
        ch1_after_return.window_low
    );
}

#[test]
fn histogram_invert_gamma_parity_dual_range_inchworm_and_rescale_sliders() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);
    app.click_exact_text("Reset");
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetChannelInvert {
            ch: 0,
            invert: true,
        });
        s.dispatch(ViewerCommand::SetChannelGamma { ch: 0, gamma: 3.0 });
    }
    app.settle(5);

    let frame = app.read_frame_rgba8();
    let auto_rect = app.find_exact_text("Auto").expect("Auto button");
    let reset_rect = app.find_exact_text("Reset").expect("Reset button");
    let hist_bottom = auto_rect.top() - 4.0;
    let hist_top = hist_bottom - 84.0;
    let mid_x = ((auto_rect.left() + reset_rect.right()) * 0.5) as u32;
    let mut best_y = hist_top;
    let mut best_lum = 0u16;
    for y in (hist_top as u32 + 3)..(hist_bottom as u32 - 3) {
        let px = app.frame_pixel(&frame, mid_x, y);
        let lum = u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]);
        if lum > best_lum {
            best_lum = lum;
            best_y = y as f32;
        }
    }
    let mid_y_norm = (hist_bottom - best_y) / (hist_bottom - hist_top);
    assert!(
        mid_y_norm > 0.65,
        "Invert + Gamma=3 histogram midpoint must bow upward (~0.79), got {mid_y_norm:.3}"
    );

    app.click_exact_text("Reset");
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 0,
            low: 10000.0,
            high: 20000.0,
        });
    app.step();
    app.step();

    let min_rect = app.find_exact_text("Minimum").expect("Minimum");
    let max_rect = app.find_exact_text("Maximum").expect("Maximum");
    let slider_y = min_rect.bottom() + 34.0;
    let x_left = min_rect.left() + 6.0;
    let x_right = max_rect.right() - 6.0;
    let span_x = x_right - x_left;
    let [ch0_obs_lo, ch0_obs_hi] = app.app.session().unwrap().manifest().channels[0]
        .observed_package_range(app.app.session().unwrap().histogram(0));
    let start_lo_x =
        x_left + span_x * ((10000.0 - ch0_obs_lo as f32) / (ch0_obs_hi - ch0_obs_lo) as f32);
    let far_right = Pos2::new(x_left + span_x * 0.85, slider_y);
    app.step_events(
        vec![Event::PointerMoved(Pos2::new(start_lo_x, slider_y))],
        Modifiers::NONE,
    );
    app.step_events(
        vec![Event::PointerButton {
            pos: Pos2::new(start_lo_x, slider_y),
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    for _ in 0..8 {
        app.step_events(vec![Event::PointerMoved(far_right)], Modifiers::NONE);
    }
    app.step_events(
        vec![Event::PointerButton {
            pos: far_right,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step();
    let after_hold = app.app.session().unwrap().state().channels[0];
    assert!(
        (after_hold.window_high - 20000.0).abs() < 1e-3 && after_hold.window_low < 20000.0,
        "holding Low handle past High must not inchworm or mutate High: {:?}",
        (after_hold.window_low, after_hold.window_high)
    );

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetRescaleSliders(true));
        s.dispatch(ViewerCommand::SetChannelWindow {
            ch: 0,
            low: -5000.0,
            high: 40000.0,
        });
    }
    app.step();
    app.step();
    app.drag(
        &[
            Pos2::new(x_right - 4.0, slider_y),
            Pos2::new(x_left + span_x * 0.65, slider_y),
        ],
        Modifiers::NONE,
    );
    let after_cdf_hi = app.app.session().unwrap().state().channels[0];
    assert!(
        (after_cdf_hi.window_low - (-5000.0)).abs() < 1e-2 && after_cdf_hi.window_high < 40000.0,
        "dragging High in Rescale sliders mode must not snap out-of-range Low: {:?}",
        (after_cdf_hi.window_low, after_cdf_hi.window_high)
    );

    let mut gapped_hist = vec![0u64; 256];
    gapped_hist[5] = 1_000_000;
    gapped_hist[200] = 100;
    let scale = HistogramScale::build(&gapped_hist, 5.0, 200.0);
    for &v in &[5.0, 12.5, 100.0, 150.25, 200.0] {
        let p = scale.pkg_to_pos(v);
        let rt = scale.pos_to_pkg(p);
        assert!(
            (rt - v).abs() < 1e-6,
            "HistogramScale round-trip failed at {v}: pos={p}, rt={rt}"
        );
    }
    let p_gap_lo = scale.pkg_to_pos(50.0);
    let p_gap_hi = scale.pkg_to_pos(150.0);
    assert!(
        p_gap_hi > p_gap_lo + 0.04,
        "empty histogram gap must remain reachable with linear blend: lo={p_gap_lo}, hi={p_gap_hi}"
    );
    let empty_scale = HistogramScale::build(&[], f64::NAN, f64::INFINITY);
    assert!(empty_scale.pkg_to_pos(f64::NAN).is_finite());
    assert!(empty_scale.pos_to_pkg(f64::NAN).is_finite());

    for c in [MIN_CONTRAST, 0.25, 0.5, 1.0, 2.0, 10.0, 500.0, 65535.0] {
        let t = slider_pos_from_contrast(c, 65535.0);
        let rt = contrast_from_slider_pos(t, 65535.0);
        assert!(
            (rt - c).abs() / c.max(1.0) < 1e-9,
            "ImageJ contrast bijection failed at {c}: t={t}, rt={rt}"
        );
    }
    assert!((slider_pos_from_contrast(1.0, 65535.0) - 0.5).abs() < 1e-12);
    assert!((slider_pos_from_contrast(f64::INFINITY, 65535.0) - 1.0).abs() < 1e-12);
    assert!((contrast_from_slider_pos(f64::NAN, 65535.0) - 1.0).abs() < 1e-12);
    assert_eq!(format_contrast(f64::NAN), "—");
    assert_eq!(format_contrast(1e-5), "0.00001×");
    assert_eq!(format_contrast(1e-8), "1e-8×");
    assert!(format_contrast(1e12).len() <= 10);
}

#[test]
fn auto_contrast_iso_init_tiny_float_clipping_and_fps_cap() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let open_ch = app.app.session().unwrap().state().channels[0];
    let open_span = open_ch.window_high - open_ch.window_low;
    let ch0_info = app.app.session().unwrap().manifest().channels[0].clone();
    let ch0_hist = app.app.session().unwrap().histogram(0).to_vec();
    let [_, obs_hi] = ch0_info.observed_package_range(&ch0_hist);
    assert!(
        open_ch.iso_high <= obs_hi as f32 + 1e-2 && open_ch.iso_high < 65535.0,
        "sparse 16-bit channel must initialize iso_high <= obs_hi ({obs_hi}), got {}",
        open_ch.iso_high
    );

    app.click_exact_text("Auto");
    let after_auto1 = app.app.session().unwrap().state().channels[0];
    assert!(
        after_auto1.window_high - after_auto1.window_low <= open_span,
        "first Auto click after open must tighten, not widen: open={open_span}, after={}",
        after_auto1.window_high - after_auto1.window_low
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelGamma { ch: 0, gamma: 2.5 });
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelInvert {
            ch: 0,
            invert: true,
        });
    app.click_exact_text("Reset");
    let after_reset = app.app.session().unwrap().state().channels[0];
    assert!((after_reset.gamma - 1.0).abs() < 1e-5 && !after_reset.invert);

    let degenerate_ch = ChannelInfo {
        label: "Deg".to_string(),
        source_type: "u16".to_string(),
        package_range: [0, 65535],
        source_range: [0.0, 100.0],
        valid_observed_range: [-50.0, -10.0],
    };
    let [d_lo, d_hi] = degenerate_ch.observed_package_range(&[]);
    assert!(d_hi > d_lo);
    assert!(window_from_contrast(&degenerate_ch, &[], 0.0, 65535.0, f64::NAN).is_none());

    let tiny_pkg = build_float_range_pkg(dir.path(), "tiny_f32", [0.0, 1e-6], [1e-7, 9e-7]);
    app.open_package(&tiny_pkg);
    app.click_exact_text("Reset");
    app.settle(5);
    let tiny_info = app.app.session().unwrap().manifest().channels[0].clone();
    let tiny_hist = app.app.session().unwrap().histogram(0).to_vec();
    let tiny_ch = app.app.session().unwrap().state().channels[0];
    assert!(min_source_width(&tiny_info) < 1e-7);
    let tiny_bc = compute_brightness_contrast(
        &tiny_info,
        &tiny_hist,
        tiny_ch.window_low,
        tiny_ch.window_high,
        false,
    );
    assert!(
        (tiny_bc.contrast - 1.0).abs() < 0.05,
        "tiny float channel must report ~1.0x at Reset, got {}",
        tiny_bc.contrast
    );
    let texts = app.all_text_joined();
    assert!(
        texts.contains("0.00000010") && texts.contains("0.00000090"),
        "tiny float channel must show 8 decimals, got {texts}"
    );

    app.open_package(&fx.series_4d_4);
    app.click_exact_text("Render");
    app.step();
    let clip_lbl = app.find_exact_text("Clipping").expect("Clipping heading");
    let x_lbl = app
        .last_texts
        .iter()
        .find(|(t, r)| t == "X" && r.top() > clip_lbl.bottom())
        .map(|(_, r)| *r)
        .expect("Clipping X label");
    let dims = app.app.session().unwrap().manifest().dimensions_xyz;
    let clip_slider_y = x_lbl.bottom() + 14.0;
    let clip_x0 = x_lbl.left() + 6.0;
    let clip_x1 = clip_x0 + 220.0;
    let before_clip = app.app.session().unwrap().state().volume_params.clip;
    app.drag(
        &[
            Pos2::new(clip_x0, clip_slider_y),
            Pos2::new(clip_x1 + 30.0, clip_slider_y),
        ],
        Modifiers::NONE,
    );
    let after_clip = app.app.session().unwrap().state().volume_params.clip;
    let x_span_vox = (after_clip.max_norm[0] - after_clip.min_norm[0]) * f64::from(dims[0]);
    assert!(
        x_span_vox >= 0.99,
        "Clipping X must retain >= 1 voxel span, got {x_span_vox}"
    );
    let lo_vox = after_clip.min_norm[0] * f64::from(dims[0]);
    assert!(
        (lo_vox - lo_vox.round()).abs() < 1e-4,
        "Clipping X must snap to integer voxel, got {lo_vox}"
    );
    assert_eq!(after_clip.min_norm[1], before_clip.min_norm[1]);
    assert_eq!(after_clip.max_norm[2], before_clip.max_norm[2]);

    app.click_exact_text("Settings");
    app.step();
    let initial_fps = app.app.session().unwrap().playback().fps();
    let (fps_l, fps_r, fps_y) = slider_rail_y(&app, "Maximum FPS");
    app.drag(
        &[
            Pos2::new((fps_l + fps_r) * 0.5, fps_y),
            Pos2::new(fps_l + (fps_r - fps_l) * 0.37, fps_y),
        ],
        Modifiers::NONE,
    );
    let fps = app.app.session().unwrap().playback().fps();
    assert!(
        fps.fract().abs() < 1e-9
            && (1.0..=120.0).contains(&fps)
            && (fps - initial_fps).abs() >= 1.0,
        "Maximum FPS slider must update to exact integer FPS, got {fps} (was {initial_fps})"
    );
}
