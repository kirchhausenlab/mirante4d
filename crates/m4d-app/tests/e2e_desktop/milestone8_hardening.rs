use crate::common::{E2eApp, shared_fixtures};
use egui::{CursorIcon, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
use m4d_app::{VrMenuTab, draw_vr_in_headset_menu, intensity_window::format_compact_number};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_render::ClipBounds;
use m4d_viewer::{ActiveTool, LayoutMode, PanelKind, TrackToolKind, ViewerCommand};
use m4d_vr::{VrMenuActions, VrPreferences, VrSliceMode};
use std::path::PathBuf;
use tempfile::tempdir;
use uuid::Uuid;

fn build_nm_u8_pkg(root: &std::path::Path) -> PathBuf {
    let dest = root.join("nm_pkg.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "NanometerPkg".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [64, 64, 32],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.05, 0.05, 0.1]),
        preferred_physical_unit: Some(PhysicalUnit::Nanometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 32],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "C0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let vox = vec![64u8; BRICK_PAYLOAD_VOXELS];
    writer
        .write_brick_u8(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &vox,
        )
        .unwrap();
    let hist = vec![1u64; IntensityType::U8.histogram_bins()];
    writer.finish(&[hist], true).unwrap()
}

#[test]
fn format_compact_number_handles_extremes_and_subnormals_without_looping() {
    let cases = [
        (f64::MAX, None),
        (-f64::MAX, None),
        (1.795e308, None),
        (1e305, Some(1e-10)),
        (f64::from_bits(1), None),
        (-f64::from_bits(1), None),
    ];
    for (val, res) in cases {
        let s = format_compact_number(val, res);
        assert!(!s.is_empty(), "empty output for {val:?}");
        assert!(
            !s.contains("inf") && !s.contains("NaN"),
            "non-finite string {s:?} for {val:?}"
        );
    }
    assert_eq!(format_compact_number(f64::MAX, None), "1.8e+308");
    assert_eq!(format_compact_number(-f64::MAX, None), "-1.8e+308");
    assert_eq!(format_compact_number(9.999e-309, None), "1e-308");
    assert_eq!(format_compact_number(f64::NAN, None), "—");
    assert_eq!(format_compact_number(f64::INFINITY, None), "—");
}

#[test]
fn track_edit_single_undo_escape_cancel_and_locked_buttons() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add tracks channel");
    app.step();
    app.click_exact_text("Add object");
    app.step();

    let ch_id = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_track_channel
        .unwrap();
    let tid = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_track_id
        .unwrap();
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Place,
        )));
    app.step();

    let xy_c = app.panel_center(PanelKind::Xy);
    app.right_click_pos(xy_c);
    app.settle(5);

    let orig = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap()[0];

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Edit,
        )));
    app.step();
    app.right_drag(
        &[xy_c, Pos2::new(xy_c.x + 40.0, xy_c.y - 25.0)],
        Modifiers::NONE,
    );
    app.settle(5);

    let moved = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap()[0];
    assert!((moved.x - orig.x).hypot(moved.y - orig.y) > 1.0);

    assert!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .undo_tracks()
            .unwrap()
    );
    app.settle(3);
    let after_one_undo = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap()[0];
    assert!(
        (after_one_undo.x - orig.x).abs() < 1e-6 && (after_one_undo.y - orig.y).abs() < 1e-6,
        "one undo must restore original track position, got {after_one_undo:?} vs {orig:?}"
    );

    app.right_drag_and_escape(
        &[xy_c, Pos2::new(xy_c.x + 35.0, xy_c.y + 20.0)],
        Modifiers::NONE,
    );
    app.settle(3);
    let after_esc = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap()[0];
    assert!((after_esc.x - orig.x).abs() < 1e-6 && (after_esc.y - orig.y).abs() < 1e-6);
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .drag_track_override
            .is_none()
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Edit,
        )));
    let tid_b = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(ch_id, Some("TrackB"), None)
        .unwrap()
        .id;
    let cam_before = app.app.session().unwrap().state().camera.target_world;
    let slice_before = app.app.session().unwrap().state().slices.cursor_world;
    app.step_events(vec![Event::PointerMoved(xy_c)], Modifiers::NONE);
    app.step_events(
        vec![Event::PointerButton {
            pos: xy_c,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step_events(
        vec![Event::Key {
            key: egui::Key::PageDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert_eq!(
        app.app.session().unwrap().annotations().active_track_id,
        Some(tid)
    );
    let drag_end = Pos2::new(xy_c.x + 30.0, xy_c.y - 15.0);
    app.step_events(vec![Event::PointerMoved(drag_end)], Modifiers::NONE);
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .drag_track_override
            .is_some(),
        "dragging in TrackTool::Edit must keep dragging without leaking into pan/orbit"
    );
    assert_eq!(
        app.app.session().unwrap().state().camera.target_world,
        cam_before
    );
    assert_eq!(
        app.app.session().unwrap().state().slices.cursor_world,
        slice_before
    );
    app.step_events(
        vec![Event::PointerButton {
            pos: drag_end,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .drag_track_override
            .is_none()
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .tracks()
            .unwrap()
            .points_for_track(tid_b)
            .unwrap()
            .is_empty()
    );
    assert!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .undo_tracks()
            .unwrap()
    );
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .delete_track(tid_b)
        .unwrap();
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .active_track_id = Some(tid);
    app.step();

    app.click_accessible("Lock");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .track_record(tid)
            .unwrap()
            .locked
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(1));
    app.step();
    let add_rect = app.find_exact_text("+ Point at Cursor").unwrap();
    app.click_pos(add_rect.center());
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .tracks()
            .unwrap()
            .points_for_channel(ch_id)
            .unwrap()
            .len(),
        1
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(0));
    app.step();
    let clear_rect = app.find_exact_text("Clear at T").unwrap();
    app.click_pos(clear_rect.center());
    app.step();
    app.right_drag(&[xy_c, Pos2::new(xy_c.x + 30.0, xy_c.y)], Modifiers::NONE);
    app.step();
    let locked_pts = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap();
    assert_eq!(locked_pts.len(), 1);
    assert!((locked_pts[0].x - orig.x).abs() < 1e-6 && (locked_pts[0].y - orig.y).abs() < 1e-6);
}

#[cfg(target_os = "linux")]
#[test]
fn settings_tab_persists_hover_marker_and_default_filtering_in_isolated_config_dir() {
    use m4d_app::AppConfig;
    use m4d_render::Filtering;
    const CHILD_ENV: &str = "M4D_TEST_CFG_PERSIST_CHILD";
    if std::env::var_os(CHILD_ENV).is_none() {
        let cfg_home = tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("milestone8_hardening::settings_tab_persists_hover_marker_and_default_filtering_in_isolated_config_dir")
            .env(CHILD_ENV, "1")
            .env("XDG_CONFIG_HOME", cfg_home.path())
            .status()
            .unwrap();
        assert!(status.success());
        let saved: AppConfig = serde_json::from_slice(
            &std::fs::read(cfg_home.path().join("mirante4d").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert!(!saved.show_hover_aid);
        assert_eq!(saved.default_filtering, Filtering::Nearest);
        return;
    }

    let fx = shared_fixtures();
    let mut app = E2eApp::with_config(1280, 800, AppConfig::load());
    app.open_package(&fx.multi_2lod);
    app.click_exact_text("Render");
    app.step();
    assert!(app.find_exact_text("Slice crosshairs").is_none());

    app.click_exact_text("Settings");
    app.step();
    assert!(app.app.config.show_hover_aid);
    assert_eq!(app.app.config.default_filtering, Filtering::Trilinear);

    app.click_exact_text("Show hover marker");
    app.step();
    assert!(!app.app.config.show_hover_aid);

    let vol_filt_row = app.find_exact_text("3D interpolation").unwrap();
    let combo_rect = app
        .last_texts
        .iter()
        .find(|(t, r)| t == "Trilinear" && (r.center().y - vol_filt_row.center().y).abs() < 12.0)
        .map(|(_, r)| *r)
        .expect("3D interpolation combo text");
    app.click_pos(combo_rect.center());
    app.step();
    let nearest_rect = app
        .last_texts
        .iter()
        .rfind(|(t, r)| t == "Nearest" && r.center().y > vol_filt_row.center().y)
        .map(|(_, r)| *r)
        .expect("3D interpolation Nearest popup option");
    app.click_pos(nearest_rect.center());
    app.step();
    assert_eq!(app.app.config.default_filtering, Filtering::Nearest);
    let loaded = AppConfig::load();
    assert!(!loaded.show_hover_aid);
    assert_eq!(loaded.default_filtering, Filtering::Nearest);
}

#[test]
fn focus_2d_and_3d_drag_released_over_floating_chrome_clears_drag_state() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 900);
    app.open_package(&fx.multi_2lod);
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
        s.dispatch(ViewerCommand::SetFocusRoiBounds(ClipBounds {
            min_norm: [0.2, 0.2, 0.2],
            max_norm: [0.8, 0.8, 0.8],
        }));
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::FocusBox));
    }
    app.settle(10);

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let xy_start = xy_rect.center();
    let xy_chrome_btn = Pos2::new(xy_rect.right() - 18.0, xy_rect.top() + 18.0);
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    app.step_events(vec![Event::PointerMoved(xy_start)], ctrl);
    app.step_events(
        vec![Event::PointerButton {
            pos: xy_start,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: ctrl,
        }],
        ctrl,
    );
    app.step_events(
        vec![Event::PointerMoved(Pos2::new(
            xy_start.x + 12.0,
            xy_start.y + 8.0,
        ))],
        ctrl,
    );
    assert_eq!(app.last_cursor_icon, CursorIcon::Grabbing);
    app.step_events(
        vec![
            Event::PointerMoved(xy_chrome_btn),
            Event::PointerButton {
                pos: xy_chrome_btn,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    assert_ne!(app.last_cursor_icon, CursorIcon::Grabbing);
    let after_2d_release = app.app.session().unwrap().state().focus_roi.bounds;
    app.move_pointer(Pos2::new(xy_rect.left() + 40.0, xy_rect.bottom() - 40.0));
    assert_eq!(
        app.app.session().unwrap().state().focus_roi.bounds,
        after_2d_release
    );
    assert_ne!(app.last_cursor_icon, CursorIcon::Grabbing);

    let vol_rect = app.panel_rect(PanelKind::Volume3D);
    let vol_start = vol_rect.center();
    let vol_chrome_btn = Pos2::new(vol_rect.right() - 18.0, vol_rect.top() + 18.0);
    app.step_events(vec![Event::PointerMoved(vol_start)], ctrl);
    app.step_events(
        vec![Event::PointerButton {
            pos: vol_start,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: ctrl,
        }],
        ctrl,
    );
    app.step_events(
        vec![Event::PointerMoved(Pos2::new(
            vol_start.x + 14.0,
            vol_start.y - 10.0,
        ))],
        ctrl,
    );
    assert_eq!(app.last_cursor_icon, CursorIcon::Grabbing);
    app.step_events(
        vec![
            Event::PointerMoved(vol_chrome_btn),
            Event::PointerButton {
                pos: vol_chrome_btn,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    assert_ne!(app.last_cursor_icon, CursorIcon::Grabbing);
    let after_3d_release = app.app.session().unwrap().state().focus_roi.bounds;
    app.move_pointer(Pos2::new(vol_rect.left() + 40.0, vol_rect.bottom() - 40.0));
    assert_eq!(
        app.app.session().unwrap().state().focus_roi.bounds,
        after_3d_release
    );
    assert_ne!(app.last_cursor_icon, CursorIcon::Grabbing);
}

#[test]
fn seg_brush_physical_unit_uses_package_unit_and_vr_menu_timepoint_is_one_based() {
    let dir = tempdir().unwrap();
    let nm_pkg = build_nm_u8_pkg(dir.path());
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&nm_pkg);
    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    app.click_exact_text("Physical");
    app.step();
    let diam_idx = app
        .last_texts
        .iter()
        .position(|(t, _)| t == "Diameter")
        .expect("Diameter label");
    let diam_val = &app.last_texts[diam_idx + 1].0;
    assert_eq!(diam_val, "800.00 nm");
    let rad_um = app.app.session().unwrap().annotations().brush_radius;
    assert!((rad_um - 0.4).abs() < 0.05);

    let fx = shared_fixtures();
    app.open_package(&fx.series_4d_4);
    assert_eq!(app.app.session().unwrap().state().timepoint, 0);
    let ctx = egui::Context::default();
    let mut tab = VrMenuTab::Channel;
    let mut actions = VrMenuActions {
        prefs: VrPreferences::default(),
        supports_ar: true,
        slice_mode: VrSliceMode::Off,
        place_slice: false,
        reset_placement: false,
        return_to_desktop: false,
    };
    let now = app.clock;
    let mut config = app.app.config.clone();
    let session = app.app.session_mut().unwrap();
    let mut output = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1024.0, 1280.0))),
            ..Default::default()
        },
        |ui| {
            draw_vr_in_headset_menu(ui, session, &mut config, &mut tab, &mut actions, now);
        },
    );
    let mut texts = Vec::new();
    for cs in &output.shapes {
        if let egui::Shape::Text(t) = &cs.shape {
            texts.push(t.galley.text().to_string());
        }
    }
    output.textures_delta.clear();
    assert!(
        texts.iter().any(|t| t == "1/4"),
        "expected 1-based timepoint readout '1/4' in VR menu texts: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t == "0/4" || t == "0"),
        "unexpected 0-based timepoint readout in VR menu texts: {texts:?}"
    );
}
