use crate::common::{E2eApp, shared_fixtures};
use egui::{Event, Key, Modifiers, Pos2};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_viewer::{FillSeedRequest, LayoutMode, PanelKind, PlaybackPhase, ViewerCommand};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use uuid::Uuid;

fn build_1t_u8_pkg(root: &std::path::Path) -> PathBuf {
    let dest = root.join("retry_e2e.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "RetryE2E".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [128, 64, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [128, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut payload = vec![180u8; BRICK_PAYLOAD_VOXELS];
    payload[0] = 240;
    for bx in 0..2u32 {
        writer
            .write_brick_u8(
                BrickKey {
                    t: 0,
                    c: 0,
                    lod: 0,
                    bx,
                    by: 0,
                    bz: 0,
                },
                &payload,
            )
            .unwrap();
    }
    let hist = vec![1u64; IntensityType::U8.histogram_bins()];
    writer.finish(&[hist], true).unwrap()
}

#[test]
fn mailbox_pacing_no_spin_during_playback_fill_and_import() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    {
        let now = app.clock;
        let s = app.app.session_mut().unwrap();
        s.playback_mut().set_fps(2.0, 0, now);
        s.playback_mut().play(0, now);
    }
    let mut advancing = false;
    for _ in 0..60 {
        app.step();
        let s = app.app.session().unwrap();
        if s.playback().phase() == PlaybackPhase::Advancing && !app.app.has_pending_residency_work()
        {
            advancing = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(advancing);
    assert!(!app.app.needs_repaint());
    let wait = app.app.next_repaint_wait(app.clock).unwrap();
    assert!(
        wait > Duration::from_millis(100),
        "warm playback must sleep until deadline, got {wait:?}"
    );
    app.app.session_mut().unwrap().playback_mut().pause();
    app.step();

    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("src");
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();
    let tif = m4d_testkit::sources::write_synthetic_tiff_stack(&src_dir, "big.tif", 256, 256, 64);

    let fill_pkg = build_1t_u8_pkg(dir.path());
    app.app.close_package();
    app.step();
    app.open_package(&fill_pkg);
    app.settle(60);
    {
        let s = app.app.session_mut().unwrap();
        let seg_ch = s.annotations_mut().create_seg_channel("FillPace").unwrap();
        s.dispatch(ViewerCommand::SetSelection(
            m4d_viewer::ChannelSelection::Segmentation(seg_ch.id),
        ));
    }
    app.settle(40);
    {
        let s = app.app.session_mut().unwrap();
        let reader = s.reader().clone();
        assert!(s.annotations_mut().start_fill_at(
            reader,
            &FillSeedRequest {
                source_channel: 0,
                t: 0,
                voxel: [2, 2, 2],
                iso_range: None,
                seed_ray_voxel: None,
                displayed_scale: 1.0,
            },
        ));
    }
    assert_eq!(
        app.app.next_repaint_wait(app.clock),
        Some(Duration::from_millis(33))
    );
    let mut saw_running_paced = true;
    let mut saw_finished_repaint = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.step();
        let running = app
            .app
            .session()
            .unwrap()
            .annotations()
            .is_seg_job_running();
        if running {
            if !app.app.needs_repaint() {
                assert_eq!(
                    app.app.next_repaint_wait(app.clock),
                    Some(Duration::from_millis(33))
                );
                saw_running_paced = true;
            }
        } else {
            saw_finished_repaint = app.app.needs_repaint();
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(saw_running_paced);
    assert!(saw_finished_repaint);

    app.app.close_package();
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
    let mut saw_import_paced = false;
    let import_deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < import_deadline {
        app.step();
        if app.app.active_tab_is_preprocessing() {
            if !app.app.needs_repaint() {
                assert_eq!(
                    app.app.next_repaint_wait(app.clock),
                    Some(Duration::from_millis(33))
                );
                saw_import_paced = true;
            }
        } else {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(saw_import_paced);
}

#[test]
fn hidpi_viewports_scale_physically_with_logical_picking_and_interactive_3d_downscale() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.set_pixels_per_point(2.0);
    app.open_package(&fx.series_4d_4);
    app.settle(20);

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let v3_rect = app.panel_rect(PanelKind::Volume3D);
    let (xy_w, xy_h, _) = app.read_panel_rgba8(PanelKind::Xy);
    let (v3_w, v3_h, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        (xy_w as f32 - xy_rect.width() * 2.0).abs() <= 3.0
            && (xy_h as f32 - xy_rect.height() * 2.0).abs() <= 3.0,
        "XY target must scale to 2x HiDPI: got {xy_w}x{xy_h} for {}x{} pt",
        xy_rect.width(),
        xy_rect.height()
    );
    assert!(
        (v3_w as f32 - v3_rect.width() * 2.0).abs() <= 3.0
            && (v3_h as f32 - v3_rect.height() * 2.0).abs() <= 3.0,
        "Volume3D settled target must scale to 2x HiDPI: got {v3_w}x{v3_h} for {}x{} pt",
        v3_rect.width(),
        v3_rect.height()
    );

    let v3_c = v3_rect.center();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    app.step_events(
        vec![
            Event::PointerMoved(v3_c),
            Event::PointerButton {
                pos: v3_c,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: shift,
            },
        ],
        shift,
    );
    app.step_events(
        vec![Event::PointerMoved(Pos2::new(v3_c.x + 20.0, v3_c.y + 10.0))],
        shift,
    );
    let (iw, ih, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        (iw as f32 - v3_rect.width() * 0.75).abs() <= 4.0
            && (ih as f32 - v3_rect.height() * 0.75).abs() <= 4.0,
        "HiDPI interactive 3D must downscale to ~0.75x logical pts: got {iw}x{ih} for {}x{} pt",
        v3_rect.width(),
        v3_rect.height()
    );
    app.step_events(
        vec![Event::PointerButton {
            pos: Pos2::new(v3_c.x + 20.0, v3_c.y + 10.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: shift,
        }],
        Modifiers::NONE,
    );
    app.settle(10);
    let (sw, sh, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert_eq!((sw, sh), (v3_w, v3_h));

    let dims = app.app.session().unwrap().manifest().dimensions_xyz;
    let xy_c = xy_rect.center();
    app.move_pointer(xy_c);
    let hover = app.app.session().unwrap().state().hover.clone().unwrap();
    assert!(hover.hit);
    let mid_x = f64::from(dims[0]) * 0.5;
    let mid_y = f64::from(dims[1]) * 0.5;
    assert!(
        (hover.voxel_pos.x - mid_x).abs() <= 2.0 && (hover.voxel_pos.y - mid_y).abs() <= 2.0,
        "logical hover on 2x HiDPI XY center must pick volume center, got {:?} vs ({mid_x}, {mid_y})",
        hover.voxel_pos
    );

    let cursor = app.app.session().unwrap().state().slices.cursor_world;
    let tid = {
        let s = app.app.session_mut().unwrap();
        let ch = s.annotations_mut().create_track_channel("HiDpiTr").unwrap();
        let rec = s
            .annotations_mut()
            .tracks_mut()
            .unwrap()
            .create_track(ch.id, Some("H1"), None)
            .unwrap();
        s.annotations_mut()
            .tracks_mut()
            .unwrap()
            .set_point(rec.id, 0, [cursor.x, cursor.y, cursor.z])
            .unwrap();
        s.annotations_mut().active_track_id = None;
        rec.id
    };
    app.step();
    app.click_pos(xy_c);
    assert_eq!(
        app.app.session().unwrap().annotations().active_track_id,
        Some(tid)
    );

    app.set_pixels_per_point(0.8);
    app.settle(10);
    let v3_zoom_rect = app.panel_rect(PanelKind::Volume3D);
    let v3_zc = v3_zoom_rect.center();
    app.step_events(
        vec![
            Event::PointerMoved(v3_zc),
            Event::PointerButton {
                pos: v3_zc,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step_events(
        vec![Event::PointerMoved(Pos2::new(
            v3_zc.x + 15.0,
            v3_zc.y + 10.0,
        ))],
        Modifiers::NONE,
    );
    let (zw, zh, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        (zw as f32 - v3_zoom_rect.width() * 0.75).abs() <= 4.0
            && (zh as f32 - v3_zoom_rect.height() * 0.75).abs() <= 4.0,
        "ppp=0.8 interactive 3D must target ~0.75x logical pts (not 0.60x): got {zw}x{zh} for {}x{} pt",
        v3_zoom_rect.width(),
        v3_zoom_rect.height()
    );
    app.step_events(
        vec![Event::PointerButton {
            pos: Pos2::new(v3_zc.x + 15.0, v3_zc.y + 10.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
}

#[test]
fn tracks_undo_reconciles_pulse_corrupt_shard_retry_ui_and_import_error_toast() {
    let dir = tempdir().unwrap();
    let pkg = build_1t_u8_pkg(dir.path());
    let shard_path = pkg.join("shards").join("s000000.bin");
    let orig_bytes = std::fs::read(&shard_path).unwrap();

    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg);
    app.settle(10);

    let tid = {
        let s = app.app.session_mut().unwrap();
        let ch = s.annotations_mut().create_track_channel("UndoUi").unwrap();
        s.dispatch(ViewerCommand::SetSelection(
            m4d_viewer::ChannelSelection::Tracks(ch.id),
        ));
        let rec = s
            .annotations_mut()
            .tracks_mut()
            .unwrap()
            .create_track(ch.id, Some("U1"), None)
            .unwrap();
        s.annotations_mut()
            .tracks_mut()
            .unwrap()
            .set_point(rec.id, 0, [8.0, 8.0, 8.0])
            .unwrap();
        s.annotations_mut().active_track_id = Some(rec.id);
        rec.id
    };
    app.settle(5);
    assert!(app.app.next_repaint_wait(app.clock).is_some());

    let drag_anchor = Pos2::new(20.0, 20.0);
    app.step_events(
        vec![
            Event::PointerMoved(drag_anchor),
            Event::PointerButton {
                pos: drag_anchor,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .drag_track_override = Some((tid, 0, glam::DVec3::new(10.0, 10.0, 10.0)));
    app.key_tap(
        Key::Z,
        Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        },
    );
    assert_eq!(
        app.app.session().unwrap().annotations().active_track_id,
        Some(tid)
    );
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .drag_track_override = None;
    app.step_events(
        vec![Event::PointerButton {
            pos: drag_anchor,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );

    app.key_tap(
        Key::Z,
        Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        },
    );
    app.key_tap(
        Key::Z,
        Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        },
    );
    assert_eq!(
        app.app.session().unwrap().annotations().active_track_id,
        None
    );
    assert_eq!(app.app.next_repaint_wait(app.clock), None);

    app.app.close_package();
    let mut corrupt = orig_bytes.clone();
    for b in corrupt.iter_mut() {
        *b ^= 0xFF;
    }
    std::fs::write(&shard_path, &corrupt).unwrap();
    app.open_package(&pkg);
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
        s.dispatch(ViewerCommand::SetShowBoundingBox(false));
        s.dispatch(ViewerCommand::SetShowAxes(false));
        s.dispatch(ViewerCommand::SetShowSlicePlanes3D(false));
    }
    app.settle(20);
    assert!(
        app.find_text_containing("2 failed bricks").is_some(),
        "readouts bar must display plural failed brick count, got: {}",
        app.all_text_joined()
    );
    assert!(app.find_exact_text("Retry").is_some());
    let (_, _, bad_rgba) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        !bad_rgba
            .chunks_exact(4)
            .any(|p| p[0] > 20 || p[1] > 20 || p[2] > 20)
    );

    app.click_exact_text("Retry");
    app.settle(20);
    assert!(app.find_text_containing("2 failed bricks").is_some());

    std::fs::write(&shard_path, &orig_bytes).unwrap();
    app.click_exact_text("Retry");
    app.settle(20);
    assert!(app.find_text_containing("failed brick").is_none());
    let (_, _, good_rgba) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        good_rgba
            .chunks_exact(4)
            .any(|p| p[0] > 20 || p[1] > 20 || p[2] > 20)
    );

    app.app.close_package();
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.app.set_status_error("Import test toast".to_string());
    app.step();
    app.step();
    assert!(
        app.all_text_joined().contains("Import test toast"),
        "status_error toast must render in Import Wizard, got: {}",
        app.all_text_joined()
    );
}
