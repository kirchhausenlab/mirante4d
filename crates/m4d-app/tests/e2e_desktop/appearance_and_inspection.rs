use crate::common::{E2eApp, shared_fixtures};
use egui::Pos2;
use m4d_render::Colormap;
use m4d_testkit::packages::build_float_range_pkg;
use m4d_viewer::{BackgroundPreset, PanelKind, ViewerCommand};
use tempfile::tempdir;

#[test]
fn hover_2d_3d_readouts_visual_aids_pointer_leave_and_hidden_channels() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let q0 = Pos2::new(
        xy_rect.left() + xy_rect.width() * 0.42,
        xy_rect.top() + xy_rect.height() * 0.42,
    );
    let q1 = Pos2::new(
        xy_rect.left() + xy_rect.width() * 0.58,
        xy_rect.top() + xy_rect.height() * 0.58,
    );

    let frame_no_hover = app.read_frame_rgba8();
    app.move_pointer(q0);
    app.step();
    let txt_q0 = app.all_text_joined();
    assert!(!txt_q0.contains("NaN") && txt_q0.contains("Mouse"));
    let hover0 = app.app.session().unwrap().state().hover.clone().unwrap();
    assert!(hover0.hit);
    assert_eq!(
        app.app.session().unwrap().state().hover_panel,
        Some(PanelKind::Xy)
    );

    app.move_pointer(q1);
    app.step();
    let hover1 = app.app.session().unwrap().state().hover.clone().unwrap();
    assert!(hover1.hit);
    assert_ne!(
        hover0.channel_values[0] as i32,
        hover1.channel_values[0] as i32
    );

    let frame_xy_hover = app.read_frame_rgba8();
    assert!(count_diff_pixels_in_rect(&frame_no_hover, &frame_xy_hover, app.width, xy_rect) > 4);
    assert_eq!(
        count_diff_pixels_in_rect(
            &frame_no_hover,
            &frame_xy_hover,
            app.width,
            app.panel_rect(PanelKind::Xz)
        ),
        0
    );

    app.move_pointer(app.panel_center(PanelKind::Volume3D));
    app.step();
    let hover_3d = app.app.session().unwrap().state().hover.clone().unwrap();
    assert!(hover_3d.hit);
    assert_eq!(
        app.app.session().unwrap().state().hover_panel,
        Some(PanelKind::Volume3D)
    );
    let frame_3d_hover = app.read_frame_rgba8();
    assert!(
        count_diff_pixels_in_rect(
            &frame_no_hover,
            &frame_3d_hover,
            app.width,
            app.panel_rect(PanelKind::Volume3D)
        ) > 5
    );

    app.leave_pointer();
    assert!(app.app.session().unwrap().state().hover.is_none());
    assert!(app.find_exact_text("Mouse").is_some());
    assert!(app.find_exact_text("—").is_some());
    assert!(app.find_exact_text("(—)").is_none());

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetChannelVisible {
            ch: 0,
            visible: false,
        });
        s.dispatch(ViewerCommand::SetChannelVisible {
            ch: 1,
            visible: false,
        });
    }
    app.settle(5);
    app.move_pointer(q0);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .hover
            .as_ref()
            .unwrap()
            .hit
    );
    assert!(!app.all_text_joined().contains("NaN"));
}

#[test]
fn appearance_auto_contrast_invert_viridis_gamma_and_dual_range_slider() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 1,
            visible: false,
        });
    app.click_exact_text("Reset");
    app.settle(5);

    let (w, h, base_xy) = app.read_panel_rgba8(PanelKind::Xy);
    let q0_idx = (((h as f32 * 0.42) as u32) * w + ((w as f32 * 0.42) as u32)) as usize * 4;
    let q3_idx = (((h as f32 * 0.58) as u32) * w + ((w as f32 * 0.58) as u32)) as usize * 4;
    let lum = |px: &[u8], i: usize| u16::from(px[i]) + u16::from(px[i + 1]) + u16::from(px[i + 2]);
    assert!(
        lum(&base_xy, q3_idx) > lum(&base_xy, q0_idx) + 120,
        "high-intensity quadrant must render brighter than low-intensity quadrant"
    );

    app.click_exact_text("Auto");
    let w1 = {
        let ch0 = app.app.session().unwrap().state().channels[0];
        (ch0.window_low, ch0.window_high)
    };
    app.click_exact_text("Auto");
    let w2 = {
        let ch0 = app.app.session().unwrap().state().channels[0];
        (ch0.window_low, ch0.window_high)
    };
    assert!(w2.1 - w2.0 <= w1.1 - w1.0);

    app.click_exact_text("Reset");
    app.click_exact_text("Invert");
    app.settle(5);
    assert!(app.app.session().unwrap().state().channels[0].invert);
    let (_, _, inv_xy) = app.read_panel_rgba8(PanelKind::Xy);
    assert!(
        lum(&inv_xy, q0_idx) > lum(&inv_xy, q3_idx) + 120,
        "Invert must reverse bright/dark quadrant ordering"
    );

    assert!(!app.app.session().unwrap().state().histogram_log_scale);
    app.click_exact_text("Log scale");
    assert!(app.app.session().unwrap().state().histogram_log_scale);
    app.click_exact_text("Log scale");
    assert!(!app.app.session().unwrap().state().histogram_log_scale);

    app.click_exact_text("Reset");
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetChannelColormap {
            ch: 0,
            colormap: Colormap::Viridis,
        });
        s.dispatch(ViewerCommand::SetChannelGamma { ch: 0, gamma: 1.0 });
        s.dispatch(ViewerCommand::SetRescaleSliders(true));
    }
    app.settle(5);
    let (_, _, vir_xy) = app.read_panel_rgba8(PanelKind::Xy);
    let mid_idx = (((h as f32 * 0.58) as u32) * w + ((w as f32 * 0.42) as u32)) as usize * 4;
    assert!(
        vir_xy[mid_idx + 1] > vir_xy[mid_idx] && vir_xy[mid_idx + 2] > vir_xy[mid_idx],
        "Viridis mid-value must map to blue-teal-green (R lowest): {:?}",
        &vir_xy[mid_idx..mid_idx + 4]
    );

    app.click_exact_text("Reset");
    app.settle(5);
    let min_rect = app.find_exact_text("Minimum").expect("Minimum label");
    let max_rect = app.find_exact_text("Maximum").expect("Maximum label");
    let slider_y = min_rect.bottom() + 34.0;
    let x_left = min_rect.left() + 6.0;
    let x_right = max_rect.right() - 6.0;
    let span_x = x_right - x_left;

    let init_ch = app.app.session().unwrap().state().channels[0];
    app.drag(
        &[
            Pos2::new(x_right, slider_y),
            Pos2::new(x_left + span_x * 0.72, slider_y),
        ],
        egui::Modifiers::NONE,
    );
    let after_right = app.app.session().unwrap().state().channels[0];
    assert!(after_right.window_high < init_ch.window_high - 50.0);
    assert!((after_right.window_low - init_ch.window_low).abs() < 1e-2);

    let hi_before_left = after_right.window_high;
    app.drag(
        &[
            Pos2::new(x_left, slider_y),
            Pos2::new(x_left + span_x * 0.25, slider_y),
        ],
        egui::Modifiers::NONE,
    );
    let after_left = app.app.session().unwrap().state().channels[0];
    assert!(after_left.window_low > init_ch.window_low + 50.0);
    assert!((after_left.window_high - hi_before_left).abs() < 1e-2);
}

#[test]
fn float_range_domains_background_presets_theme_and_overlays() {
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    for (name, src_r, obs_r, exp_lo, exp_hi) in [
        (
            "neg_pos",
            [-250.5, 749.5],
            [-120.0, 480.0],
            "-120.0",
            "480.0",
        ),
        (
            "small_pos",
            [0.001, 0.05],
            [0.005, 0.04],
            "0.0050",
            "0.0400",
        ),
    ] {
        let pkg = build_float_range_pkg(dir.path(), name, src_r, obs_r);
        app.open_package(&pkg);
        app.click_exact_text("Reset");
        app.settle(5);
        let texts = app.all_text_joined();
        assert!(texts.contains(exp_lo) && texts.contains(exp_hi));
        let (_, _, xy) = app.read_panel_rgba8(PanelKind::Xy);
        let lit = xy
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 30 || px[1] > 30 || px[2] > 30)
            .count();
        assert!(lit > 200);
        app.app.close_package();
        app.step();
    }

    let float_ch = m4d_format::ChannelInfo {
        label: "Float".to_string(),
        source_type: "f32".to_string(),
        package_range: [0, 65535],
        source_range: [-2.0, 4.0],
        valid_observed_range: [-1.0, 3.0],
    };
    let hist = vec![1u64; 65536];
    let w_full = m4d_app::intensity_window::source_window_to_pkg(&float_ch, -1.0, 3.0).unwrap();
    let bc0 = m4d_app::intensity_window::compute_brightness_contrast(
        &float_ch, &hist, w_full[0], w_full[1], false,
    );
    assert!(bc0.brightness_pct.abs() < 1e-4 && (bc0.contrast - 1.0).abs() < 1e-4);
    let w_bright = m4d_app::intensity_window::window_from_brightness(
        &float_ch, &hist, w_full[0], w_full[1], false, 25.0,
    )
    .unwrap();
    let bc1 = m4d_app::intensity_window::compute_brightness_contrast(
        &float_ch,
        &hist,
        w_bright[0],
        w_bright[1],
        false,
    );
    assert!((bc1.brightness_pct - 25.0).abs() < 1e-3 && (bc1.contrast - 1.0).abs() < 1e-3);
    let w_inv = m4d_app::intensity_window::window_from_brightness(
        &float_ch, &hist, w_full[0], w_full[1], true, 25.0,
    )
    .unwrap();
    let bc_inv = m4d_app::intensity_window::compute_brightness_contrast(
        &float_ch, &hist, w_inv[0], w_inv[1], true,
    );
    assert!((bc_inv.brightness_pct - 25.0).abs() < 1e-3 && w_inv[0] > w_full[0]);
    let w_con = m4d_app::intensity_window::window_from_contrast(
        &float_ch, &hist, w_full[0], w_full[1], 4.0,
    )
    .unwrap();
    let bc2 = m4d_app::intensity_window::compute_brightness_contrast(
        &float_ch, &hist, w_con[0], w_con[1], false,
    );
    assert!((bc2.contrast - 4.0).abs() < 1e-3 && bc2.brightness_pct.abs() < 1e-3);

    app.open_package(&shared_fixtures().multi_2lod);
    let (_, _, vol_black) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(vol_black[0] < 10 && vol_black[1] < 10 && vol_black[2] < 10);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetBackground(BackgroundPreset::Grey));
    app.settle(5);
    let (_, _, vol_grey) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(vol_grey[0] > 70 && vol_grey[1] > 70 && vol_grey[2] > 70);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetBackground(BackgroundPreset::DarkBlue));
    app.settle(5);
    let (_, _, vol_blue) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(vol_blue[2] > vol_blue[0] + 15);

    let dark_frame = app.read_frame_rgba8();
    let dark_bar = app.frame_pixel(&dark_frame, 640, 10);
    app.click_accessible("Switch to light theme");
    app.step();
    let light_frame = app.read_frame_rgba8();
    let light_bar = app.frame_pixel(&light_frame, 640, 10);
    assert!(light_bar[0] > dark_bar[0] + 100);
    app.click_accessible("Switch to dark theme");
    app.step();

    let xy_rect = app.panel_rect(PanelKind::Xy);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetShowBoundingBox(true));
    app.settle(5);
    let before_ov = app.read_frame_rgba8();
    assert!(
        app.count_pixels_in_rect(&before_ov, xy_rect, |px| px[0] > 200
            && px[1] > 190
            && px[2] < 80)
            > 20
    );
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetShowBoundingBox(false));
        s.dispatch(ViewerCommand::SetShowAxes(false));
        s.dispatch(ViewerCommand::SetShowScaleBar(false));
    }
    app.settle(5);
    let after_ov = app.read_frame_rgba8();
    assert_eq!(
        app.count_pixels_in_rect(&after_ov, xy_rect, |px| px[0] > 200
            && px[1] > 190
            && px[2] < 80),
        0
    );
}

#[test]
fn top_menu_channel_tab_stability_full_lods_edit_menu_and_help_windows() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let r488_idle = app.find_accessible("488").expect("488 channel tab");
    let r560_idle = app.find_accessible("560").expect("560 channel tab");
    let e488_idle = app.find_accessible("Hide 488").expect("Hide 488 eye");
    let e560_idle = app.find_accessible("Hide 560").expect("Hide 560 eye");
    let slices_idle = app.find_exact_text("Slices").expect("Slices LOD heading");
    let row1_3d = |a: &E2eApp, row_y: f32| -> egui::Rect {
        let hits: Vec<egui::Rect> = a
            .last_texts
            .iter()
            .filter(|(t, r)| t == "3D" && (r.center().y - row_y).abs() < 16.0)
            .map(|(_, r)| *r)
            .collect();
        assert_eq!(
            hits.len(),
            1,
            "expected only LOD 3D heading in Row 1 (no 3D layout button), got {hits:?}"
        );
        hits[0]
    };
    let vol3d_lod_idle = row1_3d(&app, slices_idle.center().y);
    assert!(
        app.last_texts.iter().all(
            |(t, r)| (r.center().y - slices_idle.center().y).abs() >= 16.0
                || !matches!(t.as_str(), "XY" | "XZ" | "YZ")
        ),
        "top menu must not contain XY/XZ/YZ layout buttons"
    );
    let reset_idle = app
        .find_exact_text("Reset View")
        .expect("Reset View button");
    let help_rect = app.find_exact_text("Help").expect("Help menu");
    let mouse_idle = app.find_exact_text("Mouse").expect("Mouse readout heading");
    assert!(
        reset_idle.left() > help_rect.right()
            && mouse_idle.left() > reset_idle.right()
            && slices_idle.left() > mouse_idle.right()
            && vol3d_lod_idle.left() > slices_idle.right(),
        "Row 1 order must be Help -> Reset View -> Mouse -> Slices -> 3D: help={help_rect:?} reset={reset_idle:?} mouse={mouse_idle:?} slices={slices_idle:?} lod={vol3d_lod_idle:?}"
    );
    assert!(
        app.find_exact_text("(—)").is_none(),
        "Mouse readout must not display physical units"
    );
    let summary_rect = app
        .last_texts
        .iter()
        .filter(|(t, r)| t == "Multi2Lod" && (r.center().y - r488_idle.center().y).abs() < 16.0)
        .map(|(_, r)| *r)
        .next()
        .expect("Dataset summary button in Row 2");
    assert!(
        summary_rect.center().y > help_rect.bottom() && summary_rect.right() < r488_idle.left(),
        "dataset name button must sit in Row 2 left of 488 channel tab: help={help_rect:?} summary={summary_rect:?} ch488={r488_idle:?}"
    );
    let row1_texts: Vec<&str> = app
        .last_texts
        .iter()
        .filter(|(_, r)| (r.center().y - help_rect.center().y).abs() < 16.0)
        .map(|(t, _)| t.as_str())
        .collect();
    assert!(
        !row1_texts.contains(&"X") && !row1_texts.contains(&"Y") && !row1_texts.contains(&"Z"),
        "inline X/Y/Z dimensions must not appear in Row 1: {row1_texts:?}"
    );

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let q0 = Pos2::new(
        xy_rect.left() + xy_rect.width() * 0.42,
        xy_rect.top() + xy_rect.height() * 0.42,
    );
    let q1 = Pos2::new(
        xy_rect.left() + xy_rect.width() * 0.58,
        xy_rect.top() + xy_rect.height() * 0.58,
    );
    for pt in [
        q0,
        q1,
        app.panel_center(PanelKind::Volume3D),
        r560_idle.center(),
    ] {
        app.move_pointer(pt);
        app.step();
        assert_eq!(app.find_accessible("488"), Some(r488_idle));
        assert_eq!(app.find_accessible("560"), Some(r560_idle));
        assert_eq!(app.find_accessible("Hide 488"), Some(e488_idle));
        assert_eq!(app.find_accessible("Hide 560"), Some(e560_idle));
        let slices_cur = app.find_exact_text("Slices").expect("Slices heading");
        assert!((slices_cur.left() - slices_idle.left()).abs() < 0.5);
        let mouse_cur = app.find_exact_text("Mouse").expect("Mouse heading");
        assert!((mouse_cur.left() - mouse_idle.left()).abs() < 0.5);
        let vol3d_lod_cur = row1_3d(&app, slices_idle.center().y);
        assert!((vol3d_lod_cur.left() - vol3d_lod_idle.left()).abs() < 0.5);
    }

    for unit in [
        m4d_format::PhysicalUnit::Nanometer,
        m4d_format::PhysicalUnit::Millimeter,
        m4d_format::PhysicalUnit::Angstrom,
        m4d_format::PhysicalUnit::Micrometer,
    ] {
        app.app
            .session_mut()
            .unwrap()
            .dispatch(ViewerCommand::SetPhysicalUnit(Some(unit)));
        app.leave_pointer();
        app.step();
        let slices_cur = app.find_exact_text("Slices").expect("Slices heading");
        assert!(
            (slices_cur.left() - slices_idle.left()).abs() < 0.5,
            "switching physical unit to {unit:?} must not shift Slices LOD"
        );
        app.move_pointer(q0);
        app.step();
        let slices_hover = app.find_exact_text("Slices").expect("Slices heading");
        assert!(
            (slices_hover.left() - slices_idle.left()).abs() < 0.5,
            "hovering inside volume under {unit:?} must not shift Slices LOD"
        );
    }

    let val_region_click = Pos2::new(r560_idle.right() - 8.0, r560_idle.center().y);
    app.click_pos(val_region_click);
    app.step();
    assert_eq!(app.app.session().unwrap().state().active_channel, 1);
    assert_eq!(app.find_accessible("488"), Some(r488_idle));
    assert_eq!(app.find_accessible("560"), Some(r560_idle));

    app.click_accessible("Hide 560");
    app.step();
    assert!(!app.app.session().unwrap().state().channels[1].visible);
    assert_eq!(app.app.session().unwrap().state().active_channel, 1);
    assert_eq!(app.find_accessible("560"), Some(r560_idle));

    app.click_accessible("488");
    app.step();
    assert_eq!(app.app.session().unwrap().state().active_channel, 0);
    app.click_accessible("Show 560");
    app.step();
    assert!(app.app.session().unwrap().state().channels[1].visible);
    assert_eq!(app.app.session().unwrap().state().active_channel, 1);
    assert_eq!(app.find_accessible("560"), Some(r560_idle));

    assert!(app.find_exact_text("Slices").is_some());
    assert!(app.find_exact_text("/").is_some());
    assert!(app.find_exact_text("L0").is_some() || app.find_exact_text("L1").is_some());
    assert!(app.find_exact_text("Ideal").is_none());
    assert!(app.find_exact_text("Resident").is_none());
    assert!(app.find_exact_text("Shown").is_none());

    app.click_accessible("Hide 488");
    app.click_accessible("Hide 560");
    app.step();
    let row1_dashes = app
        .last_texts
        .iter()
        .filter(|(t, r)| t == "—" && (r.center().y - slices_idle.center().y).abs() < 16.0)
        .count();
    assert!(
        row1_dashes >= 5,
        "hiding all channels must show em-dash placeholders in compact LODs, got {row1_dashes}"
    );
    app.click_accessible("Show 488");
    app.click_accessible("Show 560");
    app.step();

    app.click_exact_text("File");
    app.step();
    assert!(app.find_exact_text("New tab").is_none());
    assert!(app.find_exact_text("Open another dataset...").is_none());
    assert!(app.find_exact_text("Close tab").is_none());
    app.key_tap(egui::Key::Escape, egui::Modifiers::NONE);
    app.step();

    app.click_pos(summary_rect.center());
    app.step();
    assert!(app.find_exact_text("Voxels").is_some());
    assert!(app.find_exact_text("LOD levels").is_some());
    app.click_pos(app.panel_center(PanelKind::Xy));
    app.step();

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().brush_3d = true;
        s.annotations_mut().brush_radius = 10.0;
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [32.0, 32.0, 16.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
        s.mark_all_dirty();
    }
    app.step();
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 16])
            .unwrap(),
        1
    );

    app.click_exact_text("Edit");
    app.step();
    app.click_exact_text("Undo");
    app.step();
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 16])
            .unwrap(),
        0
    );

    app.click_exact_text("Edit");
    app.step();
    app.click_exact_text("Redo");
    app.step();
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 16])
            .unwrap(),
        1
    );

    let seg_path = dir.path().join("saved_seg.sqlite");
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .save_file
        .push_back(Some(seg_path.clone()));
    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("Segmentation").unwrap().center());
    app.step();
    app.click_exact_text("Save");
    app.step();
    assert!(seg_path.exists());
    assert!(
        !app.app
            .session()
            .unwrap()
            .annotations()
            .has_unsaved_changes()
    );

    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [40.0, 40.0, 16.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
    }
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .has_unsaved_changes()
    );
    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("Segmentation").unwrap().center());
    app.step();
    app.click_exact_text("Save");
    app.step();
    assert!(
        !app.app
            .session()
            .unwrap()
            .annotations()
            .has_unsaved_changes(),
        "second Save must write directly to last saved path without prompting"
    );

    app.click_exact_text("Help");
    app.step();
    app.click_exact_text("Controls");
    app.step();
    app.step();
    assert!(app.find_exact_text("Desktop").is_some());
    assert!(app.find_exact_text("Virtual Reality").is_some());
    app.click_exact_text("Virtual Reality");
    app.step();
    assert!(app.find_exact_text("Volume & Slice").is_some());
    app.key_tap(egui::Key::Escape, egui::Modifiers::NONE);
    app.step();

    app.click_exact_text("Help");
    app.step();
    app.click_exact_text("About");
    app.step();
    assert!(app.find_exact_text("About Mirante4D").is_some());
    assert!(app.find_exact_text("Kirchhausen Lab").is_some());
    assert!(app.find_exact_text("SpatialDINO").is_some());

    app.resize(960, 640);
    app.step();
    let help_narrow = app.find_exact_text("Help").expect("Help at 960px");
    let vr_narrow = app.find_exact_text("Enter VR").expect("Enter VR at 960px");
    assert!(help_narrow.right() < vr_narrow.left());
}

fn count_diff_pixels_in_rect(a: &[u8], b: &[u8], width: u32, rect: egui::Rect) -> usize {
    let x0 = (rect.left().max(0.0) as u32).min(width);
    let x1 = (rect.right().max(0.0) as u32).min(width);
    let h = (a.len() / 4) as u32 / width.max(1);
    let y0 = (rect.top().max(0.0) as u32).min(h);
    let y1 = (rect.bottom().max(0.0) as u32).min(h);
    let mut diffs = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * width + x) as usize) * 4;
            let d = (i16::from(a[i]) - i16::from(b[i])).abs()
                + (i16::from(a[i + 1]) - i16::from(b[i + 1])).abs()
                + (i16::from(a[i + 2]) - i16::from(b[i + 2])).abs();
            if d > 30 {
                diffs += 1;
            }
        }
    }
    diffs
}
