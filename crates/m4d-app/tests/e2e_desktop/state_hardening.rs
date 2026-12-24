use crate::common::{E2eApp, shared_fixtures, shared_gpu};
use egui::{Key, Modifiers, Pos2};
use glam::DVec3;
use m4d_viewer::{LayoutMode, PanelKind, PlaybackPhase, ViewerCommand};
use std::fs::File;
use std::io::BufReader;
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn repaint_motion_settle_vr_redraw_chrome_drag_release_and_interactive_screenshot() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);
    app.settle(10);

    let v3_c = app.panel_center(PanelKind::Volume3D);
    let (w_idle, h_idle, _) = app.read_panel_rgba8(PanelKind::Volume3D);

    app.step_events(vec![egui::Event::PointerMoved(v3_c)], Modifiers::NONE);
    app.clock = std::time::Instant::now();
    app.step_events(
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 4.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .effective_3d_motion_scale(app.clock)
            < 0.99
    );
    let wait_during = app
        .app
        .next_repaint_wait(app.clock)
        .expect("3D wheel motion must schedule a settle wait");
    app.clock += wait_during + Duration::from_millis(20);
    let wait_due = app.app.next_repaint_wait(app.clock);
    assert!(
        wait_due.is_some_and(|w| w <= Duration::from_millis(2)),
        "expired motion settle must request immediate repaint, got {wait_due:?}"
    );
    app.step();
    assert!(
        (app.app
            .session()
            .unwrap()
            .effective_3d_motion_scale(app.clock)
            - 1.0)
            .abs()
            < 1e-4
    );
    let (w_settled, h_settled, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert_eq!((w_settled, h_settled), (w_idle, h_idle));

    let enter_vr_pos = app
        .find_exact_text("Enter VR")
        .expect("Enter VR button")
        .center();
    app.step_events(
        vec![
            egui::Event::PointerMoved(enter_vr_pos),
            egui::Event::PointerButton {
                pos: enter_vr_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: enter_vr_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(app.app.is_vr_active());
    assert!(
        app.app.needs_repaint(),
        "Enter VR must preserve needs_repaint so the VR pairing screen paints immediately"
    );
    app.step();
    assert!(app.find_exact_text("Return to desktop").is_some());
    let lossless_pos = app.find_exact_text("Lossless").unwrap().center();
    app.step_events(
        vec![
            egui::Event::PointerMoved(lossless_pos),
            egui::Event::PointerButton {
                pos: lossless_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: lossless_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(app.app.needs_repaint());
    app.step();

    let ret_pos = app.find_exact_text("Return to desktop").unwrap().center();
    app.step_events(
        vec![
            egui::Event::PointerMoved(ret_pos),
            egui::Event::PointerButton {
                pos: ret_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: ret_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(!app.app.is_vr_active());
    assert!(app.app.needs_repaint());
    app.settle(3);

    let drag_start = Pos2::new(v3_c.x - 20.0, v3_c.y);
    let drag_mid = Pos2::new(v3_c.x + 10.0, v3_c.y + 10.0);
    let sections_btn = app
        .find_exact_text("Sections")
        .expect("Sections floating chrome")
        .center();
    app.step_events(
        vec![
            egui::Event::PointerMoved(drag_start),
            egui::Event::PointerButton {
                pos: drag_start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step_events(vec![egui::Event::PointerMoved(drag_mid)], Modifiers::NONE);
    assert!(app.app.session().unwrap().state().is_interacting);

    let (w_drag, h_drag, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(w_drag < w_idle && h_drag < h_idle);
    let png_path = dir.path().join("interactive_3d.png");
    app.app
        .export_active_panel_png(shared_gpu(), &png_path)
        .unwrap();
    let decoder = png::Decoder::new(BufReader::new(File::open(&png_path).unwrap()));
    let reader = decoder.read_info().unwrap();
    assert_eq!(
        (reader.info().width, reader.info().height),
        (w_drag, h_drag)
    );

    app.step_events(
        vec![
            egui::Event::PointerMoved(sections_btn),
            egui::Event::PointerButton {
                pos: sections_btn,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    assert!(
        !app.app.session().unwrap().state().is_interacting,
        "releasing orbit drag over floating chrome must clear is_interacting"
    );

    let tr_ch = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .create_track_channel("DragT")
        .unwrap();
    let tid = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(tr_ch.id, Some("Obj"), None)
        .unwrap()
        .id;
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .set_point(tid, 0, [1.0, 2.0, 3.0])
        .unwrap();
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .drag_track_override = Some((tid, 0, DVec3::new(11.0, 22.0, 33.0)));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(1));
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .drag_track_override
            .is_none()
    );
    let pts = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .points_for_track(tid)
        .unwrap();
    assert_eq!(pts.len(), 1);
    assert_eq!(pts[0].t, 0);
    assert!((pts[0].x - 11.0).abs() < 1e-6);
    assert!((pts[0].y - 22.0).abs() < 1e-6);
    assert!((pts[0].z - 33.0).abs() < 1e-6);
}

#[test]
fn playback_guards_demand_reprepare_and_slice_camera_sync() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);
    app.settle(8);
    assert_eq!(app.app.session().unwrap().state().timepoint_count, 1);

    app.key_tap(Key::Space, Modifiers::NONE);
    assert!(!app.app.session().unwrap().playback().is_playing());
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Stopped
    );

    let now = app.clock;
    app.app.session_mut().unwrap().playback_mut().play(0, now);
    app.step();
    assert!(!app.app.session().unwrap().playback().is_playing());
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Stopped
    );

    app.app.close_package();
    app.step();
    app.open_package(&fx.series_4d_4);
    app.settle(8);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 0,
            visible: false,
        });
    app.step();
    app.key_tap(Key::Space, Modifiers::NONE);
    assert!(!app.app.session().unwrap().playback().is_playing());

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 0,
            visible: true,
        });
    app.step();
    app.key_tap(Key::Space, Modifiers::NONE);
    let mut advanced = false;
    for _ in 0..40 {
        app.clock += Duration::from_millis(20);
        app.step();
        if app.app.session().unwrap().playback().phase() == PlaybackPhase::Advancing {
            advanced = true;
            break;
        }
    }
    assert!(advanced);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::ScrollSliceDepth {
            kind: PanelKind::Xy,
            delta_voxels: 2.0,
        });
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Advancing
    );
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::Orbit3D {
            dx_px: 12.0,
            dy_px: 6.0,
            viewport: [256, 256],
        });
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Advancing
    );
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetResolutionScale(0.75));
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Advancing
    );
    app.step();
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Advancing
    );
    let cur_budgets = app.app.session().unwrap().state().budgets;
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetBudgets {
            ram_bytes: cur_budgets.ram_bytes,
            vram_bytes: cur_budgets
                .vram_bytes
                .saturating_sub(64 * 1024 * 1024)
                .max(128 * 1024 * 1024),
        });
    assert_eq!(
        app.app.session().unwrap().playback().phase(),
        PlaybackPhase::Preparing
    );
    let mut recovered_budget = false;
    for _ in 0..40 {
        app.clock += Duration::from_millis(20);
        app.step();
        if app.app.session().unwrap().playback().phase() == PlaybackPhase::Advancing {
            recovered_budget = true;
            break;
        }
    }
    assert!(recovered_budget);
    app.key_tap(Key::Space, Modifiers::NONE);
    assert!(!app.app.session().unwrap().playback().is_playing());

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetShowSlicePlanes3D(false));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetShowAxes(false));
    app.settle(5);
    assert!(!app.app.session().unwrap().state().dirty_panels[PanelKind::Volume3D.index()]);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::PanSlice {
            kind: PanelKind::Xy,
            dx_px: 20.0,
            dy_px: 10.0,
            viewport: [256, 256],
        });
    assert!(app.app.session().unwrap().state().dirty_panels[PanelKind::Volume3D.index()]);
    app.settle(3);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::ZoomSlice {
            kind: PanelKind::Xy,
            factor: 0.7,
            anchor_px: Some([30.0, 30.0]),
            viewport: [256, 256],
        });
    assert!(app.app.session().unwrap().state().dirty_panels[PanelKind::Volume3D.index()]);
    app.settle(3);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::ScrollSliceDepth {
            kind: PanelKind::Xy,
            delta_voxels: 3.0,
        });
    assert!(app.app.session().unwrap().state().dirty_panels[PanelKind::Volume3D.index()]);
    app.settle(3);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActivePanel(PanelKind::Volume3D));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::Xy));
    assert_eq!(
        app.app.session().unwrap().state().active_panel,
        PanelKind::Xy
    );
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActivePanel(PanelKind::Volume3D));
    assert_eq!(
        app.app.session().unwrap().state().active_panel,
        PanelKind::Xy
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::PairPanelWith3D(PanelKind::Xy));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::Xz));
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::ToggleMaximizePanel(PanelKind::Xz));
    {
        let st = app.app.session().unwrap().state();
        assert_eq!(st.layout, LayoutMode::Xy3D);
        assert!(
            st.layout.shows(st.active_panel),
            "ToggleMaximizePanel restore must keep active_panel visible, got {:?}",
            st.active_panel
        );
    }

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    for cmd in [
        ViewerCommand::CenterSlicesOn(DVec3::new(-100.0, 99999.0, 4.0)),
        ViewerCommand::SetSliceCursor(DVec3::new(10.0, 12.0, 14.0)),
        ViewerCommand::ResetSlices,
    ] {
        app.app.session_mut().unwrap().dispatch(cmd);
        let st = app.app.session().unwrap().state();
        assert_eq!(st.camera.target_world, st.slices.cursor_world);
    }

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(0));
    app.settle(8);
    assert_eq!(app.app.session().unwrap().displayed_timepoint(), 0);
    let cursor = app.app.session().unwrap().state().slices.cursor_world;
    let tr_ch = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .create_track_channel("DispSync")
        .unwrap();
    let tid = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(tr_ch.id, Some("T0Only"), None)
        .unwrap()
        .id;
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .set_point(tid, 0, [cursor.x, cursor.y, cursor.z])
        .unwrap();
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .active_track_id = None;
    app.step();

    let xy_c = app.panel_center(PanelKind::Xy);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetTimepoint(1));
    assert_eq!(app.app.session().unwrap().state().timepoint, 1);
    assert_eq!(app.app.session().unwrap().displayed_timepoint(), 0);
    app.step_events(
        vec![
            egui::Event::PointerMoved(xy_c),
            egui::Event::PointerButton {
                pos: xy_c,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: xy_c,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    assert_eq!(
        app.app.session().unwrap().annotations().hovered_track_id,
        Some(tid)
    );
    assert_eq!(
        app.app.session().unwrap().annotations().active_track_id,
        Some(tid)
    );
}
