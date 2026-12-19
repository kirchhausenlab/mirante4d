use crate::common::{E2eApp, shared_fixtures};
use egui::{Key, Modifiers, Pos2};
use m4d_viewer::{LayoutMode, PanelKind, PlaybackPhase, TrackTool, ViewerCommand};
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
    app.app.session_mut().unwrap().annotations_mut().track_tool = TrackTool::Place;
    app.step();

    let xy_c = app.panel_center(PanelKind::Xy);
    app.ctrl_click(xy_c);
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

    app.app.session_mut().unwrap().annotations_mut().track_tool = TrackTool::Edit;
    app.ctrl_drag(&[xy_c, Pos2::new(xy_c.x + 35.0, xy_c.y - 20.0)]);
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

    app.app.session_mut().unwrap().annotations_mut().track_tool = TrackTool::Erase;
    app.ctrl_click(xy_c);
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

    app.click_exact_text("Forward");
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
