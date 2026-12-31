use crate::common::{E2eApp, shared_fixtures};
use egui::{Modifiers, Pos2};
use m4d_app::AppConfig;
use m4d_render::ClipBounds;
use m4d_testkit::packages::build_4d_2lod_multibrick_pkg;
use m4d_testkit::sources::write_synthetic_tiff_stack;
use m4d_viewer::{ActiveTool, MemoryBudgets, PanelKind, ViewerCommand};
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn multi_dataset_tabs_switch_duplicate_notice_undo_guard_and_preprocess_cancel() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);
    assert_eq!(app.app.tab_count(), 1);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelOpacity {
            ch: 0,
            opacity: 0.42,
        });
    app.step();

    app.click_accessible("New tab");
    app.step();
    assert_eq!(app.app.tab_count(), 2);
    assert!(app.app.session().is_none());
    assert!(app.find_exact_text("Open a dataset").is_some());

    app.drop_file(fx.multi_2lod.clone());
    app.step();
    assert!(app.app.has_duplicate_notice());
    assert!(
        app.find_text_containing("This dataset is already open")
            .is_some()
    );
    app.click_exact_text("Switch to tab");
    app.settle(20);
    assert_eq!(app.app.active_tab_index(), 0);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );
    assert!((app.app.session().unwrap().state().channels[0].opacity - 0.42).abs() < 1e-5);

    app.click_exact_text("New Tab");
    app.step();
    app.drop_file(fx.series_4d_4.clone());
    app.click_exact_text("Load dataset");
    app.settle(25);
    assert_eq!(app.app.tab_count(), 2);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );

    app.click_exact_text("Multi2Lod");
    app.settle(20);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [32.0, 32.0, 20.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
    }
    assert!(app.app.session().unwrap().has_undo_or_redo());
    app.step();

    app.click_exact_text("Series4D");
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    assert!(app.find_exact_text("Clear undo history").is_some());
    app.click_exact_text("Cancel");
    app.step();
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );

    app.click_exact_text("Series4D");
    app.step();
    app.click_exact_text("Switch Tab");
    app.settle(25);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );

    app.click_exact_text("Multi2Lod*");
    app.settle(25);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .has_unsaved_changes()
    );
    assert!(!app.app.session().unwrap().has_undo_or_redo());
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 20])
            .unwrap(),
        1
    );

    app.click_exact_text("Series4D");
    app.settle(20);
    app.click_accessible("Close Multi2Lod");
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    app.click_exact_text("Discard");
    app.settle(20);
    assert_eq!(app.app.tab_count(), 1);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );

    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("src");
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();
    let tif = write_synthetic_tiff_stack(&src_dir, "big.tif", 256, 256, 64);

    app.click_accessible("New tab");
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.click_exact_text("Save to folder");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif]));
    app.click_exact_text("Files...");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(out_dir));
    app.click_exact_text("Choose destination directory");
    app.step();
    app.click_exact_text("Process dataset");
    assert!(app.app.active_tab_is_preprocessing());
    app.click_exact_text("Series4D");
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    assert!(app.find_exact_text("Cancel preprocessing").is_some());
    app.click_exact_text("Cancel & Switch");
    app.settle(25);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );
}

#[test]
fn focus_view_sidebar_3d_centroid_2d_overlay_and_exit_keeps_camera() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let mut cfg = AppConfig::default();
    cfg.auto_memory = false;
    cfg.budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 10 * 1024 * 1024,
    };
    let mut app = E2eApp::with_config(1280, 1100, cfg);
    app.open_package(&pkg);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelWindow {
            ch: 0,
            low: 0.0,
            high: 255.0,
        });
    app.settle(60);

    assert_eq!(app.app.session().unwrap().last_published_volume_lod(), 1);

    app.click_exact_text("Render");
    app.step();
    app.click_exact_text("Edit ROI");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::FocusBox
    );

    let vol_center = app.panel_center(PanelKind::Volume3D);
    app.right_click_pos(vol_center);
    app.step();
    assert!(app.app.session().unwrap().state().focus_roi.has_box);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetFocusRoiBounds(ClipBounds {
            min_norm: [0.0, 0.0, 0.0],
            max_norm: [0.25, 0.25, 0.5],
        }));
    app.step();
    assert!(app.find_text_containing("Target L0").is_some());

    app.click_exact_text("Focus");
    app.settle(60);
    assert!(app.app.session().unwrap().state().focus_roi.active);
    assert_eq!(app.app.session().unwrap().last_published_volume_lod(), 0);
    assert!(app.find_exact_text("Exit Focus").is_some());
    assert!(app.find_exact_text("Focus 3D").is_none());
    assert!(app.find_exact_text("L0").is_some());

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let frame = app.read_frame_rgba8();
    let cyan_xy =
        app.count_pixels_in_rect(&frame, xy_rect, |p| p[2] > 180 && p[1] > 160 && p[0] < 120);
    assert!(
        cyan_xy > 20,
        "expected cyan Focus ROI overlay on XY slice, got {cyan_xy}"
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::RotateSlice {
            kind: PanelKind::Xy,
            dx_px: 35.0,
            dy_px: 25.0,
            viewport: [400, 400],
        });
    app.step();
    let oblique_frame = app.read_frame_rgba8();
    let cyan_oblique = app.count_pixels_in_rect(&oblique_frame, xy_rect, |p| {
        p[2] > 180 && p[1] > 160 && p[0] < 120
    });
    assert!(
        cyan_oblique > 15,
        "expected cyan Focus ROI oblique polygon on rotated XY slice, got {cyan_oblique}"
    );

    let p0 = app.panel_center(PanelKind::Volume3D);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    app.drag(&[p0, Pos2::new(p0.x + 60.0, p0.y - 30.0)], shift);
    app.step();
    let cam_before = app.app.session().unwrap().state().camera;

    app.click_exact_text("Exit Focus");
    app.settle(60);
    assert!(!app.app.session().unwrap().state().focus_roi.active);
    assert_eq!(app.app.session().unwrap().last_published_volume_lod(), 1);
    assert_eq!(
        app.app.session().unwrap().state().camera.orientation(),
        cam_before.orientation()
    );
    assert_eq!(
        app.app.session().unwrap().state().camera.target_world,
        cam_before.target_world
    );
    assert_eq!(
        app.app.session().unwrap().state().camera.distance,
        cam_before.distance
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetClipBounds(ClipBounds {
            min_norm: [0.1, 0.2, 0.3],
            max_norm: [0.8, 0.9, 1.0],
        }));
    app.step();
    app.click_exact_text("From Clip");
    app.step();
    let copied = app.app.session().unwrap().state().focus_roi.bounds;
    assert!((copied.min_norm[0] - 0.1).abs() < 1e-6 && (copied.max_norm[1] - 0.9).abs() < 1e-6);

    app.click_exact_text("Clear");
    app.step();
    assert!(!app.app.session().unwrap().state().focus_roi.has_box);
}

#[test]
fn resource_monitor_popover_and_settings_toggle_telemetry_on_demand() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.step();
    assert!(!app.app.telemetry_active());

    assert!(app.find_accessible("System & app resources").is_none());
    assert!(app.find_accessible("Memory settings").is_none());
    app.click_accessible("System resources");
    app.step();
    assert!(app.app.telemetry_active());
    assert!(app.find_exact_text("System resources").is_some());
    assert!(app.find_exact_text("Automatic").is_some());
    assert!(app.find_exact_text("App VRAM").is_some());
    assert!(app.find_exact_text("App RAM").is_some());
    assert!(app.find_exact_text("App CPU").is_some());
    assert!(app.find_exact_text("System CPU").is_some());

    for _ in 0..120 {
        std::thread::sleep(Duration::from_millis(25));
        app.step();
        if app.find_exact_text("System RAM").is_some() {
            break;
        }
    }
    assert!(app.find_exact_text("System RAM").is_some());

    app.click_pos(Pos2::new(20.0, 760.0));
    app.step();
    app.step();
    assert!(!app.app.telemetry_active());

    app.open_package(&fx.multi_2lod);
    assert!(!app.app.telemetry_active());

    app.click_exact_text("Settings");
    app.step();
    assert!(!app.app.telemetry_active());
    assert!(app.find_exact_text("App VRAM").is_none());

    app.click_accessible("System resources");
    app.step();
    assert!(app.app.telemetry_active());
    assert!(app.find_exact_text("System resources").is_some());
    assert!(app.find_exact_text("Automatic").is_some());
    assert!(app.find_exact_text("App VRAM").is_some());

    app.click_pos(Pos2::new(20.0, 760.0));
    app.step();
    app.step();
    assert!(!app.app.telemetry_active());
}

#[test]
fn tab_failure_recovery_pkg_id_dedup_shift_quit_guard_and_modal_escape() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();

    let copied_pkg = dir.path().join("multi_copy.m4d");
    copy_dir_recursive(&fx.multi_2lod, &copied_pkg);

    let corrupt_pkg = dir.path().join("corrupt.m4d");
    copy_dir_recursive(&fx.series_4d_4, &corrupt_pkg);
    std::fs::remove_file(corrupt_pkg.join("index.bin")).unwrap();

    let mut app = E2eApp::new(1280, 900);
    app.open_package(&fx.multi_2lod);
    assert_eq!(app.app.tab_count(), 1);

    app.app.request_open_in_new_tab(app.gpu, &corrupt_pkg);
    app.step();
    assert_eq!(app.app.tab_count(), 1);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );

    app.app.request_open_in_new_tab(app.gpu, &copied_pkg);
    app.step();
    app.step();
    assert!(app.app.has_duplicate_notice());
    assert_eq!(app.app.tab_count(), 1);
    app.click_exact_text("Switch to tab");
    app.step();
    assert!(!app.app.has_duplicate_notice());

    app.app.request_open_in_new_tab(app.gpu, &fx.series_4d_4);
    app.settle(20);
    assert_eq!(app.app.tab_count(), 2);
    assert_eq!(app.app.active_tab_index(), 1);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );

    app.click_accessible("Close Multi2Lod");
    app.settle(15);
    assert_eq!(app.app.tab_count(), 1);
    assert_eq!(app.app.active_tab_index(), 0);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [20.0, 20.0, 10.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
    }
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::FocusBox));
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::FocusBox
    );

    app.app.request_new_tab(app.gpu);
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    app.key_tap(egui::Key::Escape, Modifiers::NONE);
    app.step();
    assert!(!app.app.has_pending_tab_confirm());
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::FocusBox
    );

    app.app.request_new_tab(app.gpu);
    app.step();
    app.click_exact_text("Switch Tab");
    app.settle(15);
    assert_eq!(app.app.tab_count(), 2);
    assert!(app.app.session().is_none());

    app.app.request_quit();
    app.step();
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    assert!(app.find_exact_text("Unsaved changes").is_some());
    app.click_exact_text("Quit");
    app.step();
    assert!(app.app.quit_requested);

    app.app.quit_requested = false;
    app.click_accessible("Close Series4D");
    app.step();
    app.step();
    app.click_exact_text("Discard");
    app.step();
    assert_eq!(app.app.tab_count(), 1);
    assert!(app.app.session().is_none());

    app.key_tap(egui::Key::W, Modifiers::CTRL);
    app.step();
    assert_eq!(app.app.tab_count(), 1);
    assert!(app.app.session().is_none());
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
