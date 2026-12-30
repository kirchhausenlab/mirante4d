use crate::common::{E2eApp, shared_fixtures};
use egui::{Key, Modifiers, Pos2};
use glam::DVec3;
use m4d_render::{ClipBounds, RenderMode};
use m4d_viewer::{AxisSnap, LayoutMode, PanelKind, ViewerCommand};
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn all_nine_layouts_flip_resize_and_ortho_projection() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    assert_eq!(
        app.app.session().unwrap().state().layout,
        LayoutMode::FourPanelRight
    );
    assert!(app.panel_rect(PanelKind::Yz).left() >= app.panel_rect(PanelKind::Xy).right());
    assert!(app.panel_rect(PanelKind::Volume3D).left() >= app.panel_rect(PanelKind::Xz).right());

    app.click_accessible("Flip 3D panel side");
    assert_eq!(
        app.app.session().unwrap().state().layout,
        LayoutMode::FourPanelLeft
    );
    assert!(
        app.panel_rect(PanelKind::Volume3D).right() <= app.panel_rect(PanelKind::Yz).left() + 8.0
    );

    for (mode, expected) in [
        (LayoutMode::Xy, vec![PanelKind::Xy]),
        (LayoutMode::Xz, vec![PanelKind::Xz]),
        (LayoutMode::Yz, vec![PanelKind::Yz]),
        (LayoutMode::Volume3D, vec![PanelKind::Volume3D]),
        (LayoutMode::Xy3D, vec![PanelKind::Xy, PanelKind::Volume3D]),
        (LayoutMode::Xz3D, vec![PanelKind::Xz, PanelKind::Volume3D]),
        (LayoutMode::Yz3D, vec![PanelKind::Yz, PanelKind::Volume3D]),
        (
            LayoutMode::FourPanelRight,
            vec![
                PanelKind::Xy,
                PanelKind::Xz,
                PanelKind::Yz,
                PanelKind::Volume3D,
            ],
        ),
    ] {
        app.app
            .session_mut()
            .unwrap()
            .dispatch(ViewerCommand::SetLayout(mode));
        app.settle(8);
        assert_eq!(app.app.session().unwrap().state().layout, mode);
        for p in expected {
            let r = app.panel_rect(p);
            assert!(r.width() > 150.0 && r.height() > 150.0);
        }
    }

    app.click_exact_text("Render");
    app.step();
    app.click_exact_text("Perspective");
    app.step();
    app.click_exact_text("Orthographic");
    app.step();
    assert!(app.app.session().unwrap().state().camera.orthographic);

    app.resize(960, 640);
    app.settle(5);
    assert!(app.panel_rect(PanelKind::Xy).width() > 120.0);
    app.resize(1600, 960);
    app.settle(5);
    let (_, _, vol_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    let lit = vol_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 30 || px[1] > 30 || px[2] > 30)
        .count();
    assert!(lit > 500);
}

#[test]
fn linked_slices_wheel_zoom_pan_right_click_oblique_and_reset_view() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let xy_c = app.panel_center(PanelKind::Xy);
    let z0 = app.app.session().unwrap().state().slices.cursor_world.z;
    app.wheel(xy_c, 1.0, Modifiers::NONE);
    let z1 = app.app.session().unwrap().state().slices.cursor_world.z;
    assert!(((z1 - z0) - 0.5).abs() < 1e-4);

    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    app.wheel(xy_c, 1.0, shift);
    let z2 = app.app.session().unwrap().state().slices.cursor_world.z;
    assert!(((z2 - z1) - 5.0).abs() < 1e-4);

    let hh0 = app.app.session().unwrap().state().slices.half_height_xy;
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    app.wheel(xy_c, 4.0, ctrl);
    assert!(app.app.session().unwrap().state().slices.half_height_xy < hh0);
    assert!((app.app.session().unwrap().state().slices.cursor_world.z - z2).abs() < 1e-4);

    let cur0 = app.app.session().unwrap().state().slices.cursor_world;
    app.drag(
        &[xy_c, Pos2::new(xy_c.x + 50.0, xy_c.y + 30.0)],
        Modifiers::NONE,
    );
    let cur1 = app.app.session().unwrap().state().slices.cursor_world;
    assert!((cur1.x - cur0.x).abs() > 0.5 && (cur1.y - cur0.y).abs() > 0.5);

    app.drag(&[xy_c, Pos2::new(xy_c.x + 40.0, xy_c.y - 25.0)], shift);
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .slices
            .rotation
            .angle_between(glam::DQuat::IDENTITY)
            > 0.05
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .slices
            .rotation
            .angle_between(glam::DQuat::IDENTITY)
            < 1e-6
    );

    let before_cur = app.app.session().unwrap().state().slices.cursor_world;
    app.right_click_pos(Pos2::new(xy_c.x + 40.0, xy_c.y - 30.0));
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .slices
            .cursor_world
            .distance(before_cur)
            > 1.0
    );
}

#[test]
fn keyboard_wasdqe_orbit_zoom_axis_snaps_and_interactive_motion_scale() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let v3_c = app.panel_center(PanelKind::Volume3D);
    app.move_pointer(v3_c);

    let t0 = app.app.session().unwrap().state().camera.target_world;
    app.hold_key_for(Key::W, 6, Duration::from_millis(50));
    let t1 = app.app.session().unwrap().state().camera.target_world;
    assert!(t1.z > t0.z + 0.2);

    app.hold_key_for(Key::E, 6, Duration::from_millis(50));
    let t2 = app.app.session().unwrap().state().camera.target_world;
    assert!(t2.y > t1.y + 0.2);

    let ref_rot = app
        .app
        .session()
        .unwrap()
        .state()
        .active_reference_rotation();
    let angles0 = app.app.session().unwrap().state().camera.angles(ref_rot);
    app.hold_key_for(Key::Z, 6, Duration::from_millis(50));
    assert!(app.app.session().unwrap().state().camera.angles(ref_rot).2 > angles0.2 + 0.05);

    app.step_at(
        std::time::Instant::now().max(app.clock) + Duration::from_millis(200),
        Vec::new(),
        Modifiers::NONE,
        Vec::new(),
    );
    let (w_idle, h_idle, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    let orient0 = app.app.session().unwrap().state().camera.orientation;
    let drag_mid = Pos2::new(v3_c.x + 40.0, v3_c.y - 12.0);
    let drag_end = Pos2::new(v3_c.x + 60.0, v3_c.y - 20.0);
    app.step_events(vec![egui::Event::PointerMoved(v3_c)], Modifiers::NONE);
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: v3_c,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step_events(vec![egui::Event::PointerMoved(drag_mid)], Modifiers::NONE);
    app.step_events(vec![egui::Event::PointerMoved(drag_end)], Modifiers::NONE);
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .camera
            .orientation
            .angle_between(orient0)
            > 0.1
    );
    let scale_during = app
        .app
        .session()
        .unwrap()
        .effective_3d_motion_scale(app.clock);
    assert!(
        scale_during < 0.99,
        "mid-orbit drag must engage interactive 3D resolution scaling, got {scale_during}"
    );
    let (w_drag, h_drag, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        w_drag < w_idle && h_drag < h_idle,
        "mid-orbit drag must downscale rendered Volume3D target: drag={w_drag}x{h_drag} vs idle={w_idle}x{h_idle}"
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: drag_end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.settle(5);
    let scale_after = app
        .app
        .session()
        .unwrap()
        .effective_3d_motion_scale(app.clock);
    assert!(
        (scale_after - 1.0).abs() < 1e-4,
        "releasing orbit drag must settle interactive 3D resolution scaling back to 1.0, got {scale_after}"
    );
    let (w_after, h_after, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert_eq!(
        (w_after, h_after),
        (w_idle, h_idle),
        "releasing orbit drag must restore full-resolution Volume3D target"
    );

    let d0 = app.app.session().unwrap().state().camera.distance;
    app.wheel(v3_c, 4.0, Modifiers::NONE);
    assert!(app.app.session().unwrap().state().camera.distance < d0);

    for (axis, expected_fwd) in [
        (AxisSnap::PosX, DVec3::X),
        (AxisSnap::NegX, DVec3::NEG_X),
        (AxisSnap::PosY, DVec3::Y),
        (AxisSnap::NegY, DVec3::NEG_Y),
        (AxisSnap::PosZ, DVec3::Z),
        (AxisSnap::NegZ, DVec3::NEG_Z),
    ] {
        app.app
            .session_mut()
            .unwrap()
            .dispatch(ViewerCommand::Snap3DAxis(axis));
        app.step();
        let cam = app
            .app
            .session()
            .unwrap()
            .state()
            .camera
            .to_camera_view([400, 400]);
        assert!(
            cam.forward().dot(expected_fwd) > 0.99,
            "AxisSnap::{axis:?} forward {:?} did not align with {expected_fwd:?}",
            cam.forward()
        );
    }
}

#[test]
fn clipping_modes_3d_sections_and_screenshot_export() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let (_, _, unclipped) = app.read_panel_rgba8(PanelKind::Volume3D);
    let lit_full = unclipped
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 40 || px[1] > 40 || px[2] > 40)
        .count();
    assert!(lit_full > 1000);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetClipBounds(ClipBounds {
            min_norm: [0.0, 0.0, 0.0],
            max_norm: [0.25, 1.0, 1.0],
        }));
    app.settle(5);
    let (_, _, clipped) = app.read_panel_rgba8(PanelKind::Volume3D);
    let lit_quarter = clipped
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 40 || px[1] > 40 || px[2] > 40)
        .count();
    assert!(lit_quarter > 100 && lit_quarter < lit_full * 2 / 3);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::ResetClipBounds);
    app.settle(5);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 1,
            visible: false,
        });
    let mut mode_frames: Vec<Vec<u8>> = Vec::new();
    for mode in [RenderMode::Dvr, RenderMode::Iso, RenderMode::Mip] {
        app.app
            .session_mut()
            .unwrap()
            .dispatch(ViewerCommand::SetChannelMode { ch: 0, mode });
        app.settle(5);
        let (_, _, px) = app.read_panel_rgba8(PanelKind::Volume3D);
        let lit = px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 35 || p[1] > 35 || p[2] > 35)
            .count();
        assert!(
            lit > 300,
            "isolated ch0 in {mode:?} rendered too few lit pixels ({lit})"
        );
        mode_frames.push(px);
    }
    let pixel_diffs = |a: &[u8], b: &[u8]| -> usize {
        a.as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0.iter())
            .filter(|(p, q)| {
                (i16::from(p[0]) - i16::from(q[0])).abs()
                    + (i16::from(p[1]) - i16::from(q[1])).abs()
                    + (i16::from(p[2]) - i16::from(q[2])).abs()
                    > 24
            })
            .count()
    };
    assert!(pixel_diffs(&mode_frames[0], &mode_frames[1]) > 200);
    assert!(pixel_diffs(&mode_frames[1], &mode_frames[2]) > 200);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelVisible {
            ch: 1,
            visible: true,
        });
    app.settle(5);

    let (_, _, before_sec_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetShowSlicePlanes3D(true));
    app.settle(5);
    let (_, _, sec_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(sec_px[0] < 10 && sec_px[1] < 10 && sec_px[2] < 10);
    assert!(
        pixel_diffs(&before_sec_px, &sec_px) > 200,
        "enabling SetShowSlicePlanes3D must visually render 3D section planes inside Volume3D"
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::Orbit3D {
            dx_px: 55.0,
            dy_px: 40.0,
            viewport: [400, 400],
        });
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::Xy3D));
    app.settle(5);
    let (_, _, xy3d_sec_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::Xz3D));
    app.settle(5);
    let (_, _, xz3d_sec_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::Yz3D));
    app.settle(5);
    let (_, _, yz3d_sec_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    assert!(
        pixel_diffs(&xy3d_sec_px, &xz3d_sec_px) > 200,
        "XY+3D and XZ+3D with Sections enabled must overlay only their active 2D slice"
    );
    assert!(
        pixel_diffs(&xy3d_sec_px, &yz3d_sec_px) > 200,
        "XY+3D and YZ+3D with Sections enabled must overlay only their active 2D slice"
    );
    assert!(
        pixel_diffs(&xz3d_sec_px, &yz3d_sec_px) > 200,
        "XZ+3D and YZ+3D with Sections enabled must overlay only their active 2D slice"
    );
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    app.settle(5);
    assert!(app.app.panel_rect(PanelKind::Xy).is_none());
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    app.settle(5);

    let png_out = dir.path().join("shot.png");
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .save_screenshot
        .push_back(Some(png_out.clone()));
    app.click_exact_text("File");
    app.click_exact_text("Save screenshot...");
    app.step();
    assert!(png_out.exists());
    let bytes = std::fs::read(&png_out).unwrap();
    assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}
