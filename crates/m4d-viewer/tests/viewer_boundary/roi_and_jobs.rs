use glam::{DQuat, DVec3};
use m4d_annotations::{ActiveRoi, RoiShape, canonical_quat};
use m4d_render::SlicePlane;
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_viewer::{
    ActiveTool, ChannelSelection, MemoryBudgets, RoiDrawKind, RoiPlaneBasis, RoiToolKind,
    SegToolKind, SliceRoiPolyline, ViewerCommand, ViewerSession, build_roi_shape_from_points,
    drag_roi_box_corner, enforce_obb_face_drag, intersect_roi_with_plane, roi_to_focus_bounds,
};
use std::f64::consts::FRAC_PI_4;
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[test]
fn roi_geom_flat_3d_degenerate_2d_extrusion_collapse_and_corner_flip() {
    let dims = [16, 16, 8];
    let sp = [1.0, 2.0, 3.0];

    let flat = build_roi_shape_from_points(
        RoiDrawKind::Box,
        DVec3::new(2.0, 4.0, 6.2),
        DVec3::new(8.0, 12.0, 6.8),
        RoiPlaneBasis::SlicePlane {
            origin: DVec3::new(0.0, 0.0, 6.5),
            u_axis: DVec3::X,
            v_axis: DVec3::Y,
            normal: DVec3::Z,
        },
        dims,
        sp,
    )
    .unwrap();
    assert_eq!(flat.flat_local_axis(), Some(2));
    if matches!(flat, RoiShape::Box { .. }) {
        let (min, max) = flat.aabb();
        assert!((min[2] - 7.5).abs() < 1e-9);
        assert!((max[2] - 7.5).abs() < 1e-9);
    } else {
        panic!("expected Box");
    }

    let extruded = enforce_obb_face_drag(
        RoiShape::from_aabb_box([2.0, 4.0, 1.5], [8.0, 12.0, 1.5]),
        2,
        true,
        DVec3::new(5.0, 8.0, 12.0),
        dims,
        sp,
    );
    let (e_min, e_max) = extruded.aabb();
    assert!((e_min[2] - 0.0).abs() < 1e-9);
    assert!((e_max[2] - 12.0).abs() < 1e-9);

    let extruded_lo = enforce_obb_face_drag(
        RoiShape::from_aabb_box([2.0, 4.0, 22.5], [8.0, 12.0, 22.5]),
        2,
        false,
        DVec3::new(5.0, 8.0, 15.0),
        dims,
        sp,
    );
    let (e_lo, e_hi) = extruded_lo.aabb();
    assert!((e_lo[2] - 15.0).abs() < 1e-9);
    assert!((e_hi[2] - 24.0).abs() < 1e-9);

    let collapsed = enforce_obb_face_drag(
        RoiShape::from_aabb_box([2.0, 4.0, 6.0], [8.0, 12.0, 18.0]),
        2,
        true,
        DVec3::new(5.0, 8.0, 1.0),
        dims,
        sp,
    );
    let (c_min, c_max) = collapsed.aabb();
    assert!((c_min[2] - c_max[2]).abs() < 1e-9);
    assert!((c_min[2] - 7.5).abs() < 1e-9);

    let collapsed2 = enforce_obb_face_drag(
        RoiShape::from_aabb_box([2.0, 4.0, 6.0], [8.0, 12.0, 18.0]),
        2,
        false,
        DVec3::new(5.0, 8.0, 20.0),
        dims,
        sp,
    );
    let (c_min2, c_max2) = collapsed2.aabb();
    assert!((c_min2[2] - c_max2[2]).abs() < 1e-9);
    assert!((c_min2[2] - 16.5).abs() < 1e-9);

    let flipped = drag_roi_box_corner(
        RoiShape::from_aabb_box([4.0, 4.0, 3.0], [10.0, 12.0, 9.0]),
        7,
        DVec3::new(1.0, 1.0, 1.0),
        dims,
        sp,
    );
    if matches!(flipped, RoiShape::Box { .. }) {
        let (min, max) = flipped.aabb();
        assert!((min[0] - 1.0).abs() < 1e-9);
        assert!((max[0] - 4.0).abs() < 1e-9);
        assert!((min[2] - 0.0).abs() < 1e-9);
        assert!((max[2] - 3.0).abs() < 1e-9);
    } else {
        panic!("expected Box");
    }

    let deg = build_roi_shape_from_points(
        RoiDrawKind::Box,
        DVec3::new(2.0, 4.0, 0.0),
        DVec3::new(8.0, 4.1, 0.0),
        RoiPlaneBasis::SlicePlane {
            origin: DVec3::new(0.0, 0.0, 0.0),
            u_axis: DVec3::X,
            v_axis: DVec3::Z,
            normal: -DVec3::Y,
        },
        [16, 16, 1],
        sp,
    )
    .unwrap();
    assert_eq!(deg.flat_local_axis(), Some(2));
    let (min, max) = deg.aabb();
    assert!(max[1] - min[1] >= sp[1] - 1e-9);
}

#[test]
fn roi_slice_intersections_oblique_ellipsoid_and_flat_planes() {
    let dims = [32, 32, 32];
    let sp = [1.0, 1.0, 1.0];

    let flat_box = RoiShape::from_aabb_box([4.0, 4.0, 10.5], [16.0, 16.0, 10.5]);
    let parallel_hit = SlicePlane {
        origin_world: DVec3::new(10.0, 10.0, 10.2),
        u_axis: DVec3::X,
        v_axis: DVec3::Y,
        half_extent_uv: [20.0, 20.0],
        viewport: [100, 100],
    };
    let parallel_miss = SlicePlane {
        origin_world: DVec3::new(10.0, 10.0, 11.2),
        u_axis: DVec3::X,
        v_axis: DVec3::Y,
        half_extent_uv: [20.0, 20.0],
        viewport: [100, 100],
    };
    assert!(matches!(
        intersect_roi_with_plane(flat_box, &parallel_hit, dims, sp),
        Some(SliceRoiPolyline::Closed(_))
    ));
    assert!(intersect_roi_with_plane(flat_box, &parallel_miss, dims, sp).is_none());

    let perp_plane = SlicePlane {
        origin_world: DVec3::new(10.0, 10.0, 10.5),
        u_axis: DVec3::X,
        v_axis: DVec3::Z,
        half_extent_uv: [20.0, 20.0],
        viewport: [100, 100],
    };
    let Some(SliceRoiPolyline::Open(chord)) =
        intersect_roi_with_plane(flat_box, &perp_plane, dims, sp)
    else {
        panic!("expected Open chord");
    };
    assert_eq!(chord.len(), 2);

    let ell = RoiShape::from_aabb_ellipsoid([4.0, 6.0, 8.0], [24.0, 18.0, 20.0]);
    let obl_u = DVec3::new(1.0, 1.0, 0.0).normalize();
    let obl_v = DVec3::new(-1.0, 1.0, 2.0).normalize();
    let oblique = SlicePlane {
        origin_world: DVec3::new(14.0, 12.0, 14.0),
        u_axis: obl_u,
        v_axis: obl_v,
        half_extent_uv: [30.0, 30.0],
        viewport: [200, 200],
    };
    let Some(SliceRoiPolyline::Closed(poly)) = intersect_roi_with_plane(ell, &oblique, dims, sp)
    else {
        panic!("expected Closed ellipse");
    };
    assert!(poly.len() >= 16);
    for p in &poly {
        let mid = DVec3::from_array(ell.centroid());
        let rx = 10.0;
        let ry = 6.0;
        let rz = 6.0;
        let q = ((p.x - mid.x) / rx).powi(2)
            + ((p.y - mid.y) / ry).powi(2)
            + ((p.z - mid.z) / rz).powi(2);
        assert!((q - 1.0).abs() < 1e-3, "quadric error {q}");
    }
}

#[test]
fn select_saved_roi_pauses_playback_preserves_camera_and_filters_overlay_t() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    session.dispatch(ViewerCommand::SetTimepoint(0));
    let cam_target_before = session.state().camera.target_world;

    let roi_t1 = session
        .annotations_mut()
        .rois_mut()
        .unwrap()
        .add_roi(
            Some("T1 Box"),
            RoiShape::from_aabb_box([1.0, 1.0, 1.0], [5.0, 5.0, 5.0]),
            Some(1),
            Some([255, 0, 0]),
            true,
        )
        .unwrap();
    assert!(session.overlay_lines_for_3d(0).is_empty());
    assert!(!session.overlay_lines_for_3d(1).is_empty());

    session.toggle_playback(Instant::now());
    assert!(session.playback().is_playing());
    session.select_saved_roi(roi_t1.id, false);
    assert!(!session.playback().is_playing());
    assert_eq!(session.state().timepoint, 1);
    assert_eq!(session.state().camera.target_world, cam_target_before);

    session.select_saved_roi(roi_t1.id, true);
    assert_eq!(
        session.state().camera.target_world,
        DVec3::from_array(roi_t1.shape.centroid())
    );
}

#[test]
fn roi_jobs_measure_live_profile_seg_write_barrier_and_park_roundtrip() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();

    let seg_ch = session.create_seg_channel("S").unwrap();
    assert_eq!(
        session.state().active_tool,
        ActiveTool::Seg(SegToolKind::PaintBrush)
    );
    assert_eq!(
        session.state().selection,
        ChannelSelection::Segmentation(seg_ch.id)
    );

    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
        RoiToolKind::Line,
    )));
    let line = ActiveRoi {
        shape: RoiShape::Line {
            p0: [0.5, 0.5, 0.5],
            p1: [8.5, 0.5, 0.5],
            thickness_voxels: 3,
        },
        timepoint: None,
        linked_saved_id: None,
    };
    session
        .annotations_mut()
        .commit_active_roi_edit(None, Some(line));

    let added = session
        .annotations_mut()
        .add_active_roi_to_manager()
        .unwrap();
    assert!(added.is_some());
    assert!(session.start_measure_active_roi(false));
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.annotations().is_measure_running() && Instant::now() < deadline {
        session.poll_pending_measure_job();
        std::thread::sleep(Duration::from_millis(5));
    }
    session.poll_pending_measure_job();
    assert_eq!(session.annotations().measure_results.rows.len(), 1);

    assert!(session.request_active_line_profile());
    let p_deadline = Instant::now() + Duration::from_secs(5);
    while session.annotations().is_live_profile_pending() && Instant::now() < p_deadline {
        session.poll_pending_measure_job();
        std::thread::sleep(Duration::from_millis(5));
    }
    session.poll_pending_measure_job();
    assert!(session.annotations().last_live_plot().is_some());

    session.start_measure_seg_labels(true, false);
    session.annotations_mut().stop_all_roi_workers_and_join();
    assert!(!session.annotations().is_measure_running());
    assert!(!session.annotations().is_live_profile_pending());

    let parked = session.park();
    let Ok(resumed) = ViewerSession::resume(parked, MemoryBudgets::auto_detect()) else {
        panic!("resume failed");
    };
    assert_eq!(resumed.annotations().measure_results.rows.len(), 1);
    assert!(resumed.annotations().active_roi().is_some());
    assert!(resumed.annotations().has_unsaved_rois());

    drop(resumed);
}

#[test]
fn oriented_roi_oblique_draw_align_slice_and_overhang_focus_bounds() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let dims = session.manifest().dimensions_xyz;
    let sp = session.manifest().effective_spacing_micrometers();

    let n = DVec3::new(0.0, 1.0, 1.0).normalize();
    let u = DVec3::X;
    let v = n.cross(u).normalize();
    let origin = DVec3::new(4.0, 4.0, 4.0);
    let shape = build_roi_shape_from_points(
        RoiDrawKind::Box,
        origin,
        origin + u * 4.0 + v * 3.0,
        RoiPlaneBasis::SlicePlane {
            origin,
            u_axis: u,
            v_axis: v,
            normal: n,
        },
        dims,
        sp,
    )
    .unwrap();
    assert_eq!(shape.flat_local_axis(), Some(2));
    assert!(shape.local_axes()[2].dot(n).abs() > 0.9999);

    let rot_before = session.state().slices.rotation();
    let cam_before = session.state().camera.target_world;
    let rec = session
        .annotations_mut()
        .rois_mut()
        .unwrap()
        .add_roi(Some("Oblique"), shape, Some(0), None, false)
        .unwrap();
    session.select_saved_roi(rec.id, false);
    assert_eq!(session.state().slices.rotation(), rot_before);
    assert_eq!(session.state().camera.target_world, cam_before);

    assert!(session.align_slice_to_active_roi());
    let aligned_n = session.state().slices.rotation() * DVec3::Z;
    assert!(aligned_n.dot(shape.local_axes()[2]).abs() > 0.9999);

    let overhang = RoiShape::Box {
        center: [0.0, 0.0, 0.0],
        half_extents: [5.0, 5.0, 5.0],
        rotation: canonical_quat(DQuat::from_rotation_z(FRAC_PI_4).to_array()),
    };
    let bounds = roi_to_focus_bounds(overhang, dims, sp);
    for a in 0..3 {
        assert!(bounds.min_norm[a] >= 0.0 && bounds.min_norm[a] <= 1.0);
        assert!(bounds.max_norm[a] >= 0.0 && bounds.max_norm[a] <= 1.0);
        assert!(bounds.min_norm[a] <= bounds.max_norm[a]);
    }
}
