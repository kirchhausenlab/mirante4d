use crate::common::{E2eApp, shared_fixtures};
use egui::{Key, Modifiers, Pos2};
use m4d_viewer::{ActiveTool, LayoutMode, PanelKind, PlaybackPhase, TrackToolKind, ViewerCommand};
use std::time::Duration;

#[test]
fn tracks_ui_placement_3d_hover_without_intensity_drag_edit_and_erase() {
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
    let pts0 = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap();
    assert_eq!(pts0.len(), 1);
    let orig_pos = [pts0[0].x, pts0[0].y, pts0[0].z];

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 0,
            visible: false,
        });
    app.settle(5);

    let (_, _, vol_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    let sphere_lit = vol_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 60 || p[1] > 60 || p[2] > 60)
        .count();
    assert!(sphere_lit > 10);

    app.move_pointer(app.panel_center(PanelKind::Volume3D));
    app.step();
    assert_eq!(
        app.app.session().unwrap().annotations().hovered_track_id,
        Some(tid)
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Edit,
        )));
    app.right_drag(
        &[xy_c, Pos2::new(xy_c.x + 35.0, xy_c.y - 20.0)],
        Modifiers::NONE,
    );
    app.settle(5);
    let pts1 = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(ch_id)
        .unwrap();
    let moved = ((pts1[0].x - orig_pos[0]).powi(2) + (pts1[0].y - orig_pos[1]).powi(2)).sqrt();
    assert!(moved > 1.0);

    let tid_b = {
        let ann = app.app.session_mut().unwrap().annotations_mut();
        let tr_b = ann
            .tracks_mut()
            .unwrap()
            .create_track(ch_id, Some("TrackB"), None)
            .unwrap();
        ann.active_track_id = Some(tr_b.id);
        tr_b.id
    };
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Place,
        )));
    app.step();
    let b_pos = Pos2::new(xy_c.x - 55.0, xy_c.y + 45.0);
    app.right_click_pos(b_pos);
    app.settle(5);
    let b_orig = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_track(tid_b)
        .unwrap()[0];
    let a_before = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_track(tid)
        .unwrap()[0];
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .active_track_id = Some(tid);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Edit,
        )));
    app.step();
    let b_dest = Pos2::new(b_pos.x - 25.0, b_pos.y + 15.0);
    app.right_drag(&[b_pos, b_dest], Modifiers::NONE);
    app.settle(5);
    assert_eq!(
        app.app.session().unwrap().annotations().active_track_id,
        Some(tid_b),
        "Right-dragging directly on unlocked TrackB in Track(Edit) must auto-select TrackB"
    );
    let b_after = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_track(tid_b)
        .unwrap()[0];
    let a_after = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_track(tid)
        .unwrap()[0];
    assert!((b_after.x - b_orig.x).hypot(b_after.y - b_orig.y) > 0.5);
    assert!(
        (a_after.x - a_before.x).abs() < 1e-6 && (a_after.y - a_before.y).abs() < 1e-6,
        "auto-selecting TrackB in Track(Edit) must leave TrackA untouched"
    );

    {
        let ann = app.app.session_mut().unwrap().annotations_mut();
        let mut rec_b = ann.track_record(tid_b).unwrap();
        rec_b.locked = true;
        ann.tracks_mut()
            .unwrap()
            .update_track_metadata(&rec_b)
            .unwrap();
        ann.active_track_id = Some(tid);
    }
    app.step();
    app.right_drag(
        &[b_dest, Pos2::new(b_dest.x - 20.0, b_dest.y)],
        Modifiers::NONE,
    );
    app.settle(5);
    let a_after_locked = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_track(tid)
        .unwrap()[0];
    assert!(
        (a_after_locked.x - a_before.x).abs() < 1e-6
            && (a_after_locked.y - a_before.y).abs() < 1e-6,
        "Right-dragging a locked TrackB must not teleport active TrackA"
    );
    {
        let ann = app.app.session_mut().unwrap().annotations_mut();
        let mut rec_b = ann.track_record(tid_b).unwrap();
        rec_b.locked = false;
        ann.tracks_mut()
            .unwrap()
            .update_track_metadata(&rec_b)
            .unwrap();
        ann.tracks_mut().unwrap().delete_track(tid_b).unwrap();
        ann.active_track_id = Some(tid);
    }
    app.step();

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
            TrackToolKind::Erase,
        )));
    app.right_click_pos(xy_c);
    app.settle(5);
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .tracks()
            .unwrap()
            .points_for_channel(ch_id)
            .unwrap()
            .is_empty()
    );

    let dir = tempfile::tempdir().unwrap();
    let csv_path = dir.path().join("bridge_tracks.csv");
    {
        let ann = app.app.session_mut().unwrap().annotations_mut();
        let seg_ch = ann.create_seg_channel("SegForTracks").unwrap();
        ann.select_seg_channel(seg_ch.id);
        ann.brush_3d = true;
        ann.brush_radius = 4.0;
        ann.begin_seg_stroke(
            PanelKind::Xy,
            0,
            [32.0, 32.0, 16.0],
            false,
            glam::DQuat::IDENTITY,
            None,
        )
        .unwrap();
        ann.finish_seg_stroke(false).unwrap();
        let converted = ann
            .convert_seg_to_tracks(seg_ch.id, "Converted", None)
            .unwrap();
        assert_eq!(converted, 1);
        let exported = ann.export_tracks_csv(&csv_path).unwrap();
        assert_eq!(exported, 1);
        let imported = ann.import_tracks_csv(&csv_path, "Reimported").unwrap();
        assert_eq!(imported, 1);
    }
}

#[test]
fn playback_forward_reverse_wrap_layout_switch_hidden_stop_keyboard_and_lod_refinement() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetChannelWindow {
            ch: 0,
            low: 0.0,
            high: 255.0,
        });
        let now = app.clock;
        s.playback_mut().set_fps(10.0, 0, now);
    }
    app.settle(5);

    let (w, h, px_t0) = app.read_panel_rgba8(PanelKind::Xy);
    let c_idx = ((h / 2) * w + (w / 2)) as usize * 4;
    let lum_t0 = px_t0[c_idx];

    app.click_exact_text("Settings");
    app.step();
    app.click_exact_text("Quality");
    app.step();
    app.click_exact_text("Channel");
    app.step();

    app.click_accessible("Play");
    assert!(app.app.session().unwrap().playback().is_playing());
    for _ in 0..30 {
        if app.app.session().unwrap().playback().phase() == PlaybackPhase::Advancing {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
        app.step();
    }
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Advancing
    );

    let mut seen = vec![app.app.session().unwrap().state().timepoint];
    for _ in 0..5 {
        let next = app.clock + Duration::from_millis(110);
        app.step_at(next, Vec::new(), Modifiers::NONE, Vec::new());
        let t = app.app.session().unwrap().state().timepoint;
        if *seen.last().unwrap() != t {
            seen.push(t);
        }
    }
    assert_eq!(seen, vec![0, 1, 2, 3, 0, 1]);

    app.click_exact_text("Reverse");
    for _ in 0..20 {
        if app.app.session().unwrap().playback().phase() == PlaybackPhase::Advancing {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
        app.step();
    }
    let before_rev = app.app.session().unwrap().state().timepoint;
    let next = app.clock + Duration::from_millis(110);
    app.step_at(next, Vec::new(), Modifiers::NONE, Vec::new());
    assert_eq!(
        app.app.session().unwrap().state().timepoint,
        (before_rev + 3) % 4
    );

    for layout in [LayoutMode::Xy, LayoutMode::Volume3D] {
        app.app
            .session_mut()
            .unwrap()
            .dispatch(ViewerCommand::SetLayout(layout));
        app.step();
    }
    assert!(app.app.session().unwrap().playback().is_playing());

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 0,
            visible: false,
        });
    app.step();
    assert!(!app.app.session().unwrap().playback().is_playing());

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 0,
            visible: true,
        });
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(3));
    app.settle(8);
    let (_, _, px_t3) = app.read_panel_rgba8(PanelKind::Xy);
    assert!(px_t3[c_idx] > lum_t0 + 40);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(0));
    app.step();
    app.key_tap(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(app.app.session().unwrap().state().timepoint, 1);
    app.key_tap(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(app.app.session().unwrap().state().timepoint, 0);
    app.key_tap(Key::Space, Modifiers::NONE);
    assert!(app.app.session().unwrap().playback().is_playing());
    app.key_tap(Key::Space, Modifiers::NONE);
    assert!(!app.app.session().unwrap().playback().is_playing());

    app.app.close_package();
    app.step();
    app.open_package(&fx.multi_2lod);
    let xy_c = app.panel_center(PanelKind::Xy);
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    for _ in 0..8 {
        app.wheel(xy_c, 6.0, ctrl);
    }
    app.settle(15);
    assert!(app.find_exact_text("Slices").is_some());
    assert!(app.find_exact_text("L0").is_some());
    let (_, _, xy_zoomed) = app.read_panel_rgba8(PanelKind::Xy);
    let lit = xy_zoomed
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 30 || p[1] > 30 || p[2] > 30)
        .count();
    assert!(lit > 500);
}

#[test]
fn playback_top_bar_zero_shift_live_spacebar_cue_and_loading_stability() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = m4d_testkit::packages::build_4d_2lod_multibrick_pkg(dir.path());

    for (win_w, win_h) in [(1280u32, 800u32), (1600u32, 900u32)] {
        let mut app = E2eApp::new(win_w, win_h);
        app.open_package(&pkg);
        app.settle(30);

        let mouse_idle = app.find_exact_text("Mouse").expect("Mouse heading");
        let rev_idle = app.find_exact_text("Reverse").expect("Reverse button");
        let slices_idle = app.find_exact_text("Slices").expect("Slices heading");
        let row1_3d = |a: &E2eApp| -> egui::Rect {
            let hits: Vec<egui::Rect> = a
                .last_texts
                .iter()
                .filter(|(t, r)| t == "3D" && (r.center().y - slices_idle.center().y).abs() < 16.0)
                .map(|(_, r)| *r)
                .collect();
            assert_eq!(hits.len(), 1, "expected only LOD 3D heading in Row 1");
            hits[0]
        };
        let vol3d_idle = row1_3d(&app);

        let assert_stable = |app: &E2eApp, ctx: &str| {
            let joined = app.all_text_joined();
            assert!(
                !joined.contains("Preparing") && !joined.contains("Delayed"),
                "{ctx} ({win_w}x{win_h}): Preparing/Delayed text must never appear in readouts bar"
            );
            let m = app.find_exact_text("Mouse").expect("Mouse");
            let d = app.find_exact_text("Reverse").expect("Reverse button");
            let s = app.find_exact_text("Slices").expect("Slices");
            let v = row1_3d(app);
            assert!(
                (m.left() - mouse_idle.left()).abs() < 0.5,
                "{ctx} ({win_w}x{win_h}): Mouse shifted {} -> {}",
                mouse_idle.left(),
                m.left()
            );
            assert!(
                (d.left() - rev_idle.left()).abs() < 0.5
                    && (d.width() - rev_idle.width()).abs() < 0.5,
                "{ctx} ({win_w}x{win_h}): Reverse button shifted {:?} -> {:?}",
                rev_idle,
                d
            );
            assert!(
                (s.left() - slices_idle.left()).abs() < 0.5,
                "{ctx} ({win_w}x{win_h}): Slices shifted {} -> {}",
                slices_idle.left(),
                s.left()
            );
            assert!(
                (v.left() - vol3d_idle.left()).abs() < 0.5,
                "{ctx} ({win_w}x{win_h}): LOD 3D shifted {} -> {}",
                vol3d_idle.left(),
                v.left()
            );
        };

        app.click_exact_text("Reverse");
        app.step();
        assert_stable(&app, "after toggling Reverse ON");
        app.click_exact_text("Reverse");
        app.step();
        assert_stable(&app, "after toggling Reverse OFF");

        app.step_events(
            vec![egui::Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        assert!(
            app.find_accessible("Stop").is_some() && app.find_accessible("Play").is_none(),
            "Spacebar play must update Play->Stop on the exact same frame with zero lag"
        );
        assert_stable(&app, "immediate Spacebar Preparing");

        let mut saw_loading = false;
        let mut saw_advancing = false;
        for _ in 0..80 {
            app.step();
            if app.find_text_containing("Loading ").is_some() {
                saw_loading = true;
                assert_stable(&app, "during Loading X/Y");
            }
            if app.app.session().unwrap().playback().phase() == PlaybackPhase::Advancing {
                saw_advancing = true;
                assert_stable(&app, "while Advancing");
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(saw_advancing);

        app.step_events(
            vec![egui::Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        assert!(
            app.find_accessible("Play").is_some() && app.find_accessible("Stop").is_none(),
            "Spacebar stop must update Stop->Play on the exact same frame with zero lag"
        );
        assert_stable(&app, "immediate Spacebar Stopped");

        app.app.close_package();
        app.step();
        app.app.open_package(app.gpu, &pkg).unwrap();
        for _ in 0..30 {
            app.step();
            if app.find_text_containing("Loading ").is_some() {
                saw_loading = true;
                assert_stable(&app, "fresh open Loading X/Y");
                break;
            }
        }
        assert!(
            saw_loading,
            "test must observe Loading X/Y badge at {win_w}x{win_h}"
        );
    }
}
