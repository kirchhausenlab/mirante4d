use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, ChannelInfo, FORMAT_VERSION, GlassReference, IntensityType,
    Manifest, PackageWriter, ReferenceAxis, compute_anisotropy_aware_levels, encode_brick_u8,
};
use m4d_viewer::{AxisSnap, MemoryBudgets, PanelKind, ReferenceMode, ViewerCommand, ViewerSession};
use std::path::PathBuf;
use tempfile::tempdir;
use uuid::Uuid;

fn build_pkg_with_glass(dir: &std::path::Path, glass_reference: Option<GlassReference>) -> PathBuf {
    let dest = dir.join("glass_test.m4d");
    let dims = [64, 64, 64];
    let levels = compute_anisotropy_aware_levels(dims, Some([0.104, 0.104, 0.300]));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "GlassTest".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.104, 0.104, 0.300]),
        preferred_physical_unit: Some(m4d_format::PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels,
        channels: vec![ChannelInfo {
            label: "Ch1".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        packaged_segmentations: Vec::new(),
        shard_count: 1,
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let payload = vec![80u8; 66 * 66 * 66];
    let enc = encode_brick_u8(&payload, 1).unwrap();
    writer
        .write_encoded_brick(
            m4d_format::BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &enc,
        )
        .unwrap();
    let mut hist = vec![0u64; 256];
    hist[80] = 64 * 64 * 64;
    writer.finish(&[hist], false).unwrap();
    dest
}

#[test]
fn glass_reference_mode_camera_pole_stability_live_override_and_park_resume() {
    let dir = tempdir().unwrap();
    let gr = GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 31.8,
        flip_z: false,
    };
    let pkg = build_pkg_with_glass(dir.path(), Some(gr));
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 128 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();

    assert_eq!(session.state().reference_mode, ReferenceMode::Stage);
    assert_eq!(session.state().glass_reference, Some(gr));
    assert_eq!(session.state().active_reference_rotation(), DQuat::IDENTITY);
    assert!((session.state().slices.rotation.dot(DQuat::IDENTITY).abs() - 1.0).abs() < 1e-12);

    session.dispatch(ViewerCommand::SetProjectionOrtho(true));
    session.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    assert_eq!(session.state().reference_mode, ReferenceMode::Glass);
    assert!(session.state().camera.orthographic);

    let q_glass = gr.to_rotation_quat();
    assert!((session.state().slices.rotation.dot(q_glass).abs() - 1.0).abs() < 1e-12);
    let cam_fwd = (session.state().camera.orientation * DVec3::NEG_Z).normalize();
    let glass_z = (q_glass * DVec3::Z).normalize();
    assert!((cam_fwd - glass_z).length() < 1e-12);

    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 20.0,
        dy_px: 10.0,
        viewport: [400, 400],
    });
    let tilted_rot = session.state().slices.rotation;
    session.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    assert_eq!(session.state().slices.rotation, tilted_rot);

    session.dispatch(ViewerCommand::ResetSlices);
    assert!((session.state().slices.rotation.dot(q_glass).abs() - 1.0).abs() < 1e-12);

    for (snap, expected_right, expected_down, expected_fwd) in [
        (AxisSnap::PosY, DVec3::X, DVec3::NEG_Z, DVec3::Y),
        (AxisSnap::NegY, DVec3::X, DVec3::Z, DVec3::NEG_Y),
    ] {
        session.dispatch(ViewerCommand::Snap3DAxis(snap));
        let (r0, d0, f0) = session.state().camera.axes();
        assert!((r0 - (q_glass * expected_right).normalize()).length() < 1e-9);
        assert!((d0 - (q_glass * expected_down).normalize()).length() < 1e-9);
        assert!((f0 - (q_glass * expected_fwd).normalize()).length() < 1e-9);

        let t_before = session.state().camera.target_world;
        session.dispatch(ViewerCommand::MoveCameraLocal {
            local_xyz: DVec3::X,
            dt: 0.1,
        });
        let delta_x = (session.state().camera.target_world - t_before).normalize();
        assert!(
            (delta_x - r0).length() < 1e-9,
            "WASD +X at {snap:?} must move along camera right (+X_glass)"
        );

        let t_before_w = session.state().camera.target_world;
        session.dispatch(ViewerCommand::MoveCameraLocal {
            local_xyz: DVec3::Z,
            dt: 0.1,
        });
        let delta_w = (session.state().camera.target_world - t_before_w).normalize();
        assert!(
            (delta_w - f0).length() < 1e-9,
            "WASD W at {snap:?} must move along true camera forward in Glass mode"
        );

        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 15.0,
            dy_px: 0.0,
            viewport: [400, 400],
        });
        let (_, d_after_yaw, f_after_yaw) = session.state().camera.axes();
        assert!(
            (d_after_yaw - d0).length() < 1e-9,
            "horizontal yaw from {snap:?} must preserve screen vertical without gimbal lock"
        );
        assert!(f_after_yaw.dot(f0) < 0.999);

        session.dispatch(ViewerCommand::Snap3DAxis(snap));
        let (r_pole, _, f_pole) = session.state().camera.axes();
        for _ in 0..8 {
            session.dispatch(ViewerCommand::Orbit3D {
                dx_px: 0.0,
                dy_px: -25.0,
                viewport: [400, 400],
            });
        }
        let (r_over, _, f_over) = session.state().camera.axes();
        assert!(
            (r_over - r_pole).length() < 1e-9,
            "vertical pitch over {snap:?} must preserve screen horizontal"
        );
        assert!(
            f_over.dot(f_pole) < 0.2,
            "vertical pitch must cross smoothly past ±90° with no clamp: dot={}",
            f_over.dot(f_pole)
        );
    }

    session.dispatch(ViewerCommand::ResetViewAll);
    let t_scroll0 = session.state().camera.target_world;
    session.dispatch(ViewerCommand::ScrollCameraDepth { delta_steps: 2.0 });
    let t_scroll1 = session.state().camera.target_world;
    assert!(
        ((t_scroll1 - t_scroll0).normalize() - glass_z).length() < 1e-9,
        "3D scroll depth in Glass mode must move along +Z_glass"
    );

    for panel in [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz] {
        session.dispatch(ViewerCommand::ResetSlices);
        let (_, v0, n0) = session.state().slices.axes_for(panel);
        session.dispatch(ViewerCommand::RotateSlice {
            kind: panel,
            dx_px: 40.0,
            dy_px: 0.0,
            viewport: [400, 400],
        });
        let (_, v1, n1) = session.state().slices.axes_for(panel);
        assert!(
            (v1 - v0).length() < 1e-9 && n1.dot(n0) < 0.99,
            "horizontal RotateSlice on {panel:?} in Glass mode must yaw cleanly around panel vertical"
        );

        session.dispatch(ViewerCommand::ResetSlices);
        let (u0, _, n0) = session.state().slices.axes_for(panel);
        for _ in 0..8 {
            session.dispatch(ViewerCommand::RotateSlice {
                kind: panel,
                dx_px: 0.0,
                dy_px: -30.0,
                viewport: [400, 400],
            });
        }
        let (u1, _, n1) = session.state().slices.axes_for(panel);
        assert!(
            (u1 - u0).length() < 1e-9 && n1.dot(n0) < -0.1,
            "vertical RotateSlice on {panel:?} must pitch cleanly past 90° around panel horizontal"
        );

        session.dispatch(ViewerCommand::ResetSlices);
        let (u0, v0, n0) = session.state().slices.axes_for(panel);
        let rad = 0.5;
        session.dispatch(ViewerCommand::RollSlice { kind: panel, rad });
        let (u1, v1, n1) = session.state().slices.axes_for(panel);
        assert!(
            (n1 - n0).length() < 1e-9,
            "RollSlice on {panel:?} must preserve slice normal"
        );
        let expected_u = u0 * rad.cos() + v0 * rad.sin();
        assert!(
            (u1 - expected_u).length() < 1e-9 && v1.dot(v0) > 0.8,
            "RollSlice on {panel:?} must match 3D Roll3D direction"
        );
    }

    session.dispatch(ViewerCommand::ResetViewAll);
    assert!((session.state().slices.rotation.dot(q_glass).abs() - 1.0).abs() < 1e-12);

    let custom_cursor = session.state().slices.cursor_world + DVec3::new(1.0, 0.5, 0.25);
    session.dispatch(ViewerCommand::SetSliceCursor(custom_cursor));
    let zoom_before = session.state().camera.distance;
    let updated_gr = GlassReference {
        axis: ReferenceAxis::X,
        angle_deg: -25.0,
        flip_z: true,
    };
    session.dispatch(ViewerCommand::SetGlassReference(Some(updated_gr)));
    assert_eq!(session.state().glass_reference, Some(updated_gr));
    assert!(
        session
            .state()
            .is_glass_reference_overridden(session.manifest())
    );
    assert!((session.state().slices.cursor_world - custom_cursor).length() < 1e-12);
    assert!((session.state().camera.distance - zoom_before).abs() < 1e-12);
    let q_upd = updated_gr.to_rotation_quat();
    assert!((session.state().slices.rotation.dot(q_upd).abs() - 1.0).abs() < 1e-12);

    let parked = session.park();
    let mut resumed = ViewerSession::resume(parked, budgets)
        .map_err(|(_, e)| e)
        .unwrap();
    assert_eq!(resumed.state().reference_mode, ReferenceMode::Glass);
    assert_eq!(resumed.state().glass_reference, Some(updated_gr));

    resumed.dispatch(ViewerCommand::ResetGlassReference);
    assert_eq!(resumed.state().glass_reference, Some(gr));
    assert!(
        !resumed
            .state()
            .is_glass_reference_overridden(resumed.manifest())
    );

    resumed.dispatch(ViewerCommand::SetGlassReference(None));
    assert_eq!(resumed.state().reference_mode, ReferenceMode::Stage);
    assert_eq!(resumed.state().glass_reference, None);
    assert_eq!(
        resumed.state().volume_params.axes_origin_world,
        Some(resumed.state().slices.cursor_world)
    );
    assert!((resumed.state().slices.rotation.dot(DQuat::IDENTITY).abs() - 1.0).abs() < 1e-12);

    resumed.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    assert_eq!(resumed.state().reference_mode, ReferenceMode::Stage);
}
