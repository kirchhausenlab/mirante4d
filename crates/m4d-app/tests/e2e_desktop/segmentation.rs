use crate::common::{E2eApp, shared_fixtures};
use egui::{Key, Modifiers, Pos2};
use m4d_annotations::FillScope;
use m4d_render::ClipBounds;
use m4d_testkit::packages::build_4d_series_pkg;
use m4d_viewer::{ActiveTool, ChannelSelection, PanelKind, SegToolKind, ViewerCommand};
use tempfile::tempdir;

#[test]
fn segmentation_paint_single_undo_escape_cancel_redo_visibility_and_crash_recovery() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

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

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.settle(5);
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Seg(SegToolKind::PaintBrush)
    );
    {
        let ann = app.app.session_mut().unwrap().annotations_mut();
        ann.brush_3d = true;
        ann.brush_radius = 16.0;
    }
    app.step();

    let xy_c = app.panel_center(PanelKind::Xy);
    app.ctrl_right_click(xy_c);
    app.settle(5);
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .seg()
            .unwrap()
            .undo_history()
            .undo_len(),
        0,
        "Ctrl+Right-click must not paint segmentation strokes"
    );

    app.right_drag(
        &[
            Pos2::new(xy_c.x - 30.0, xy_c.y),
            xy_c,
            Pos2::new(xy_c.x + 30.0, xy_c.y),
        ],
        Modifiers::NONE,
    );
    app.settle(5);
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .seg()
            .unwrap()
            .undo_history()
            .undo_len(),
        1
    );

    let count_lit = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 70 || p[1] > 70 || p[2] > 70)
            .count()
    };
    assert!(count_lit(&app.read_panel_rgba8(PanelKind::Xy).2) > 100);
    assert!(count_lit(&app.read_panel_rgba8(PanelKind::Volume3D).2) > 40);

    app.move_pointer(xy_c);
    app.step();
    assert!(app.find_text_containing("[Label 1]").is_some());

    app.right_drag_and_escape(
        &[
            Pos2::new(xy_c.x - 40.0, xy_c.y + 40.0),
            Pos2::new(xy_c.x + 40.0, xy_c.y + 40.0),
        ],
        Modifiers::NONE,
    );
    app.settle(5);
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .seg()
            .unwrap()
            .undo_history()
            .undo_len(),
        1
    );

    app.click_accessible("Undo (Ctrl+Z)");
    app.settle(5);
    assert_eq!(count_lit(&app.read_panel_rgba8(PanelKind::Xy).2), 0);

    app.click_accessible("Redo (Ctrl+Shift+Z)");
    app.settle(5);
    assert!(count_lit(&app.read_panel_rgba8(PanelKind::Xy).2) > 100);

    let ch_id = app
        .app
        .session()
        .unwrap()
        .annotations()
        .active_seg_channel
        .unwrap();
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .set_seg_channel_style(ch_id, false, 0.55)
        .unwrap();
    app.app.session_mut().unwrap().mark_all_dirty();
    app.settle(5);
    assert_eq!(count_lit(&app.read_panel_rgba8(PanelKind::Xy).2), 0);
    drop(app);

    let crash_dir = tempdir().unwrap();
    let crash_pkg = build_4d_series_pkg(crash_dir.path(), 1);
    let crash_pkg_id = m4d_format::PackageReader::open(&crash_pkg)
        .unwrap()
        .manifest()
        .package_identifier;
    struct CrashCleanup(uuid::Uuid);
    impl Drop for CrashCleanup {
        fn drop(&mut self) {
            for rec in m4d_annotations::AnnotationSessionDir::find_recoverable(None, self.0) {
                let _ = m4d_annotations::AnnotationSessionDir::discard(&rec);
            }
        }
    }
    let _crash_guard = CrashCleanup(crash_pkg_id);
    {
        let mut crashed =
            m4d_viewer::ViewerSession::open(&crash_pkg, m4d_viewer::MemoryBudgets::auto_detect())
                .unwrap();
        let ch = crashed
            .annotations_mut()
            .create_seg_channel("CrashSeg")
            .unwrap();
        crashed.annotations_mut().select_seg_channel(ch.id);
        crashed.annotations_mut().brush_3d = true;
        crashed.annotations_mut().brush_radius = 6.0;
        crashed
            .annotations_mut()
            .begin_seg_stroke(
                PanelKind::Xy,
                0,
                [32.0, 32.0, 16.0],
                false,
                glam::DQuat::IDENTITY,
                None,
            )
            .unwrap();
        crashed.annotations_mut().finish_seg_stroke(false).unwrap();
    }

    let mut reopened = E2eApp::new(1280, 800);
    reopened.open_package(&crash_pkg);
    assert!(
        reopened.find_exact_text("Recover Latest").is_some(),
        "reopening after unclosed dirty session must show Recover Unsaved Session modal: {}",
        reopened.all_text_joined()
    );
    let rec_entry = reopened
        .app
        .session()
        .unwrap()
        .annotations()
        .recoverable_sessions()[0]
        .clone();
    let held_lock = m4d_annotations::AnnotationSessionDir::recover(&rec_entry).unwrap();
    reopened.click_exact_text("Recover Latest");
    reopened.settle(2);
    assert!(
        reopened
            .all_text_joined()
            .contains("Failed to recover session"),
        "failed recovery must surface error toast: {}",
        reopened.all_text_joined()
    );
    assert!(reopened.find_exact_text("Recover Latest").is_some());
    drop(held_lock);

    reopened.click_exact_text("Recover Latest");
    reopened.settle(5);
    assert!(
        !reopened
            .all_text_joined()
            .contains("Failed to recover session")
    );
    assert!(
        reopened
            .app
            .session()
            .unwrap()
            .annotations()
            .has_unsaved_changes(),
        "recovered unsaved session must remain marked dirty until saved"
    );
    let restored_ch = reopened.app.session().unwrap().annotations().seg_channels();
    assert!(!restored_ch.is_empty());
    let occupied = reopened
        .app
        .session()
        .unwrap()
        .annotations()
        .seg()
        .unwrap()
        .list_occupied_l0_chunks(restored_ch[0].id, 0)
        .unwrap();
    assert!(!occupied.is_empty());
    reopened.app.close_all_tabs();

    {
        let mut crashed_discard =
            m4d_viewer::ViewerSession::open(&crash_pkg, m4d_viewer::MemoryBudgets::auto_detect())
                .unwrap();
        let tracks = crashed_discard.annotations_mut().tracks_mut().unwrap();
        tracks.create_channel("DiscardMe").unwrap();
    }
    let mut discard_app = E2eApp::new(1280, 800);
    discard_app.open_package(&crash_pkg);
    assert!(discard_app.find_exact_text("Discard").is_some());
    discard_app.click_exact_text("Discard");
    discard_app.settle(3);
    assert!(discard_app.find_exact_text("Recover Latest").is_none());
    assert!(
        discard_app
            .app
            .session()
            .unwrap()
            .annotations()
            .tracks()
            .unwrap()
            .list_channels()
            .unwrap()
            .is_empty()
    );
    discard_app.app.close_all_tabs();
}

#[test]
fn segmentation_3d_disk_brush_clipping_full_footprint_and_erase_fill() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let ch_id = {
        let s = app.app.session_mut().unwrap();
        let ch = s.create_seg_channel("DiskMask").unwrap();
        s.annotations_mut().brush_3d = false;
        s.annotations_mut().brush_physical = true;
        s.annotations_mut().brush_radius = 2.5;
        ch.id
    };
    app.settle(5);

    app.right_click_pos(app.panel_center(PanelKind::Volume3D));
    app.settle(5);
    assert!(
        !app.app
            .session()
            .unwrap()
            .annotations()
            .seg()
            .unwrap()
            .list_occupied_l0_chunks(ch_id, 0)
            .unwrap()
            .is_empty()
    );

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetClipBounds(ClipBounds {
            min_norm: [0.0, 0.0, 0.0],
            max_norm: [0.5, 1.0, 1.0],
        }));
        s.annotations_mut().brush_3d = true;
        s.annotations_mut().brush_physical = false;
        s.annotations_mut().brush_radius = 14.0;
        let _ = s.annotations_mut().clear_label_at_t(1, 0);
        s.mark_all_dirty();
    }
    app.settle(5);

    let xy_c = app.panel_center(PanelKind::Xy);
    app.right_click_pos(xy_c);
    app.settle(5);
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [70, 64, 32])
            .unwrap(),
        1
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
            SegToolKind::EraseFill,
        )));
    app.app.session_mut().unwrap().annotations_mut().fill_scope = FillScope::Volume3D;
    app.right_click_pos(xy_c);
    app.settle(5);
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [70, 64, 32])
            .unwrap(),
        0
    );
}

#[test]
fn segmentation_connected_fill_pick_label_export_tiff_and_invalid_load() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let ch_id = {
        let s = app.app.session_mut().unwrap();
        let ch = s.annotations_mut().create_seg_channel("FillMask").unwrap();
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
            SegToolKind::PaintFill,
        )));
        s.annotations_mut().fill_source_channel = Some(0);
        s.annotations_mut().fill_absolute_mode = false;
        s.annotations_mut().fill_tolerance_pct = 5.0;
        s.annotations_mut().fill_scope = FillScope::SliceXy;
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            ch.id,
        )));
        ch.id
    };
    app.settle(5);

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let q0 = Pos2::new(
        xy_rect.left() + xy_rect.width() * 0.42,
        xy_rect.top() + xy_rect.height() * 0.42,
    );
    app.right_click_pos(q0);
    app.settle(30);
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [32, 32, 32])
            .unwrap(),
        1
    );
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [96, 32, 32])
            .unwrap(),
        0
    );

    {
        let s = app.app.session_mut().unwrap();
        let _ = s.annotations_mut().clear_label_at_t(1, 0);
        s.annotations_mut().fill_invert = true;
        s.annotations_mut().fill_tolerance_pct = 50.0;
        s.mark_all_dirty();
    }
    app.settle(5);
    app.right_click_pos(q0);
    app.settle(30);
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [32, 32, 32])
            .unwrap(),
        1
    );

    let lbl2 = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .allocate_label(Some("Label 2"))
        .unwrap();
    assert_eq!(lbl2.label_id, 2);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
            SegToolKind::PickLabel,
        )));
    app.step();
    app.move_pointer(q0);
    app.step();
    assert_eq!(app.app.session().unwrap().annotations().active_label_id, 2);
    app.right_click_pos(q0);
    assert_eq!(app.app.session().unwrap().annotations().active_label_id, 1);

    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("Segmentation").unwrap().center());
    app.step();
    app.click_exact_text("Export TIFF...");
    app.step();
    assert!(
        app.find_text_containing("Export segmentation TIFF")
            .is_some()
    );
    app.key_tap(Key::Escape, Modifiers::NONE);
    assert!(
        app.find_text_containing("Export segmentation TIFF")
            .is_none()
    );

    let tiff_out = dir.path().join("seg_export.tif");
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .save_file
        .push_back(Some(tiff_out.clone()));
    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("Segmentation").unwrap().center());
    app.step();
    app.click_exact_text("Export TIFF...");
    app.step();
    app.click_exact_text("Export...");
    app.settle(5);
    let mut dec = tiff::decoder::Decoder::new(std::fs::File::open(&tiff_out).unwrap()).unwrap();
    assert_eq!(dec.dimensions().unwrap(), (128, 128));

    let corrupt_db = dir.path().join("corrupt.sqlite");
    std::fs::write(&corrupt_db, b"not a valid sqlite database").unwrap();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .open_file
        .push_back(Some(corrupt_db));
    app.click_exact_text("File");
    app.move_pointer(app.find_exact_text("Segmentation").unwrap().center());
    app.step();
    app.click_exact_text("Load...");
    app.settle(5);
    assert_eq!(
        app.app.session().unwrap().annotations().active_seg_channel,
        Some(ch_id)
    );
}

#[test]
fn expand_shrink_runs_async_from_apply_and_ignores_background_clicks() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let ch_id = {
        let s = app.app.session_mut().unwrap();
        let ch = s.annotations_mut().create_seg_channel("MorphE2e").unwrap();
        s.annotations_mut().brush_3d = true;
        s.annotations_mut().brush_radius = 4.0;
        s.annotations_mut()
            .paint_at(0, [64.5, 64.5, 32.5], false, None)
            .unwrap();
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
            SegToolKind::ExpandShrink,
        )));
        s.annotations_mut().expand_shrink_voxels = 3;
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            ch.id,
        )));
        ch.id
    };
    app.settle(5);

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let corner = Pos2::new(xy_rect.left() + 12.0, xy_rect.top() + 12.0);
    app.right_click_pos(corner);
    app.settle(5);
    assert!(
        !app.app
            .session()
            .unwrap()
            .annotations()
            .is_seg_job_running()
    );
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [70, 64, 32])
            .unwrap(),
        0
    );

    app.click_exact_text("Apply");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app
        .app
        .session()
        .unwrap()
        .annotations()
        .is_seg_job_running()
        && std::time::Instant::now() < deadline
    {
        app.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.settle(3);
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(ch_id, 0, [70, 64, 32])
            .unwrap(),
        1
    );
}
