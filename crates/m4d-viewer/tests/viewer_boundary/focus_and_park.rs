use crate::shared_gpu;
use glam::{DQuat, DVec3};
use m4d_format::telemetry::GpuMemoryInfo;
use m4d_render::{CameraView, ClipBounds, OffscreenTarget, Projection, VolumeRenderer};
use m4d_testkit::packages::build_4d_2lod_multibrick_pkg;
use m4d_viewer::{
    FramePlanOptions, LayoutMode, MemoryBudgets, PanelViewports, PlanBrickCache,
    StereoFramePlanOptions, ViewerCommand, ViewerSession, compile_frame_plan_cached,
    compile_stereo_frame_plan_cached,
};
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[test]
fn focus_view_refines_roi_to_l0_under_tight_vram_and_preserves_camera_on_exit() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let gpu = shared_gpu();

    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 10 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let cap = renderer.atlas().layout().capacity();
    assert!(
        (12..64).contains(&cap),
        "expected atlas capacity in [12, 64), got {cap}"
    );

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 256, 256, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [256, 256],
    };

    let now = Instant::now();
    let mut full_lod = 99;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        full_lod = rep.volume_lod;
        if !rep.needs_repaint && rep.residency.missing_active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(full_lod, 1);

    let roi = ClipBounds {
        min_norm: [0.0, 0.0, 0.0],
        max_norm: [0.25, 0.25, 0.5],
    };
    session.dispatch(ViewerCommand::SetFocusRoiBounds(roi));
    let est = session.estimate_focus_roi(cap);
    assert_eq!(est.target_lod, 0);
    assert!(est.fits_l0);
    assert_eq!(est.brick_count, 2);

    session.dispatch(ViewerCommand::SetFocusRoiActive(true));

    let mut plan_cache = PlanBrickCache::default();
    let plan = compile_frame_plan_cached(
        session.reader(),
        session.state(),
        FramePlanOptions {
            viewports: vps,
            atlas_slot_capacity: cap,
            is_playing: false,
            quality_preference: true,
            horizon_frames: 1,
            timepoint: 0,
            previous_volume_lod: None,
        },
        &mut plan_cache,
    );
    assert_eq!(plan.volume_lod, 0);
    assert_eq!(plan.volume_bricks.len(), 2);
    assert_eq!(plan.coarse_lod, Some(1));
    assert_eq!(plan.coarse_bricks.len(), 8);

    let eye = CameraView {
        eye_world: DVec3::new(32.0, 32.0, 220.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [256, 256],
        near: 0.1,
        far: 1000.0,
    };
    let stereo_plan = compile_stereo_frame_plan_cached(
        session.reader(),
        session.state(),
        &StereoFramePlanOptions {
            eye_views: [&eye, &eye],
            slice_plane: None,
            atlas_slot_capacity: cap,
            is_playing: false,
            quality_preference: true,
            horizon_frames: 1,
            timepoint: 0,
            previous_volume_lod: None,
        },
        &mut plan_cache,
    );
    assert_eq!(stereo_plan.volume_lod, 0);
    assert_eq!(stereo_plan.volume_bricks.len(), 2);
    assert_eq!(stereo_plan.coarse_lod, Some(1));
    assert_eq!(stereo_plan.coarse_bricks.len(), 8);

    let draft_roi = ClipBounds {
        min_norm: [0.25, 0.25, 0.0],
        max_norm: [0.5, 0.5, 0.5],
    };
    session.dispatch(ViewerCommand::SetFocusRoiDraftBounds(draft_roi));
    assert_eq!(session.state().active_focus_bounds(), Some(roi));
    assert_eq!(session.state().visible_focus_box(), Some(draft_roi));
    session.dispatch(ViewerCommand::CommitFocusRoiBounds);
    assert_eq!(session.state().active_focus_bounds(), Some(draft_roi));
    session.dispatch(ViewerCommand::SetFocusRoiBounds(roi));

    let mut focus_lod = 99;
    let mut focus_active = false;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        focus_lod = rep.volume_lod;
        focus_active = rep.focus_active;
        if focus_active && focus_lod == 0 && !rep.needs_repaint && rep.residency.missing_active == 0
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(focus_active);
    assert_eq!(focus_lod, 0);

    session.dispatch(ViewerCommand::Orbit3D {
        dx_px: 40.0,
        dy_px: -20.0,
        viewport: [256, 256],
    });
    let cam_before_exit = session.state().camera;
    session.dispatch(ViewerCommand::SetFocusRoiActive(false));
    assert!(!session.state().focus_roi.active);
    assert_eq!(
        session.state().camera.target_world,
        cam_before_exit.target_world
    );
    assert_eq!(session.state().camera.distance, cam_before_exit.distance);
    assert_eq!(
        session.state().camera.orientation,
        cam_before_exit.orientation
    );

    let mut restored_lod = 99;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        restored_lod = rep.volume_lod;
        if !rep.focus_active && !rep.needs_repaint && rep.residency.missing_active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(restored_lod, 1);
    session.close_clean();
}

#[test]
fn park_and_resume_preserves_state_and_unsaved_annotations_and_auto_vram_is_capped() {
    let huge_gpu = GpuMemoryInfo {
        total_bytes: 200 * 1024 * 1024 * 1024,
        used_bytes: Some(4 * 1024 * 1024 * 1024),
    };
    let auto_huge = MemoryBudgets::auto_detect_for_gpu(Some(huge_gpu));
    assert_eq!(auto_huge.vram_bytes, MemoryBudgets::AUTO_VRAM_MAX_BYTES);

    let tiny_gpu = GpuMemoryInfo {
        total_bytes: 256 * 1024 * 1024,
        used_bytes: Some(128 * 1024 * 1024),
    };
    let auto_tiny = MemoryBudgets::auto_detect_for_gpu(Some(tiny_gpu));
    assert_eq!(auto_tiny.vram_bytes, MemoryBudgets::AUTO_VRAM_MIN_BYTES);

    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 128 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    session.dispatch(ViewerCommand::SetTimepoint(2));
    let roi = ClipBounds {
        min_norm: [0.1, 0.2, 0.0],
        max_norm: [0.6, 0.7, 0.5],
    };
    session.dispatch(ViewerCommand::SetFocusRoiBounds(roi));
    session.dispatch(ViewerCommand::Orbit3D {
        dx_px: 35.0,
        dy_px: 15.0,
        viewport: [256, 256],
    });

    session.annotations_mut().start_fresh().unwrap();
    session.annotations_mut().create_seg_channel("Seg").unwrap();
    session
        .annotations_mut()
        .begin_seg_stroke_3d_sphere(2, [20.0, 20.0, 20.0], false)
        .unwrap();
    session.annotations_mut().finish_seg_stroke(false).unwrap();
    assert!(session.has_undo_or_redo());
    assert!(session.annotations().has_unsaved_changes());
    let cam_before = session.state().camera;

    let mut parked = session.park();
    assert!(parked.annotations.has_unsaved_changes());

    let orig_path = parked.path.clone();
    parked.path = dir.path().join("temporarily_missing.m4d");
    let (mut recovered_parked, err) = ViewerSession::resume(parked, budgets)
        .err()
        .expect("resume against missing path should fail");
    assert!(!err.is_empty());
    assert!(recovered_parked.annotations.has_unsaved_changes());
    recovered_parked.path = orig_path;

    let mut resumed = ViewerSession::resume(*recovered_parked, budgets)
        .unwrap_or_else(|(_, e)| panic!("resume failed: {e}"));
    assert_eq!(resumed.state().timepoint, 2);
    assert_eq!(resumed.state().focus_roi.bounds, roi);
    assert_eq!(resumed.state().camera.orientation, cam_before.orientation);
    assert!(resumed.annotations().has_unsaved_changes());
    assert!(!resumed.has_undo_or_redo());
    assert_eq!(
        resumed
            .annotations_mut()
            .pick_label_at(2, [20, 20, 20])
            .unwrap(),
        1
    );
    resumed.close_clean();
}
