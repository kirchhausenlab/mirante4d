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
fn linked_slices_wheel_zoom_pan_rotate_roll_no_recenter_and_reset_view() {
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

    app.wheel_xy(xy_c, egui::vec2(1.0, 0.0), shift);
    let z3 = app.app.session().unwrap().state().slices.cursor_world.z;
    assert!(
        ((z3 - z2) - 5.0).abs() < 1e-4,
        "Shift+Wheel remapped to horizontal delta.x must still step fast slice depth"
    );

    let hh0 = app.app.session().unwrap().state().slices.half_height_xy;
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    app.wheel(xy_c, 4.0, ctrl);
    assert!(app.app.session().unwrap().state().slices.half_height_xy < hh0);
    assert!((app.app.session().unwrap().state().slices.cursor_world.z - z3).abs() < 1e-4);

    let cur0 = app.app.session().unwrap().state().slices.cursor_world;
    app.drag(
        &[xy_c, Pos2::new(xy_c.x + 50.0, xy_c.y + 30.0)],
        Modifiers::NONE,
    );
    let cur1 = app.app.session().unwrap().state().slices.cursor_world;
    assert!((cur1.x - cur0.x).abs() > 0.5 && (cur1.y - cur0.y).abs() > 0.5);

    let (_, v_before, _) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xy);
    app.drag(&[xy_c, Pos2::new(xy_c.x + 40.0, xy_c.y)], shift);
    let (_, v_after, n_after) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xy);
    assert!(
        (v_after - v_before).length() < 1e-6 && n_after.dot(DVec3::Z) < 0.99,
        "Shift+Left horizontal drag on XY must yaw cleanly around XY vertical without roll"
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .slices
            .rotation()
            .angle_between(glam::DQuat::IDENTITY)
            < 1e-6
    );

    app.move_pointer(xy_c);
    let (u_roll0, v_roll0, n_roll0) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xy);
    app.hold_key_for(Key::Z, 6, Duration::from_millis(50));
    let (u_roll1, _, n_roll1) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xy);
    let roll_normal = u_roll0.angle_between(u_roll1);
    assert!(
        (n_roll1 - n_roll0).length() < 1e-6 && roll_normal > 0.1 && u_roll1.dot(v_roll0) > 0.1,
        "Z key on XY must roll in-plane around XY normal"
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    app.move_pointer(xy_c);
    app.hold_key_with_mods(Key::Z, shift, 6, Duration::from_millis(50));
    let (u_roll_shift, _, _) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xy);
    let roll_shift = u_roll0.angle_between(u_roll_shift);
    assert!(
        (roll_shift - roll_normal).abs() < 0.05,
        "Shift+Z must keep normal roll speed: normal={roll_normal} shift={roll_shift}"
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    let before_cur = app.app.session().unwrap().state().slices.cursor_world;
    let before_cam = app.app.session().unwrap().state().camera.target_world;
    app.right_click_pos(Pos2::new(xy_c.x + 40.0, xy_c.y - 30.0));
    assert_eq!(
        app.app.session().unwrap().state().slices.cursor_world,
        before_cur,
        "bare right-click in Hand mode must no longer recenter slices"
    );
    assert_eq!(
        app.app.session().unwrap().state().camera.target_world,
        before_cam,
        "bare right-click in Hand mode must no longer recenter camera"
    );
}

#[test]
fn keyboard_wasdqe_pan_orbit_scroll_depth_zoom_axis_snaps_and_interactive_motion_scale() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };

    let v3_c = app.panel_center(PanelKind::Volume3D);
    app.move_pointer(v3_c);

    let t0 = app.app.session().unwrap().state().camera.target_world;
    app.hold_key_for(Key::W, 4, Duration::from_millis(50));
    let t1 = app.app.session().unwrap().state().camera.target_world;
    let dz_norm = t1.z - t0.z;
    assert!(dz_norm > 0.1);

    app.hold_key_with_mods(Key::W, shift, 4, Duration::from_millis(50));
    let t1_fast = app.app.session().unwrap().state().camera.target_world;
    let dz_fast = t1_fast.z - t1.z;
    assert!(
        dz_fast > dz_norm * 2.5,
        "Shift+W must move significantly faster than W: norm={dz_norm} fast={dz_fast}"
    );

    app.hold_key_for(Key::E, 6, Duration::from_millis(50));
    let t2 = app.app.session().unwrap().state().camera.target_world;
    assert!(t2.y > t1_fast.y + 0.2);

    let (r_before_z, d_before_z, f_before_z) = app.app.session().unwrap().state().camera.axes();
    app.hold_key_for(Key::Z, 6, Duration::from_millis(50));
    let (r_after_z, _, f_after_z) = app.app.session().unwrap().state().camera.axes();
    assert!(
        (f_after_z - f_before_z).length() < 1e-6
            && r_after_z.dot(d_before_z) > 0.1
            && r_before_z.angle_between(r_after_z) > 0.1,
        "Z key in 3D must roll around camera forward"
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    app.move_pointer(v3_c);
    app.drag(&[v3_c, Pos2::new(v3_c.x, v3_c.y - 60.0)], shift);
    let (_, _, pitched_fwd) = app.app.session().unwrap().state().camera.axes();
    assert!(pitched_fwd.y.abs() > 0.2);
    let t_pitch0 = app.app.session().unwrap().state().camera.target_world;
    app.hold_key_for(Key::W, 4, Duration::from_millis(50));
    let t_pitch1 = app.app.session().unwrap().state().camera.target_world;
    assert!(
        ((t_pitch1 - t_pitch0).normalize() - pitched_fwd).length() < 1e-5,
        "3D W movement must follow pitched camera forward, not world-horizontal yaw"
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    let pan_t0 = app.app.session().unwrap().state().camera.target_world;
    let pan_o0 = app.app.session().unwrap().state().camera.orientation();
    app.drag(
        &[v3_c, Pos2::new(v3_c.x + 50.0, v3_c.y + 30.0)],
        Modifiers::NONE,
    );
    let pan_t1 = app.app.session().unwrap().state().camera.target_world;
    assert!(
        (pan_t1.x - pan_t0.x).abs() > 0.5 && (pan_t1.y - pan_t0.y).abs() > 0.5,
        "bare Left-drag in 3D must pan along screen plane"
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .camera
            .orientation()
            .angle_between(pan_o0)
            < 1e-6,
        "bare Left-drag pan in 3D must not rotate camera"
    );

    app.step_at(
        std::time::Instant::now().max(app.clock) + Duration::from_millis(200),
        Vec::new(),
        Modifiers::NONE,
        Vec::new(),
    );
    let (w_idle, h_idle, _) = app.read_panel_rgba8(PanelKind::Volume3D);
    let orient0 = app.app.session().unwrap().state().camera.orientation();
    let drag_mid = Pos2::new(v3_c.x + 40.0, v3_c.y - 12.0);
    let drag_end = Pos2::new(v3_c.x + 60.0, v3_c.y - 20.0);
    app.step_events(vec![egui::Event::PointerMoved(v3_c)], shift);
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: v3_c,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: shift,
        }],
        shift,
    );
    app.step_events(vec![egui::Event::PointerMoved(drag_mid)], shift);
    app.step_events(vec![egui::Event::PointerMoved(drag_end)], shift);
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .camera
            .orientation()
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
            modifiers: shift,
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

    app.click_exact_text("Reset View");
    app.settle(5);
    let d0 = app.app.session().unwrap().state().camera.distance;
    let sc_t0 = app.app.session().unwrap().state().camera.target_world;
    app.wheel(v3_c, 1.0, Modifiers::NONE);
    let sc_t1 = app.app.session().unwrap().state().camera.target_world;
    assert!(
        (app.app.session().unwrap().state().camera.distance - d0).abs() < 1e-6,
        "plain 3D wheel must move depth, not zoom"
    );
    let step_normal = sc_t1.z - sc_t0.z;
    assert!(step_normal > 0.1, "plain 3D wheel must step along +forward");

    app.wheel(v3_c, 1.0, shift);
    let sc_t2 = app.app.session().unwrap().state().camera.target_world;
    let step_fast = sc_t2.z - sc_t1.z;
    assert!(
        step_fast > step_normal * 4.0,
        "Shift+Wheel in 3D must step ~5x faster: norm={step_normal} fast={step_fast}"
    );

    app.wheel_xy(v3_c, egui::vec2(-1.0, 0.0), shift);
    let sc_t3 = app.app.session().unwrap().state().camera.target_world;
    assert!(
        sc_t3.z < sc_t2.z - step_normal * 4.0,
        "Shift+Wheel horizontal fallback in 3D must step fast backward"
    );

    app.wheel(v3_c, 4.0, ctrl);
    assert!(
        app.app.session().unwrap().state().camera.distance < d0,
        "Ctrl+Wheel in 3D must zoom in"
    );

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
fn zero_roll_turntable_drag_lifecycle_and_cross_panel_2d_rotation() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };

    let v3_c = app.panel_center(PanelKind::Volume3D);
    let mut v3_pts = vec![v3_c];
    for step in 1..=16 {
        let a = f32::from(step as u16) * (std::f32::consts::TAU / 16.0);
        v3_pts.push(Pos2::new(
            v3_c.x + 35.0 * a.cos(),
            v3_c.y - 30.0 + 25.0 * a.sin(),
        ));
    }
    app.drag(&v3_pts, shift);
    let (r3, _, _) = app.app.session().unwrap().state().camera.axes();
    assert!(
        r3.dot(DVec3::Y).abs() < 1e-6,
        "3D Shift+Left circular drag must accumulate zero roll: dot={}",
        r3.dot(DVec3::Y)
    );
    assert!(!app.app.session().unwrap().state().has_rotation_drag_latch());

    app.click_exact_text("Reset View");
    app.settle(5);
    let inv_pts: Vec<Pos2> = (0..=14)
        .map(|i| Pos2::new(v3_c.x, v3_c.y - (i as f32) * 18.0))
        .collect();
    app.drag(&inv_pts, shift);
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .camera
            .axes()
            .1
            .dot(DVec3::Y)
            < -0.2,
        "3D drag must pitch smoothly past 90° without clamping"
    );
    assert!(!app.app.session().unwrap().state().has_rotation_drag_latch());
    let (r_inv0, _, f_inv0) = app.app.session().unwrap().state().camera.axes();
    app.drag(&[v3_c, Pos2::new(v3_c.x + 35.0, v3_c.y)], shift);
    let (r_inv1, _, f_inv1) = app.app.session().unwrap().state().camera.axes();
    assert!(
        (f_inv1 - f_inv0).dot(r_inv0) > 0.05 && r_inv1.dot(DVec3::Y).abs() < 1e-6,
        "new 3D horizontal drag while inverted must move front rightward with zero roll"
    );

    for (panel, expected_v) in [
        (PanelKind::Xy, DVec3::Y),
        (PanelKind::Xz, DVec3::Z),
        (PanelKind::Yz, DVec3::Y),
    ] {
        app.click_exact_text("Reset View");
        app.settle(5);
        let c = app.panel_center(panel);
        let mut pts = vec![c];
        for step in 1..=14 {
            let a = f32::from(step as u16) * (std::f32::consts::TAU / 14.0);
            pts.push(Pos2::new(c.x + 30.0 * a.cos(), c.y - 25.0 + 22.0 * a.sin()));
        }
        app.drag(&pts, shift);
        let (u, _, _) = app.app.session().unwrap().state().slices.axes_for(panel);
        assert!(
            u.dot(expected_v).abs() < 1e-6,
            "2D {panel:?} circular Shift+Left drag must keep zero roll around own vertical: dot={}",
            u.dot(expected_v)
        );
        assert!(!app.app.session().unwrap().state().has_rotation_drag_latch());
    }

    app.click_exact_text("Reset View");
    app.settle(5);
    let xy_c = app.panel_center(PanelKind::Xy);
    let xz_c = app.panel_center(PanelKind::Xz);
    app.drag(&[xy_c, Pos2::new(xy_c.x + 160.0, xy_c.y)], shift);
    let (u_xz0, v_xz0, n_xz0) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xz);
    app.drag(&[xz_c, Pos2::new(xz_c.x + 35.0, xz_c.y)], shift);
    let (u_xz1, _, n_xz1) = app
        .app
        .session()
        .unwrap()
        .state()
        .slices
        .axes_for(PanelKind::Xz);
    assert!(
        (n_xz1 - n_xz0).dot(u_xz0) > 0.05 && u_xz1.dot(v_xz0).abs() < 1e-6,
        "XY yaw followed by XZ drag must move XZ rightward without swapped axes or roll"
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    app.step_events(vec![egui::Event::PointerMoved(xy_c)], shift);
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: xy_c,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: shift,
        }],
        shift,
    );
    app.step_events(
        vec![egui::Event::PointerMoved(Pos2::new(xy_c.x + 20.0, xy_c.y))],
        shift,
    );
    assert!(app.app.session().unwrap().state().has_rotation_drag_latch());
    app.step_events(
        vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: shift,
        }],
        shift,
    );
    assert!(
        !app.app.session().unwrap().state().has_rotation_drag_latch(),
        "Esc aborting a 2D Shift+Left drag must clear yaw_sign_latch"
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: Pos2::new(xy_c.x + 20.0, xy_c.y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: shift,
        }],
        Modifiers::NONE,
    );

    app.step_events(vec![egui::Event::PointerMoved(xy_c)], shift);
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: xy_c,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: shift,
        }],
        shift,
    );
    app.step_events(
        vec![egui::Event::PointerMoved(Pos2::new(xy_c.x + 20.0, xy_c.y))],
        shift,
    );
    assert!(app.app.session().unwrap().state().has_rotation_drag_latch());
    assert!(!app.app.session().unwrap().state().is_interacting);
    app.step_events(vec![egui::Event::WindowFocused(false)], shift);
    assert!(
        !app.app.session().unwrap().state().has_rotation_drag_latch(),
        "window blur during a 2D Shift+Left drag must clear yaw_sign_latch even when is_interacting is false"
    );
    app.step_events(
        vec![
            egui::Event::WindowFocused(true),
            egui::Event::PointerButton {
                pos: Pos2::new(xy_c.x + 20.0, xy_c.y),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );

    app.click_exact_text("Reset View");
    app.settle(5);
    app.step_events(vec![egui::Event::PointerMoved(v3_c)], shift);
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: v3_c,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: shift,
        }],
        shift,
    );
    for i in 1..=14 {
        app.step_events(
            vec![egui::Event::PointerMoved(Pos2::new(
                v3_c.x + 8.0,
                v3_c.y - (i as f32) * 18.0,
            ))],
            shift,
        );
    }
    assert!(app.app.session().unwrap().state().has_rotation_drag_latch());
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .camera
            .axes()
            .1
            .dot(DVec3::Y)
            < -0.2
    );
    let end_p = Pos2::new(v3_c.x + 8.0, v3_c.y - 14.0 * 18.0);
    app.step_events(
        vec![
            egui::Event::PointerButton {
                pos: end_p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: shift,
            },
            egui::Event::PointerButton {
                pos: v3_c,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: shift,
            },
            egui::Event::PointerMoved(Pos2::new(v3_c.x + 12.0, v3_c.y)),
        ],
        shift,
    );
    let (r_sf0, _, f_sf0) = app.app.session().unwrap().state().camera.axes();
    app.step_events(
        vec![egui::Event::PointerMoved(Pos2::new(v3_c.x + 36.0, v3_c.y))],
        shift,
    );
    let (_, _, f_sf1) = app.app.session().unwrap().state().camera.axes();
    assert!(
        (f_sf1 - f_sf0).dot(r_sf0) > 0.02,
        "single-frame release+re-press must clear stale yaw_sign_latch so inverted drag moves front rightward"
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: Pos2::new(v3_c.x + 36.0, v3_c.y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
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
