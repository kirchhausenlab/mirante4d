use glam::{DQuat, DVec3};
use m4d_annotations::RoiShape;
use m4d_render::SlicePlane;
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_viewer::{ActiveTool, MemoryBudgets, RoiToolKind, ViewerCommand, ViewerSession};
use m4d_vr::authoring_roi::{
    VrRoiOverlayOptions, build_vr_roi_handles_and_guides, hit_test_vr_roi_handle,
    vr_roi_handle_positions, vr_rot_ring_radius_um,
};
use m4d_vr::{
    BTN_GRIP, BTN_TRIGGER, ControllerSample, DatasetRig, GRIP_CONTACT_OFFSET_M, VrAuthoringState,
    VrAuthoringStepInput, VrSliceMode,
};
use tempfile::tempdir;

fn hand_tip(tip_room: DVec3, buttons: u16) -> ControllerSample {
    let grip_pos = tip_room - GRIP_CONTACT_OFFSET_M;
    ControllerSample {
        connected: true,
        grip_pos: [grip_pos.x as f32, grip_pos.y as f32, grip_pos.z as f32],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        aim_pos: [grip_pos.x as f32, grip_pos.y as f32, grip_pos.z as f32],
        aim_rot: [0.0, 0.0, 0.0, 1.0],
        trigger: if (buttons & BTN_TRIGGER) != 0 {
            1.0
        } else {
            0.0
        },
        grip: if (buttons & BTN_GRIP) != 0 { 1.0 } else { 0.0 },
        thumbstick: [0.0, 0.0],
        buttons,
    }
}

fn ds_to_room(rig: &DatasetRig, world_um: DVec3) -> DVec3 {
    let rel = (world_um - rig.dataset_center_um()) * rig.pose().meters_per_um;
    rig.pose().center_room + rig.pose().rotation * rel
}

#[test]
fn vr_roi_two_click_jitter_placement_seq_left_grip_and_epoch_cancel() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut rig = DatasetRig::new(session.manifest());
    let idle = [ControllerSample::default(); 2];
    rig.update(DVec3::new(0.0, 1.6, 0.0), DQuat::IDENTITY, &idle, 0, true);
    let mut auth = VrAuthoringState::default();

    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
        RoiToolKind::Line,
    )));
    let p0_ds = DVec3::new(2.0, 2.0, 2.0);
    let p1_ds = DVec3::new(10.0, 6.0, 4.0);
    let p0_room = ds_to_room(&rig, p0_ds);
    let jitter_room = p0_room + DVec3::new(0.005, 0.0, 0.0);
    let p1_room = ds_to_room(&rig, p1_ds);

    let step = |auth: &mut VrAuthoringState,
                session: &mut ViewerSession,
                rig: &DatasetRig,
                hands: [ControllerSample; 2],
                allow: bool,
                rig_cancel_latched: bool| {
        let t = session.state().timepoint;
        let ps = rig.placement_seq();
        auth.step(
            session,
            &VrAuthoringStepInput {
                rig,
                hands: &hands,
                allow_authoring: allow,
                shown_timepoint: Some(t),
                shown_placement_seq: ps,
                volume_lod: 0,
                rig_cancel_latched,
                head_fwd_ds: DVec3::NEG_Z,
                vr_slice: None,
            },
        )
    };

    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, BTN_TRIGGER)],
        true,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [
            ControllerSample::default(),
            hand_tip(jitter_room, BTN_TRIGGER),
        ],
        true,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(jitter_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_some());
    assert!(session.annotations().active_roi().is_none());

    auth.cancel_active_preserving_pin(&mut session);
    assert!(auth.pending_p0().is_some());

    step(
        &mut auth,
        &mut session,
        &rig,
        [hand_tip(DVec3::ZERO, BTN_GRIP), hand_tip(p0_room, 0)],
        true,
        true,
    );
    assert!(auth.pending_p0().is_some());
    step(
        &mut auth,
        &mut session,
        &rig,
        [hand_tip(DVec3::ZERO, BTN_GRIP), hand_tip(p0_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_some());
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, 0)],
        true,
        false,
    );

    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p1_room, BTN_TRIGGER)],
        true,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p1_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_none());
    let active = session.annotations().active_roi().unwrap();
    assert!(matches!(active.shape, RoiShape::Line { .. }));

    let saved = session
        .annotations_mut()
        .add_active_roi_to_manager()
        .unwrap()
        .unwrap();
    let dims = session.manifest().dimensions_xyz;
    let opts = VrRoiOverlayOptions::default();
    let (lines, spheres) =
        build_vr_roi_handles_and_guides(&session, &rig, 0, DVec3::NEG_Z, None, &opts);
    assert!(!lines.is_empty());
    assert_eq!(
        spheres.len(),
        vr_roi_handle_positions(saved.shape, &rig, DVec3::NEG_Z, dims).len()
    );

    session
        .annotations_mut()
        .rois_mut()
        .unwrap()
        .update_roi_metadata(
            saved.id,
            saved.name.clone(),
            saved.color_rgb,
            saved.visible,
            true,
            saved.timepoint,
        )
        .unwrap();
    session.select_saved_roi(saved.id, false);
    let (_, locked_spheres) =
        build_vr_roi_handles_and_guides(&session, &rig, 0, DVec3::NEG_Z, None, &opts);
    assert!(locked_spheres.is_empty());

    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, BTN_TRIGGER)],
        true,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_some());

    session.dispatch(ViewerCommand::SetTimepoint(1));
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p1_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_none());

    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, BTN_TRIGGER)],
        true,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_some());

    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
        RoiToolKind::Box,
    )));
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p1_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_none());

    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, BTN_TRIGGER)],
        true,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, BTN_TRIGGER)],
        false,
        false,
    );
    step(
        &mut auth,
        &mut session,
        &rig,
        [ControllerSample::default(), hand_tip(p0_room, 0)],
        true,
        false,
    );
    assert!(auth.pending_p0().is_none());
}

#[test]
fn vr_oriented_roi_slice_snap_and_rotation_rings() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut rig = DatasetRig::new(session.manifest());
    let idle = [ControllerSample::default(); 2];
    rig.update(DVec3::new(0.0, 1.6, 0.0), DQuat::IDENTITY, &idle, 0, true);
    let mut auth = VrAuthoringState::default();
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
        RoiToolKind::Box,
    )));

    let n = DVec3::new(0.0, 1.0, 1.0).normalize();
    let u = DVec3::X;
    let v = n.cross(u).normalize();
    let origin = rig.dataset_center_um();
    let slice_plane = SlicePlane {
        origin_world: origin,
        u_axis: u,
        v_axis: v,
        half_extent_uv: [100.0, 100.0],
        viewport: [512, 512],
    };

    let p0_ds = origin - u * 2.0 - v * 2.0;
    let p1_ds = origin + u * 2.0 + v * 2.0;
    let p0_room = ds_to_room(&rig, p0_ds);
    let p1_room = ds_to_room(&rig, p1_ds);
    let step_slice = |auth: &mut VrAuthoringState,
                      session: &mut ViewerSession,
                      tip_room: DVec3,
                      buttons: u16,
                      vr_slice: Option<(VrSliceMode, SlicePlane)>| {
        let t = session.state().timepoint;
        let ps = rig.placement_seq();
        auth.step(
            session,
            &VrAuthoringStepInput {
                rig: &rig,
                hands: &[ControllerSample::default(), hand_tip(tip_room, buttons)],
                allow_authoring: true,
                shown_timepoint: Some(t),
                shown_placement_seq: ps,
                volume_lod: 0,
                rig_cancel_latched: false,
                head_fwd_ds: DVec3::NEG_Z,
                vr_slice,
            },
        )
    };

    step_slice(
        &mut auth,
        &mut session,
        p0_room,
        BTN_TRIGGER,
        Some((VrSliceMode::SliceOnly, slice_plane)),
    );
    step_slice(
        &mut auth,
        &mut session,
        p1_room,
        BTN_TRIGGER,
        Some((VrSliceMode::SliceOnly, slice_plane)),
    );
    step_slice(
        &mut auth,
        &mut session,
        p1_room,
        0,
        Some((VrSliceMode::SliceOnly, slice_plane)),
    );
    let snapped = session.annotations().active_roi().unwrap().shape;
    assert_eq!(snapped.flat_local_axis(), Some(2));
    assert!(snapped.local_axes()[2].dot(n).abs() > 0.9999);

    let ring_r = vr_rot_ring_radius_um(snapped, &rig);
    let center = DVec3::from_array(snapped.centroid());
    let ring_pt_ds = center + snapped.local_axes()[1] * ring_r;
    let ring_hit = hit_test_vr_roi_handle(&session, &rig, ring_pt_ds, DVec3::NEG_Z, true);
    assert!(matches!(
        ring_hit,
        Some((m4d_vr::authoring_roi::VrRoiHandle::Rotate { axis: 0 }, _))
    ));

    let opts_dim = VrRoiOverlayOptions {
        right_grip: false,
        slice_mode: VrSliceMode::Off,
        tip_ds: Some(ring_pt_ds),
        active_tool: ActiveTool::Hand,
        is_drawing_roi: false,
        active_drag_ring: None,
        hovered_ring: None,
    };
    let (dim_lines, _) =
        build_vr_roi_handles_and_guides(&session, &rig, 0, DVec3::NEG_Z, None, &opts_dim);
    let opts_bright = VrRoiOverlayOptions {
        right_grip: true,
        slice_mode: VrSliceMode::Off,
        tip_ds: None,
        active_tool: ActiveTool::Hand,
        is_drawing_roi: false,
        active_drag_ring: None,
        hovered_ring: None,
    };
    let (bright_lines, _) =
        build_vr_roi_handles_and_guides(&session, &rig, 0, DVec3::NEG_Z, None, &opts_bright);
    assert_eq!(dim_lines.len(), 3 * 64);
    assert_eq!(bright_lines.len(), 3 * 64);
    assert!(dim_lines[0].color_srgb[0] < bright_lines[0].color_srgb[0] * 0.5);

    let ring_pt_room = ds_to_room(&rig, ring_pt_ds);
    let ring_end_ds = center
        + (snapped.local_axes()[1] * std::f64::consts::FRAC_PI_4.cos()
            + snapped.local_axes()[2] * std::f64::consts::FRAC_PI_4.sin())
            * ring_r;
    let ring_end_room = ds_to_room(&rig, ring_end_ds);
    step_slice(&mut auth, &mut session, ring_pt_room, BTN_TRIGGER, None);
    let mid_drag = step_slice(&mut auth, &mut session, ring_end_room, BTN_TRIGGER, None);
    assert!(
        !mid_drag.mutated,
        "in-progress ROI handle drag must not mark wrist menu dirty every frame"
    );
    let end_drag = step_slice(&mut auth, &mut session, ring_end_room, 0, None);
    assert!(end_drag.mutated);
    let rotated = session.annotations().active_roi().unwrap().shape;
    assert!(rotated.local_axes()[1].dot(snapped.local_axes()[1]).abs() < 0.75);
    assert!(rotated.local_axes()[1].dot(snapped.local_axes()[0]).abs() < 1e-4);

    session.annotations_mut().dismiss_active_roi();
    let near_p0_ds = origin - u * 3.0 - v * 3.0 + n * 0.5;
    let near_p1_ds = origin + u * 3.0 + v * 3.0 + n * 0.5;
    let near_p0_room = ds_to_room(&rig, near_p0_ds);
    let near_p1_room = ds_to_room(&rig, near_p1_ds);
    step_slice(
        &mut auth,
        &mut session,
        near_p0_room,
        BTN_TRIGGER,
        Some((VrSliceMode::ClipAndSlice, slice_plane)),
    );
    step_slice(
        &mut auth,
        &mut session,
        near_p1_room,
        BTN_TRIGGER,
        Some((VrSliceMode::ClipAndSlice, slice_plane)),
    );
    step_slice(
        &mut auth,
        &mut session,
        near_p1_room,
        0,
        Some((VrSliceMode::ClipAndSlice, slice_plane)),
    );
    let clip_snapped = session.annotations().active_roi().unwrap().shape;
    assert_eq!(clip_snapped.flat_local_axis(), Some(2));
    assert!(clip_snapped.local_axes()[2].dot(n).abs() > 0.9999);

    session.annotations_mut().dismiss_active_roi();
    let far_p0_ds = DVec3::new(10.0, 10.0, 10.0);
    let far_p1_ds = DVec3::new(20.0, 20.0, 20.0);
    assert!(rig.point_inside_dataset(far_p0_ds));
    assert!(rig.point_inside_dataset(far_p1_ds));
    let far_p0_room = ds_to_room(&rig, far_p0_ds);
    let far_p1_room = ds_to_room(&rig, far_p1_ds);
    step_slice(
        &mut auth,
        &mut session,
        far_p0_room,
        BTN_TRIGGER,
        Some((VrSliceMode::ClipAndSlice, slice_plane)),
    );
    step_slice(
        &mut auth,
        &mut session,
        far_p1_room,
        BTN_TRIGGER,
        Some((VrSliceMode::ClipAndSlice, slice_plane)),
    );
    step_slice(
        &mut auth,
        &mut session,
        far_p1_room,
        0,
        Some((VrSliceMode::ClipAndSlice, slice_plane)),
    );
    let fallback_3d = session.annotations().active_roi().unwrap().shape;
    assert!(fallback_3d.flat_local_axis().is_none());
    let xy_flat = RoiShape::Box {
        center: [4.0, 4.0, 0.5],
        half_extents: [2.0, 2.0, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };
    assert_eq!(
        m4d_vr::authoring_roi::allowed_vr_rot_axes(xy_flat, [16, 16, 1]),
        [false, false, true]
    );
    assert_eq!(
        m4d_vr::authoring_roi::allowed_vr_rot_axes(xy_flat, [16, 1, 1]),
        [false, false, false]
    );
}
