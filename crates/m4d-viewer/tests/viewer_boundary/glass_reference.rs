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
    assert!((session.state().slices.rotation().dot(DQuat::IDENTITY).abs() - 1.0).abs() < 1e-12);

    session.dispatch(ViewerCommand::SetProjectionOrtho(true));
    session.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    assert_eq!(session.state().reference_mode, ReferenceMode::Glass);
    assert!(session.state().camera.orthographic);

    let q_glass = gr.to_rotation_quat();
    assert!((session.state().slices.rotation().dot(q_glass).abs() - 1.0).abs() < 1e-12);
    let cam_fwd = (session.state().camera.orientation() * DVec3::NEG_Z).normalize();
    let glass_z = (q_glass * DVec3::Z).normalize();
    assert!((cam_fwd - glass_z).length() < 1e-12);

    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 20.0,
        dy_px: 10.0,
        viewport: [400, 400],
    });
    let tilted_rot = session.state().slices.rotation();
    session.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    assert_eq!(session.state().slices.rotation(), tilted_rot);

    session.dispatch(ViewerCommand::ResetSlices);
    assert!((session.state().slices.rotation().dot(q_glass).abs() - 1.0).abs() < 1e-12);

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

        let glass_y = (q_glass * DVec3::Y).normalize();
        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 15.0,
            dy_px: 0.0,
            viewport: [400, 400],
        });
        let (r_after_yaw, _, f_after_yaw) = session.state().camera.axes();
        assert!(
            (f_after_yaw - f0).length() < 1e-9,
            "horizontal turntable yaw at {snap:?} pole must stay on glass vertical axis"
        );
        assert!(
            r_after_yaw.dot(glass_y).abs() < 1e-12 && r_after_yaw.angle_between(r0) > 0.05,
            "horizontal turntable yaw at {snap:?} pole must spin cleanly with zero roll"
        );

        for dy_diag in [20.0, -20.0] {
            session.dispatch(ViewerCommand::Snap3DAxis(snap));
            let (r_diag0, _, f_diag0) = session.state().camera.axes();
            session.dispatch(ViewerCommand::Orbit3D {
                dx_px: 20.0,
                dy_px: dy_diag,
                viewport: [400, 400],
            });
            let (r_diag1, _, f_diag1) = session.state().camera.axes();
            assert!(
                r_diag1.dot(glass_y).abs() < 1e-12,
                "diagonal departure from {snap:?} (dy={dy_diag}) must keep zero roll"
            );
            assert!(
                (f_diag1 - f_diag0).dot(r_diag0) > 0.01,
                "diagonal departure from {snap:?} (dy={dy_diag}) must move front rightward"
            );
        }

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
    assert!((session.state().slices.rotation().dot(q_glass).abs() - 1.0).abs() < 1e-12);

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
    assert!((session.state().slices.rotation().dot(q_upd).abs() - 1.0).abs() < 1e-12);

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
    assert!((resumed.state().slices.rotation().dot(DQuat::IDENTITY).abs() - 1.0).abs() < 1e-12);

    resumed.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    assert_eq!(resumed.state().reference_mode, ReferenceMode::Stage);
}

#[test]
fn turntable_zero_roll_unclamped_pitch_cross_panel_and_glass_sync() {
    let dir = tempdir().unwrap();
    let gr = GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 27.5,
        flip_z: true,
    };
    let pkg = build_pkg_with_glass(dir.path(), Some(gr));
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 128 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let vp = [400, 400];

    for mode in [ReferenceMode::Stage, ReferenceMode::Glass] {
        session.dispatch(ViewerCommand::SetReferenceMode(mode));
        let ref_rot = session.state().active_reference_rotation();
        let ref_y = (ref_rot * DVec3::Y).normalize();

        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 0.0,
            dy_px: -100.0,
            viewport: vp,
        });
        for step in 0..24 {
            let theta = f64::from(step) * (std::f64::consts::TAU / 24.0);
            session.dispatch(ViewerCommand::Orbit3D {
                dx_px: 22.0 * theta.cos(),
                dy_px: 18.0 * theta.sin(),
                viewport: vp,
            });
            let (r, _, _) = session.state().camera.axes();
            assert!(
                r.dot(ref_y).abs() < 1e-12,
                "3D circular drag step {step} in {mode:?} accumulated roll: dot={}",
                r.dot(ref_y)
            );
        }
        session.dispatch(ViewerCommand::EndNavigationDrag);

        session.dispatch(ViewerCommand::ResetCamera);
        let mut prev_q = session.state().camera.orientation();
        let mut prev_spin_sign: Option<f64> = None;
        for step in 0..26 {
            session.dispatch(ViewerCommand::Orbit3D {
                dx_px: 8.0,
                dy_px: -10.0,
                viewport: vp,
            });
            let cur_q = session.state().camera.orientation();
            let (r, d, f) = session.state().camera.axes();
            assert!(
                r.dot(ref_y).abs() < 1e-12,
                "3D continuous diagonal drag step {step} in {mode:?} rolled"
            );
            let dq = (cur_q * prev_q.inverse()).normalize();
            let (axis, angle) = dq.to_axis_angle();
            let omega_n = axis.dot(f) * angle;
            if d.dot(ref_y).abs() < 0.35 && omega_n.abs() > 1e-4 {
                if let Some(prev_s) = prev_spin_sign {
                    assert!(
                        prev_s * omega_n > 0.0,
                        "3D continuous diagonal drag reversed spin across ±90° at step {step}"
                    );
                }
                prev_spin_sign = Some(omega_n);
            }
            prev_q = cur_q;
        }
        assert!(session.state().camera.axes().1.dot(ref_y) < -0.2);
        assert!(session.state().has_rotation_drag_latch());

        session.dispatch(ViewerCommand::EndNavigationDrag);
        assert!(!session.state().has_rotation_drag_latch());
        let (r_inv0, _, f_inv0) = session.state().camera.axes();
        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 18.0,
            dy_px: 0.0,
            viewport: vp,
        });
        let (r_inv1, _, f_inv1) = session.state().camera.axes();
        assert!(
            (f_inv1 - f_inv0).dot(r_inv0) > 0.02,
            "new 3D drag while inverted in {mode:?} must move front rightward"
        );
        assert!(r_inv1.dot(ref_y).abs() < 1e-12);
        session.dispatch(ViewerCommand::EndNavigationDrag);

        session.dispatch(ViewerCommand::ResetCamera);
        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 0.0,
            dy_px: -60.0,
            viewport: vp,
        });
        let q_pre_roll = session.state().camera.orientation();
        session.dispatch(ViewerCommand::Roll3D(0.7));
        session.dispatch(ViewerCommand::Roll3D(-0.7));
        assert!(
            (session.state().camera.orientation().dot(q_pre_roll).abs() - 1.0).abs() < 1e-12,
            "3D Z/C roll undo must be exact"
        );

        session.dispatch(ViewerCommand::ResetCamera);
        session.dispatch(ViewerCommand::Roll3D(std::f64::consts::FRAC_PI_2));
        let (r_rolled, d_rolled, f_rolled) = session.state().camera.axes();
        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 25.0,
            dy_px: 0.0,
            viewport: vp,
        });
        let (_, d_after_x, f_after_x) = session.state().camera.axes();
        assert!(
            (f_after_x - f_rolled).dot(r_rolled) > 0.1
                && (f_after_x - f_rolled).dot(d_rolled).abs() < 1e-9,
            "3D horizontal drag after 90° roll must stay screen-aligned"
        );
        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: 0.0,
            dy_px: 25.0,
            viewport: vp,
        });
        let (r_after_y, _, f_after_y) = session.state().camera.axes();
        assert!(
            (f_after_y - f_after_x).dot(d_after_x) > 0.1 && r_after_y.dot(d_rolled).abs() < 1e-12,
            "3D vertical drag after 90° roll must stay screen-aligned with zero roll"
        );
        session.dispatch(ViewerCommand::EndNavigationDrag);

        for (panel, local_v) in [
            (PanelKind::Xy, DVec3::Y),
            (PanelKind::Xz, DVec3::Z),
            (PanelKind::Yz, DVec3::Y),
        ] {
            session.dispatch(ViewerCommand::ResetSlices);
            let panel_v = (ref_rot * local_v).normalize();
            session.dispatch(ViewerCommand::RotateSlice {
                kind: panel,
                dx_px: 0.0,
                dy_px: -90.0,
                viewport: vp,
            });
            for step in 0..20 {
                let theta = f64::from(step) * (std::f64::consts::TAU / 20.0);
                session.dispatch(ViewerCommand::RotateSlice {
                    kind: panel,
                    dx_px: 20.0 * theta.cos(),
                    dy_px: 16.0 * theta.sin(),
                    viewport: vp,
                });
                let (u, _, _) = session.state().slices.axes_for(panel);
                assert!(
                    u.dot(panel_v).abs() < 1e-12,
                    "2D {panel:?} circular drag step {step} in {mode:?} accumulated roll: dot={}",
                    u.dot(panel_v)
                );
            }
            session.dispatch(ViewerCommand::EndNavigationDrag);

            session.dispatch(ViewerCommand::ResetSlices);
            for _ in 0..10 {
                session.dispatch(ViewerCommand::RotateSlice {
                    kind: panel,
                    dx_px: 0.0,
                    dy_px: -27.0,
                    viewport: vp,
                });
            }
            assert!(session.state().slices.axes_for(panel).1.dot(panel_v) < -0.2);
            session.dispatch(ViewerCommand::EndNavigationDrag);
            let (u_i0, v_i0, n_i0) = session.state().slices.axes_for(panel);
            session.dispatch(ViewerCommand::RotateSlice {
                kind: panel,
                dx_px: 18.0,
                dy_px: 0.0,
                viewport: vp,
            });
            let (u_i1, _, n_i1) = session.state().slices.axes_for(panel);
            assert!(
                (n_i1 - n_i0).dot(u_i0) > 0.02 && u_i1.dot(panel_v).abs() < 1e-12,
                "inverted 2D {panel:?} dx>0 must move front rightward with zero roll"
            );
            session.dispatch(ViewerCommand::RotateSlice {
                kind: panel,
                dx_px: 0.0,
                dy_px: 18.0,
                viewport: vp,
            });
            let (_, _, n_i2) = session.state().slices.axes_for(panel);
            assert!(
                (n_i2 - n_i1).dot(v_i0) > 0.02,
                "inverted 2D {panel:?} dy>0 must move front downward"
            );
            session.dispatch(ViewerCommand::EndNavigationDrag);
        }
    }

    session.dispatch(ViewerCommand::ResetViewAll);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 200.0,
        dy_px: 0.0,
        viewport: vp,
    });
    session.dispatch(ViewerCommand::EndNavigationDrag);
    let (u_xz0, v_xz0, n_xz0) = session.state().slices.axes_for(PanelKind::Xz);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xz,
        dx_px: 25.0,
        dy_px: 0.0,
        viewport: vp,
    });
    let (u_xz1, _, n_xz1) = session.state().slices.axes_for(PanelKind::Xz);
    assert!(
        (n_xz1 - n_xz0).dot(u_xz0) > 0.1
            && (n_xz1 - n_xz0).dot(v_xz0).abs() < 1e-9
            && u_xz1.dot(v_xz0).abs() < 1e-12,
        "Yaw XY 90° -> XZ drag must stay screen-aligned without axis swap or roll"
    );

    session.dispatch(ViewerCommand::ResetSlices);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 0.0,
        dy_px: -200.0,
        viewport: vp,
    });
    session.dispatch(ViewerCommand::EndNavigationDrag);
    let (u_xz_p0, _, n_xz_p0) = session.state().slices.axes_for(PanelKind::Xz);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xz,
        dx_px: 25.0,
        dy_px: 0.0,
        viewport: vp,
    });
    let (_, _, n_xz_p1) = session.state().slices.axes_for(PanelKind::Xz);
    assert!(
        (n_xz_p1 - n_xz_p0).dot(u_xz_p0) > 0.1,
        "Pitch XY 90° -> XZ drag must not land on a gimbal-lock pole"
    );

    session.dispatch(ViewerCommand::ResetSlices);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 0.0,
        dy_px: -266.0,
        viewport: vp,
    });
    session.dispatch(ViewerCommand::EndNavigationDrag);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xz,
        dx_px: 10.0,
        dy_px: 0.0,
        viewport: vp,
    });
    session.dispatch(ViewerCommand::EndNavigationDrag);
    let (u_xy_r0, v_xy_r0, n_xy_r0) = session.state().slices.axes_for(PanelKind::Xy);
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 25.0,
        dy_px: 0.0,
        viewport: vp,
    });
    let (_, _, n_xy_r1) = session.state().slices.axes_for(PanelKind::Xy);
    assert!(
        (n_xy_r1 - n_xy_r0).dot(u_xy_r0) > 0.1,
        "Pitch XY 120° -> XZ -> XY must not invert dx via double-cover"
    );
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xy,
        dx_px: 0.0,
        dy_px: 25.0,
        viewport: vp,
    });
    let (_, _, n_xy_r2) = session.state().slices.axes_for(PanelKind::Xy);
    assert!(
        (n_xy_r2 - n_xy_r1).dot(v_xy_r0) > 0.1,
        "Pitch XY 120° -> XZ -> XY must not invert dy via double-cover"
    );

    let oblique = DQuat::from_euler(glam::EulerRot::XYZ, 2.2, -0.8, 1.3).normalize();
    let center = session.state().slices.cursor_world;
    session.dispatch(ViewerCommand::AlignSlicesToFrame {
        center_world: center,
        rotation: oblique,
    });
    assert!((session.state().slices.rotation().dot(oblique).abs() - 1.0).abs() < 1e-12);
    for bad in [
        DQuat::from_xyzw(0.0, 0.0, 0.0, 0.0),
        DQuat::from_xyzw(f64::NAN, 0.0, 0.0, 1.0),
        DQuat::from_xyzw(1e200, 0.0, 0.0, 0.0),
    ] {
        session.dispatch(ViewerCommand::AlignSlicesToFrame {
            center_world: center,
            rotation: bad,
        });
        assert!((session.state().slices.rotation().dot(oblique).abs() - 1.0).abs() < 1e-12);
    }

    for (dx, dy) in [
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
        (f64::MAX, 0.0),
        (0.0, 0.0),
    ] {
        let cam_q0 = session.state().camera.orientation();
        let sl_q0 = session.state().slices.rotation();
        session.dispatch(ViewerCommand::Orbit3D {
            dx_px: dx,
            dy_px: dy,
            viewport: [1, 1],
        });
        session.dispatch(ViewerCommand::RotateSlice {
            kind: PanelKind::Xy,
            dx_px: dx,
            dy_px: dy,
            viewport: [1, 1],
        });
        assert_eq!(session.state().camera.orientation(), cam_q0);
        assert_eq!(session.state().slices.rotation(), sl_q0);
    }

    session.dispatch(ViewerCommand::SetReferenceMode(ReferenceMode::Glass));
    session.dispatch(ViewerCommand::Orbit3D {
        dx_px: 35.0,
        dy_px: -25.0,
        viewport: vp,
    });
    session.dispatch(ViewerCommand::Roll3D(0.4));
    session.dispatch(ViewerCommand::RotateSlice {
        kind: PanelKind::Xz,
        dx_px: 30.0,
        dy_px: -20.0,
        viewport: vp,
    });
    session.dispatch(ViewerCommand::RollSlice {
        kind: PanelKind::Xz,
        rad: -0.35,
    });
    let old_ref = session.state().active_reference_rotation();
    let cam_before_ref = session.state().camera.orientation();
    let sl_before_ref = session.state().slices.rotation();
    let new_gr = GlassReference {
        axis: ReferenceAxis::X,
        angle_deg: -18.0,
        flip_z: false,
    };
    session.dispatch(ViewerCommand::SetGlassReference(Some(new_gr)));
    let new_ref = session.state().active_reference_rotation();
    let delta = (new_ref * old_ref.inverse()).normalize();
    assert!(
        (session
            .state()
            .camera
            .orientation()
            .dot((delta * cam_before_ref).normalize())
            .abs()
            - 1.0)
            .abs()
            < 1e-12
    );
    assert!(
        (session
            .state()
            .slices
            .rotation()
            .dot((delta * sl_before_ref).normalize())
            .abs()
            - 1.0)
            .abs()
            < 1e-12
    );

    assert!(session.state().has_rotation_drag_latch());
    let cam_before_park = session.state().camera.orientation();
    let sl_before_park = session.state().slices.rotation();
    let parked = session.park();
    assert!(!parked.state.has_rotation_drag_latch());
    let resumed = ViewerSession::resume(parked, budgets)
        .map_err(|(_, e)| e)
        .unwrap();
    assert!(!resumed.state().has_rotation_drag_latch());
    assert_eq!(resumed.state().camera.orientation(), cam_before_park);
    assert_eq!(resumed.state().slices.rotation(), sl_before_park);
}
