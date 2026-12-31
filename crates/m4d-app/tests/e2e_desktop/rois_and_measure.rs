use crate::common::{E2eApp, shared_fixtures};
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use m4d_annotations::{ActiveRoi, RoiShape};
use m4d_viewer::{ActiveTool, PanelKind, RoiToolKind, ViewerCommand};
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn wait_for_measure(app: &mut E2eApp) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.step();
        let busy = app
            .app
            .session()
            .is_some_and(|s| s.annotations().is_measure_running());
        if !busy {
            app.step();
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("measure job did not finish within 10s");
}

fn wait_for_live_profile(app: &mut E2eApp) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.step();
        let has_plot = app
            .app
            .session()
            .is_some_and(|s| s.annotations().last_live_plot().is_some());
        let pending = app
            .app
            .session()
            .is_some_and(|s| s.annotations().is_live_profile_pending());
        if has_plot && !pending {
            app.step();
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("live profile job did not finish within 10s");
}

fn panel_pt(rect: egui::Rect, fx: f32, fy: f32) -> Pos2 {
    Pos2::new(
        rect.left() + rect.width() * fx,
        rect.top() + rect.height() * fy,
    )
}

#[test]
fn roi_2d_draw_quick_click_edit_select_dismiss_and_tool_priority() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1400, 900);
    app.open_package(&fx.multi_2lod);
    app.settle(20);

    let xy = app.panel_rect(PanelKind::Xy);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Box,
        )));
    app.step();

    let p0 = panel_pt(xy, 0.30, 0.30);
    let p1 = panel_pt(xy, 0.70, 0.70);
    app.right_drag(&[p0, p1], Modifiers::NONE);
    app.step();

    let box_shape = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_roi()
        .expect("Box ROI drawn by Right-drag")
        .shape;
    assert!(matches!(box_shape, RoiShape::Box { .. }));
    assert!(
        !app.app.session().unwrap().annotations().has_unsaved_rois(),
        "ephemeral active ROI must not mark rois.sqlite dirty"
    );

    let miss_pt = panel_pt(xy, 0.08, 0.08);
    app.ctrl_right_drag(&[miss_pt, panel_pt(xy, 0.18, 0.18)]);
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .unwrap()
            .shape,
        box_shape,
        "Ctrl+Right-drag missing ROI handles must never create a new ROI"
    );

    let pan_start = panel_pt(xy, 0.05, 0.05);
    app.drag(
        &[pan_start, panel_pt(xy, 0.25, 0.05), pan_start],
        Modifiers::NONE,
    );
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some(),
        "Left-drag pan returning to origin must not dismiss Active ROI"
    );

    let empty = panel_pt(xy, 0.05, 0.05);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
    app.step();
    app.click_pos(empty);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_none(),
        "bare Left-click on empty space in Hand mode dismisses Active ROI"
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Line,
        )));
    app.step();
    let lp0 = panel_pt(xy, 0.25, 0.50);
    let lp1 = panel_pt(xy, 0.75, 0.50);
    app.right_click_pos(lp0);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_none(),
        "first quick-click stores pending_p0 without committing yet"
    );
    app.right_click_pos(lp1);
    app.step();
    let line_shape = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_roi()
        .expect("second quick-click completes Line ROI")
        .shape;
    assert!(matches!(line_shape, RoiShape::Line { .. }));

    let line_mid = Pos2::new(0.5 * (lp0.x + lp1.x), 0.5 * (lp0.y + lp1.y));
    app.step_events(vec![Event::PointerMoved(line_mid)], Modifiers::NONE);
    assert_eq!(
        app.last_cursor_icon,
        egui::CursorIcon::Default,
        "hovering ROI centroid handle without Ctrl must keep default cursor"
    );
    let ctrl_mod = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    app.step_events(vec![Event::PointerMoved(line_mid)], ctrl_mod);
    assert_eq!(
        app.last_cursor_icon,
        egui::CursorIcon::Grab,
        "hovering ROI centroid handle while holding Ctrl must show Grab cursor"
    );
    app.ctrl_right_drag(&[line_mid, Pos2::new(line_mid.x, line_mid.y + 18.0)]);
    app.step();
    let moved_line = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_roi()
        .unwrap()
        .shape;
    assert!(
        (moved_line.centroid()[1] - line_shape.centroid()[1]).abs() > 0.2,
        "Ctrl+Right-drag on ROI centroid handle must translate ROI"
    );
    app.ctrl_right_drag(&[Pos2::new(line_mid.x, line_mid.y + 18.0), line_mid]);
    app.step();

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.settle(5);
    let seg_tool = app.app.session().unwrap().state().active_tool;
    assert!(matches!(seg_tool, ActiveTool::Seg(_)));
    app.click_pos(empty);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some(),
        "bare Left-click on empty space while Seg tool is active must not dismiss Active ROI"
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::FocusBox));
    app.step();
    app.click_pos(empty);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some(),
        "bare Left-click on empty space while FocusBox tool is active must not dismiss Active ROI"
    );

    app.right_drag(
        &[panel_pt(xy, 0.25, 0.25), panel_pt(xy, 0.65, 0.65)],
        Modifiers::NONE,
    );
    app.step();
    assert!(app.app.session().unwrap().state().focus_roi.has_box);
    let focus_bounds_before = app.app.session().unwrap().state().focus_roi.bounds;
    app.ctrl_right_drag(&[panel_pt(xy, 0.04, 0.04), panel_pt(xy, 0.10, 0.10)]);
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().focus_roi.bounds,
        focus_bounds_before,
        "Ctrl+Right-drag missing FocusBox handles must never overwrite FocusBox"
    );
    app.right_drag_and_escape(
        &[panel_pt(xy, 0.35, 0.35), panel_pt(xy, 0.75, 0.75)],
        Modifiers::NONE,
    );
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .focus_roi
            .draft_bounds
            .is_none(),
        "Esc cancels in-flight Focus View draft"
    );
    app.key_tap(Key::Enter, Modifiers::NONE);
    app.step();
    assert!(app.app.session().unwrap().state().focus_roi.active);
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Hand
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Box,
        )));
    app.step();
    assert!(matches!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .map(|r| r.shape),
        Some(RoiShape::Line { .. })
    ));
    app.step_events(vec![Event::PointerMoved(p0)], Modifiers::NONE);
    app.step_events(
        vec![Event::PointerButton {
            pos: p0,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step_events(vec![Event::PointerMoved(p1)], Modifiers::NONE);
    assert!(matches!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .map(|r| r.shape),
        Some(RoiShape::Box { .. })
    ));
    app.step_events(vec![Event::WindowFocused(false)], Modifiers::NONE);
    app.step_events(vec![Event::WindowFocused(true)], Modifiers::NONE);
    app.step_events(
        vec![Event::PointerButton {
            pos: p1,
            button: PointerButton::Secondary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step();
    assert!(
        matches!(
            app.app
                .session()
                .unwrap()
                .annotations()
                .active_roi()
                .map(|r| r.shape),
            Some(RoiShape::Line { .. })
        ),
        "blur during ROI draw cancels draft without overwriting existing active ROI"
    );
}

#[test]
fn roi_manager_global_undo_lock_clear_modal_escape_stages_and_page_cycle() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1400, 900);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    let (dims, sp) = {
        let s = app.app.session().unwrap();
        (
            s.manifest().dimensions_xyz,
            s.manifest().effective_spacing_micrometers(),
        )
    };
    let max_x = f64::from(dims[0]) * sp[0];
    let max_y = f64::from(dims[1]) * sp[1];
    let max_z = f64::from(dims[2]) * sp[2];

    let shape1 = RoiShape::from_aabb_box(
        [max_x * 0.1, max_y * 0.1, max_z * 0.5],
        [max_x * 0.5, max_y * 0.5, max_z * 0.5],
    );
    let shape2 = RoiShape::Line {
        p0: [max_x * 0.1, max_y * 0.5, max_z * 0.5],
        p1: [max_x * 0.9, max_y * 0.5, max_z * 0.5],
        thickness_voxels: 1,
    };

    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            None,
            Some(ActiveRoi {
                shape: shape1,
                timepoint: Some(0),
                linked_saved_id: None,
            }),
        );
    app.step();

    app.key_tap(Key::T, Modifiers::NONE);
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        1
    );
    assert!(app.app.session().unwrap().annotations().has_unsaved_rois());

    app.click_exact_text("Analyze");
    app.step();
    app.click_exact_text("ROI Manager");
    app.step();
    assert!(app.find_exact_text("ROI Manager").is_some());

    let prev_active = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_roi()
        .cloned();
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            prev_active,
            Some(ActiveRoi {
                shape: shape2,
                timepoint: Some(1),
                linked_saved_id: None,
            }),
        );
    app.key_tap(Key::T, Modifiers::NONE);
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        2
    );

    let first_id = app.app.session().unwrap().annotations().roi_records()[0].id;
    let second_id = app.app.session().unwrap().annotations().roi_records()[1].id;
    {
        let rec = app.app.session().unwrap().annotations().roi_records()[0].clone();
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .rois_mut()
            .unwrap()
            .update_roi_metadata(
                rec.id,
                rec.name,
                rec.color_rgb,
                rec.visible,
                true,
                rec.timepoint,
            )
            .unwrap();
    }
    app.step();

    app.click_exact_text("Clear all");
    app.step();
    assert!(app.find_exact_text("Clear all ROIs").is_some());
    assert!(
        app.find_exact_text("Delete all unlocked ROIs from ROI Manager?")
            .is_some()
    );
    app.key_tap(Key::Escape, Modifiers::NONE);
    app.step();
    assert!(
        app.find_exact_text("Clear all ROIs").is_none(),
        "Esc Stage 0 dismisses blocking confirm modal first"
    );
    assert!(
        app.find_exact_text("ROI Manager").is_some(),
        "floating ROI Manager remains open after dismissing blocking modal"
    );
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        2
    );

    app.click_exact_text("Clear all");
    app.step();
    let confirm_btn = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Clear all")
        .expect("confirm Clear all button in modal")
        .1
        .center();
    app.click_pos(confirm_btn);
    app.step();
    let remaining = app.app.session().unwrap().annotations().roi_records();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, first_id, "locked ROI survives Clear all");

    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    let ctrl_shift = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::NONE
    };
    app.key_tap(Key::Z, ctrl);
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        2,
        "global Ctrl+Z restores cleared unlocked ROI"
    );
    app.key_tap(Key::Z, ctrl_shift);
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        1,
        "global Ctrl+Shift+Z re-applies clear"
    );
    app.key_tap(Key::Z, ctrl);
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        2
    );

    {
        let s = app.app.session_mut().unwrap();
        let tr_ch = s.create_track_channel("T1").unwrap();
        let tr = s
            .annotations_mut()
            .tracks_mut()
            .unwrap()
            .create_track(tr_ch.id, Some("Cell"), None)
            .unwrap();
        s.annotations_mut()
            .tracks_mut()
            .unwrap()
            .set_point(tr.id, 0, [1.0, 1.0, 1.0])
            .unwrap();
    }
    app.key_tap(Key::Z, ctrl);
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().roi_records().len(),
        2,
        "global MRU undo reverts most recent Track edit before older ROI edit"
    );
    let track_pts = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(app.app.session().unwrap().annotations().track_channels()[0].id)
        .unwrap()
        .len();
    assert_eq!(track_pts, 0);

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Line,
        )));
        s.select_saved_roi(first_id, false);
    }
    app.step();
    app.key_tap(Key::PageDown, Modifiers::NONE);
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .and_then(|r| r.linked_saved_id),
        Some(second_id),
        "PageDown cycles saved ROIs when Roi tool is active"
    );

    app.click_exact_text("Send to Focus View");
    app.step();
    assert!(
        app.app.session().unwrap().state().focus_roi.has_box
            && app.app.session().unwrap().state().focus_roi.show_box,
        "Send to Focus View sets Focus box bounds and show_box = true"
    );

    app.key_tap(Key::Escape, Modifiers::NONE);
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Hand,
        "Esc Stage 2 returns active ROI tool to Hand"
    );
    app.key_tap(Key::Escape, Modifiers::NONE);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_none(),
        "Esc Stage 3 dismisses Active ROI once in Hand"
    );
}

#[test]
fn roi_measure_tie_breaker_plot_profile_fiji_io_config_persist_and_tab_park_unsaved() {
    let fx = shared_fixtures();
    let cfg_dir = tempdir().unwrap();
    let cfg_path = cfg_dir.path().join("settings.json");
    let cfg = m4d_app::AppConfig::default().with_config_path(cfg_path.clone());
    let mut app = E2eApp::with_config(1400, 900, cfg);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    let (dims, sp) = {
        let s = app.app.session().unwrap();
        (
            s.manifest().dimensions_xyz,
            s.manifest().effective_spacing_micrometers(),
        )
    };
    let max_x = f64::from(dims[0]) * sp[0];
    let max_y = f64::from(dims[1]) * sp[1];
    let max_z = f64::from(dims[2]) * sp[2];

    let line = RoiShape::Line {
        p0: [max_x * 0.1, max_y * 0.5, max_z * 0.5],
        p1: [max_x * 0.9, max_y * 0.5, max_z * 0.5],
        thickness_voxels: 1,
    };
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            None,
            Some(ActiveRoi {
                shape: line,
                timepoint: None,
                linked_saved_id: None,
            }),
        );
    app.key_tap(Key::T, Modifiers::NONE);
    app.step();

    app.key_tap(Key::M, Modifiers::NONE);
    wait_for_measure(&mut app);
    assert!(
        !app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .is_empty(),
        "M with Active ROI measures ROI"
    );
    assert!(app.find_exact_text("Results").is_some());

    app.key_tap(Key::K, Modifiers::NONE);
    app.step();
    assert!(app.find_exact_text("Plot Profile").is_some());
    app.click_exact_text("Live");
    wait_for_live_profile(&mut app);
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .last_live_plot()
            .is_some()
    );

    app.click_exact_text("Set Measurements...");
    app.step();
    assert!(app.find_exact_text("Set Measurements").is_some());
    app.click_exact_text("Median");
    app.step();
    app.click_exact_text("Close");
    app.step();
    let persisted = std::fs::read_to_string(&cfg_path).expect("settings.json written");
    assert!(
        persisted.contains("\"show_median\": true") || persisted.contains("\"show_median\":true"),
        "MeasureConfig must persist to settings.json: {persisted}"
    );

    let io_dir = tempdir().unwrap();
    let zip_path = io_dir.path().join("exported_rois.zip");
    let csv_path = io_dir.path().join("results.csv");

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .save_file
        .push_back(Some(csv_path.clone()));
    app.click_exact_text("Export CSV...");
    app.step();
    app.step();
    assert!(csv_path.exists(), "Export CSV writes file");

    app.click_exact_text("Analyze");
    app.step();
    app.click_exact_text("Measure over T");
    wait_for_measure(&mut app);
    let rows_after_over_t = app
        .app
        .session()
        .unwrap()
        .annotations()
        .measure_results
        .rows
        .len();
    assert!(
        rows_after_over_t >= 4,
        "Measure over T produces rows across all 4 timepoints, got {rows_after_over_t}"
    );
    app.click_exact_text("Plot over T");
    app.step();
    assert!(app.find_exact_text("Time Series").is_some());
    app.click_exact_text("Profile");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .save_file
        .push_back(Some(zip_path.clone()));
    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("ROIs").unwrap().center());
    app.step();
    app.click_exact_text("Export Fiji (.roi / .zip)...");
    app.step();
    app.step();
    assert!(zip_path.exists(), "Export Fiji writes .zip archive");

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .open_file
        .push_back(Some(zip_path));
    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("ROIs").unwrap().center());
    app.step();
    app.click_exact_text("Import Fiji (.roi / .zip)...");
    app.step();
    app.step();
    assert!(
        app.app.session().unwrap().annotations().roi_records().len() >= 2,
        "Import Fiji adds imported ROIs into ROI Manager"
    );

    {
        let s = app.app.session_mut().unwrap();
        let seg = s.create_seg_channel("Cells").unwrap();
        s.annotations_mut().select_seg_channel(seg.id);
        s.annotations_mut().dismiss_active_roi();
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
        let vx = f64::from(dims[0] / 2);
        let vy = f64::from(dims[1] / 2);
        let vz = f64::from(dims[2] / 2);
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [vx, vy, vz], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
    }
    let rows_before_seg = app
        .app
        .session()
        .unwrap()
        .annotations()
        .measure_results
        .rows
        .len();
    app.key_tap(Key::M, Modifiers::NONE);
    wait_for_measure(&mut app);
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .len()
            > rows_before_seg,
        "M on Seg channel with no Active ROI and Hand tool measures active Seg label"
    );

    let prev_rows = app
        .app
        .session()
        .unwrap()
        .annotations()
        .measure_results
        .rows
        .len();
    app.click_accessible("New tab");
    app.step();
    assert!(app.find_exact_text("Clear undo history").is_some());
    app.click_exact_text("Switch Tab");
    app.step();
    app.open_package(&fx.multi_2lod);
    app.settle(10);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );
    app.click_accessible("Series4D");
    app.settle(10);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .len(),
        prev_rows,
        "park/resume preserves MeasureResultsTable"
    );
    assert!(
        app.app.session().unwrap().annotations().has_unsaved_rois(),
        "park/resume preserves rois_dirty"
    );

    app.click_accessible("Close Series4D");
    app.step();
    assert!(
        app.find_text_containing("Unsaved ROIs").is_some(),
        "closing tab with unsaved ROIs lists 'Unsaved ROIs' in: {}",
        app.all_text_joined()
    );
}

#[test]
fn results_window_summarize_delete_row_and_clear_do_not_panic() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1400, 900);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    let (dims, sp) = {
        let s = app.app.session().unwrap();
        (
            s.manifest().dimensions_xyz,
            s.manifest().effective_spacing_micrometers(),
        )
    };
    let line = RoiShape::Line {
        p0: [
            f64::from(dims[0]) * sp[0] * 0.1,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        p1: [
            f64::from(dims[0]) * sp[0] * 0.9,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        thickness_voxels: 1,
    };
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            None,
            Some(ActiveRoi {
                shape: line,
                timepoint: None,
                linked_saved_id: None,
            }),
        );
    app.step();

    app.key_tap(Key::M, Modifiers::NONE);
    wait_for_measure(&mut app);
    let initial_rows = app
        .app
        .session()
        .unwrap()
        .annotations()
        .measure_results
        .rows
        .len();
    assert_eq!(initial_rows, 1);

    assert!(
        app.find_text_containing(" | ").is_none(),
        "Results table must render aligned columns without pipe-joined strings"
    );
    let lbl_hdr = app.find_exact_text("Label").expect("Label header");
    let lbl_cell = app
        .find_exact_text("Active Line")
        .expect("Active Line cell");
    assert!(
        (lbl_hdr.left() - lbl_cell.left()).abs() <= 2.0,
        "Label header ({}) and cell ({}) must share left edge",
        lbl_hdr.left(),
        lbl_cell.left()
    );
    let len_str = {
        let s = app.app.session().unwrap();
        let cfg = &s.annotations().measure_config;
        let row = &s.annotations().measure_results.rows[0];
        let hdrs = m4d_viewer::MeasureResultsTable::headers(cfg);
        let cells = m4d_viewer::MeasureResultsTable::format_row(row, cfg);
        let len_idx = hdrs.iter().position(|h| *h == "Length").unwrap();
        cells[len_idx].clone()
    };
    let len_hdr = app.find_exact_text("Length").expect("Length header");
    let len_cell = app.find_exact_text(&len_str).expect("Length cell");
    assert!(
        (len_hdr.right() - len_cell.right()).abs() <= 2.0,
        "Length header ({}) and cell ({}) must share right edge",
        len_hdr.right(),
        len_cell.right()
    );

    app.click_exact_text("Summarize");
    app.step();
    let after_summarize = app
        .app
        .session()
        .unwrap()
        .annotations()
        .measure_results
        .rows
        .len();
    assert!(after_summarize > initial_rows);

    let first_row = app
        .find_text_containing("Active Line")
        .expect("first results row")
        .1
        .center();
    app.click_pos(first_row);
    app.step();
    app.click_exact_text("Delete row");
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .len(),
        after_summarize - 1
    );

    app.click_exact_text("Clear");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .is_empty()
    );

    app.key_tap(Key::M, Modifiers::NONE);
    wait_for_measure(&mut app);
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .len(),
        1
    );
}

#[test]
fn plot_window_time_series_tab_auto_measures_pinned_line_and_deduplicates_summary() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1400, 900);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    let (dims, sp) = {
        let s = app.app.session().unwrap();
        (
            s.manifest().dimensions_xyz,
            s.manifest().effective_spacing_micrometers(),
        )
    };
    let line = RoiShape::Line {
        p0: [
            f64::from(dims[0]) * sp[0] * 0.1,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        p1: [
            f64::from(dims[0]) * sp[0] * 0.9,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        thickness_voxels: 1,
    };
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            None,
            Some(ActiveRoi {
                shape: line,
                timepoint: Some(0),
                linked_saved_id: None,
            }),
        );
    app.step();

    app.key_tap(Key::K, Modifiers::NONE);
    wait_for_live_profile(&mut app);
    assert!(app.find_exact_text("Plot Profile").is_some());

    app.click_exact_text("Time Series");
    wait_for_measure(&mut app);
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .len(),
        4,
        "switching to Time Series with empty Results auto-measures all 4 frames even when ROI is pinned to t=0"
    );
    assert!(
        app.find_exact_text("No data").is_none(),
        "Time Series plot must render auto-measured frames instead of No data"
    );

    app.key_tap(Key::M, Modifiers::NONE);
    wait_for_measure(&mut app);
    app.click_exact_text("Summarize");
    app.step();
    let ts = app
        .app
        .session()
        .unwrap()
        .build_time_series_plot(m4d_viewer::PlotMetric::Mean)
        .expect("time series plot");
    assert_eq!(
        ts.series[0].xs.len(),
        4,
        "time series must deduplicate repeated t=0 rows and exclude Summary rows"
    );
}

#[test]
fn oriented_roi_manager_align_slice_and_reset_rotation() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1400, 900);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    let (dims, sp) = {
        let s = app.app.session().unwrap();
        (
            s.manifest().dimensions_xyz,
            s.manifest().effective_spacing_micrometers(),
        )
    };
    let q = m4d_annotations::canonical_quat(
        glam::DQuat::from_rotation_x(std::f64::consts::FRAC_PI_6).to_array(),
    );
    let shape = RoiShape::Box {
        center: [
            f64::from(dims[0]) * sp[0] * 0.5,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        half_extents: [
            f64::from(dims[0]) * sp[0] * 0.2,
            f64::from(dims[1]) * sp[1] * 0.2,
            0.0,
        ],
        rotation: q,
    };
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            None,
            Some(ActiveRoi {
                shape,
                timepoint: None,
                linked_saved_id: None,
            }),
        );
    app.click_exact_text("Analyze");
    app.step();
    app.click_exact_text("ROI Manager");
    app.step();

    assert!(app.find_exact_text("Center").is_some());
    assert!(app.find_exact_text("Size").is_some());
    assert!(app.find_exact_text("Rot").is_some());
    assert!(app.find_exact_text("0°").is_some());
    assert!(app.find_exact_text("Align slice").is_some());

    app.click_exact_text("Align slice");
    app.step();
    let aligned_n = app.app.session().unwrap().state().slices.rotation() * glam::DVec3::Z;
    assert!(
        aligned_n.dot(shape.local_axes()[2]).abs() > 0.999,
        "Align slice must align 2D slice rotation to oriented ROI plane"
    );

    app.click_exact_text("0°");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .unwrap()
            .shape
            .is_identity_rotation(),
        "0° button must reset ROI rotation to identity"
    );
    assert!(app.find_exact_text("Align slice").is_none());
}

#[test]
fn seg_label_time_series_preserves_gap_for_missing_timepoint() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1400, 900);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    {
        let s = app.app.session_mut().unwrap();
        let dims = s.manifest().dimensions_xyz;
        let seg = s.create_seg_channel("Cells").unwrap();
        s.annotations_mut().select_seg_channel(seg.id);
        let center = [
            f64::from(dims[0] / 2),
            f64::from(dims[1] / 2),
            f64::from(dims[2] / 2),
        ];
        for t in [0u32, 2, 3] {
            s.annotations_mut()
                .begin_seg_stroke_3d_sphere(t, center, false)
                .unwrap();
            s.annotations_mut().finish_seg_stroke(false).unwrap();
        }
        assert!(s.start_measure_seg_labels(false, true));
    }
    wait_for_measure(&mut app);

    for metric in [m4d_viewer::PlotMetric::Mean, m4d_viewer::PlotMetric::Volume] {
        let ts = app
            .app
            .session()
            .unwrap()
            .build_time_series_plot(metric)
            .expect("time series plot");
        assert_eq!(ts.timepoints, vec![0, 1, 2, 3]);
        assert_eq!(ts.series[0].xs.len(), 4);
        let ys = &ts.series[0].ys;
        assert!(ys[0].is_finite(), "t=0 should be finite for {metric:?}");
        assert!(ys[1].is_nan(), "t=1 gap should be NaN for {metric:?}");
        assert!(ys[2].is_finite(), "t=2 should be finite for {metric:?}");
        assert!(ys[3].is_finite(), "t=3 should be finite for {metric:?}");
        let (_, export_rows) = ts.to_export_table();
        assert_eq!(export_rows.len(), 4);
        assert_eq!(export_rows[1][1], "");
    }

    app.click_exact_text("Analyze");
    app.step();
    app.click_exact_text("Results");
    app.step();
    app.click_exact_text("Plot over T");
    app.step();
    assert!(app.find_exact_text("Time Series").is_some());
    assert!(app.find_exact_text("No data").is_none());
}
