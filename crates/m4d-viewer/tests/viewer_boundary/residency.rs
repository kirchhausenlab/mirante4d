use crate::{page_table_lod_counts, shared_gpu};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_render::{CameraView, OffscreenTarget, Projection, SlicePlane, VolumeRenderer};
use m4d_testkit::packages::{build_4d_2lod_multibrick_pkg, build_4d_series_pkg};
use m4d_viewer::{
    LayoutMode, MemoryBudgets, PanelViewports, PlaybackPhase, PlaybackPreference,
    StereoResidencyInput, ViewerCommand, ViewerSession, collect_slice_bricks, compile_frame_plan,
};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use uuid::Uuid;

#[test]
fn idle_panel_skip_and_2d_only_playback_excludes_volume_bricks() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_series_pkg(dir.path(), 3);
    let gpu = shared_gpu();

    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 128 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [64, 64],
    };

    let t0 = Instant::now();
    for _ in 0..40 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            t0,
            Duration::from_millis(50),
        );
        if !rep.needs_repaint {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    let idle = session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        t0,
        Duration::from_millis(10),
    );
    assert_eq!(idle.rendered_panels, [false; 4]);

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Xy));
    session.playback_mut().set_fps(10.0, 0, t0);
    session.playback_mut().play(0, t0);
    let plan_2d = compile_frame_plan(
        session.reader(),
        session.state(),
        m4d_viewer::FramePlanOptions {
            viewports: vps,
            atlas_slot_capacity: renderer.atlas().layout().capacity(),
            is_playing: true,
            quality_preference: false,
            horizon_frames: 3,
            timepoint: 0,
            previous_volume_lod: None,
        },
    );
    assert!(!plan_2d.show_3d);
    assert!(plan_2d.volume_bricks.is_empty());
    assert!(!plan_2d.slice_bricks[0].is_empty());
    session.close_clean();
}

#[test]
fn whole_lod_atomic_presentation_never_publishes_partial_bricks_during_refinement_or_playback() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let gpu = shared_gpu();

    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 256 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    session.dispatch(ViewerCommand::SetShowAxes(false));
    session.dispatch(ViewerCommand::SetShowBoundingBox(false));
    for ch in 0..2 {
        session.dispatch(ViewerCommand::SetChannelWindow {
            ch,
            low: 0.0,
            high: 255.0,
        });
    }

    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 512, 512, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [512, 512],
    };

    let mut now = Instant::now();
    let one_brick_budget = Duration::from_nanos(1);
    let mut saw_empty_before_coarse = false;
    let mut saw_coarse_complete = false;
    let mut saw_fine_complete = false;

    for _ in 0..240 {
        let rep =
            session.update_and_render(gpu, &mut renderer, targets, vps, now, one_brick_budget);
        let (l0, l1) = page_table_lod_counts(&renderer);
        assert!(l0 == 0 || l0 == 64, "partial L0 published: ({l0}, {l1})");
        assert!(l1 == 0 || l1 == 8, "partial L1 published: ({l0}, {l1})");
        if session.published().is_none() {
            assert_eq!((l0, l1), (0, 0));
            saw_empty_before_coarse = true;
        } else if rep.volume_lod == 1 {
            assert_eq!((l0, l1), (0, 8));
            saw_coarse_complete = true;
        } else if rep.volume_lod == 0 {
            assert!((l0, l1) == (64, 8) || (l0, l1) == (64, 0));
            saw_fine_complete = true;
        }
        if saw_fine_complete && rep.residency.missing_active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(saw_empty_before_coarse && saw_coarse_complete && saw_fine_complete);

    let px_t0 = t_3d.read_rgba8(gpu).unwrap();
    let c = (256 * 512 + 256) * 4;
    let lum_t0 = px_t0[c].max(px_t0[c + 1]).max(px_t0[c + 2]);

    session
        .playback_mut()
        .set_preference(PlaybackPreference::Quality);
    session.playback_mut().set_cache_ahead(1);
    session.playback_mut().set_fps(10.0, 0, now);
    session.playback_mut().play(0, now);
    assert_eq!(session.playback().phase(), PlaybackPhase::Preparing);

    let mut saw_preparing = false;
    let mut saw_delayed = false;
    let mut visited = vec![0u32];

    for _ in 0..600 {
        if session.playback().phase() == PlaybackPhase::Advancing {
            now += Duration::from_millis(110);
        }
        let rep =
            session.update_and_render(gpu, &mut renderer, targets, vps, now, one_brick_budget);
        let (l0, l1) = page_table_lod_counts(&renderer);
        assert_eq!((l0, l1), (64, 0));
        if rep.playback_phase == PlaybackPhase::Preparing {
            saw_preparing = true;
            assert_eq!(rep.displayed_timepoint, 0);
        }
        if rep.playback_phase == PlaybackPhase::Delayed {
            saw_delayed = true;
        }
        if *visited.last().unwrap() != rep.displayed_timepoint {
            visited.push(rep.displayed_timepoint);
        }
        if visited.len() >= 5 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(saw_preparing && saw_delayed);
    assert_eq!(visited, vec![0, 1, 2, 3, 0]);

    session.playback_mut().pause();
    session.dispatch(ViewerCommand::SetTimepoint(3));
    for _ in 0..40 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        if rep.displayed_timepoint == 3 && rep.residency.missing_active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let px_t3 = t_3d.read_rgba8(gpu).unwrap();
    let lum_t3 = px_t3[c].max(px_t3[c + 1]).max(px_t3[c + 2]);
    assert!(u16::from(lum_t3) > u16::from(lum_t0) + 40);
    session.close_clean();
}

#[test]
fn oblique_slice_exact_slab_culling_and_stereo_residency_lod_convergence() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("multi_brick_256.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "MultiBrick256".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [256, 256, 256],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [256, 256, 256],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [128, 128, 128],
                scale_xyz: [2, 2, 2],
            },
            LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [4, 4, 4],
            },
        ],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [0.0, 65535.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest.clone()).unwrap();
    let mut payload = vec![2000u16; BRICK_PAYLOAD_VOXELS];
    for (i, v) in payload.iter_mut().enumerate() {
        *v = 1000 + (i % 4096) as u16;
    }
    for (lod, lvl) in manifest.levels.iter().enumerate() {
        let grid = lvl.brick_grid_xyz();
        for bz in 0..grid[2] {
            for by in 0..grid[1] {
                for bx in 0..grid[0] {
                    writer
                        .write_brick_u16(
                            BrickKey {
                                t: 0,
                                c: 0,
                                lod: lod as u32,
                                bx,
                                by,
                                bz,
                            },
                            &payload,
                        )
                        .unwrap();
                }
            }
        }
    }
    let hist = vec![1u64; IntensityType::U16.histogram_bins()];
    let pkg_path = writer.finish(&[hist], true).unwrap();

    let rot = DQuat::from_rotation_y(std::f64::consts::FRAC_PI_4);
    let plane = SlicePlane {
        origin_world: DVec3::splat(128.0),
        u_axis: rot * DVec3::X,
        v_axis: rot * DVec3::Y,
        half_extent_uv: [160.0, 128.0],
        viewport: [256, 256],
    };
    let mut bricks = Vec::new();
    collect_slice_bricks(&manifest, &plane, 0, 0, &[0], &mut bricks);
    assert_eq!(bricks.len(), 40);
    for &(bx, bz) in &[(0, 0), (0, 1), (1, 0), (2, 3), (3, 2), (3, 3)] {
        assert!(!bricks.iter().any(|k| k.bx == bx && k.bz == bz));
    }
    for &(bx, bz) in &[(0, 3), (1, 2), (2, 1), (3, 0)] {
        assert!(bricks.iter().any(|k| k.bx == bx && k.by == 2 && k.bz == bz));
    }

    let gpu = shared_gpu();
    let mut session = ViewerSession::open(&pkg_path, MemoryBudgets::auto_detect()).unwrap();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    let desktop_layout = session.state().layout;
    let desktop_camera = session.state().camera;

    let left_eye = CameraView {
        eye_world: DVec3::new(110.0, 128.0, 420.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Frustum {
            tan_left: -0.9,
            tan_right: 0.7,
            tan_bottom: -0.8,
            tan_top: 0.8,
        },
        viewport: [512, 512],
        near: 0.1,
        far: 2000.0,
    };
    let right_eye = CameraView {
        eye_world: DVec3::new(146.0, 128.0, 420.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Frustum {
            tan_left: -0.7,
            tan_right: 0.9,
            tan_bottom: -0.8,
            tan_top: 0.8,
        },
        viewport: [512, 512],
        near: 0.1,
        far: 2000.0,
    };
    let vr_slice = SlicePlane {
        origin_world: DVec3::splat(128.0),
        u_axis: DVec3::X,
        v_axis: DVec3::Y,
        half_extent_uv: [128.0, 128.0],
        viewport: [256, 256],
    };

    let mut report = None;
    for _ in 0..80 {
        let r = session.step_stereo_residency(
            gpu,
            &mut renderer,
            &StereoResidencyInput {
                eye_views: [&left_eye, &right_eye],
                vr_slice_plane: Some(&vr_slice),
                defer_tail_upload: false,
                now: Instant::now(),
                upload_budget: Duration::from_millis(8),
            },
        );
        let done = !r.has_pending_work && r.resident_volume_lod.is_some();
        report = Some(r);
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let report = report.unwrap();
    assert!(report.resident_volume_lod.is_some() && report.slice_lod.is_some());
    assert!(
        renderer.atlas().resident_count() > 0,
        "non-constant bricks must be decoded and uploaded to the GPU atlas during stereo residency"
    );
    assert_eq!(session.state().layout, desktop_layout);
    assert_eq!(session.state().camera, desktop_camera);
    session.close_clean();
}

#[test]
fn tight_vram_playback_converges_without_evicting_published_and_ram_shrink_preserves_published() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let gpu = shared_gpu();

    let brick_bytes = IntensityType::U8.payload_bytes() as u64;
    let tight_vram = brick_bytes * 88;
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: tight_vram,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, tight_vram).unwrap();
    let cap = renderer.atlas().layout().capacity();
    assert!(
        (72..=96).contains(&cap),
        "expected tight atlas capacity around 72..=96, got {cap}"
    );
    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));

    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 512, 512, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [512, 512],
    };

    let mut now = Instant::now();
    for _ in 0..120 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(20),
        );
        if rep.volume_lod == 0 && rep.residency.missing_active == 0 && !rep.needs_repaint {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(session.last_published_volume_lod(), 0);
    assert!(session.published().is_some());

    session
        .playback_mut()
        .set_preference(PlaybackPreference::Cadence);
    session.playback_mut().set_cache_ahead(3);
    session.playback_mut().set_fps(10.0, 0, now);
    session.playback_mut().play(0, now);
    assert_eq!(session.playback().phase(), PlaybackPhase::Preparing);

    let mut reached_advancing = false;
    let mut visited = vec![0u32];
    for _ in 0..300 {
        if session.playback().phase() == PlaybackPhase::Advancing {
            reached_advancing = true;
            now += Duration::from_millis(110);
        }
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(20),
        );
        if let Some(published) = session.published() {
            for e in &published.entries {
                if e.flags == m4d_render::ENTRY_RESIDENT
                    || e.flags == m4d_render::ENTRY_RESIDENT_MASKED
                {
                    let key = BrickKey {
                        t: published.timepoint,
                        c: e.channel(),
                        lod: e.lod(),
                        bx: e.bx,
                        by: e.by,
                        bz: e.bz,
                    };
                    assert!(
                        renderer.atlas().get(key).is_some(),
                        "published brick {key:?} evicted from atlas while still live in page table"
                    );
                }
            }
        }
        if *visited.last().unwrap() != rep.displayed_timepoint {
            visited.push(rep.displayed_timepoint);
        }
        if visited.len() >= 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(reached_advancing);
    assert_eq!(visited, vec![0, 1, 2, 3]);
    session.close_clean();
}

#[test]
fn corrupt_shard_brick_settles_without_in_flight_leak_or_spinloop() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_series_pkg(dir.path(), 2);
    let shard_path = pkg.join("shards").join("s000000.bin");
    let mut bytes = std::fs::read(&shard_path).unwrap();
    assert!(bytes.len() > 16);
    for b in bytes.iter_mut().take(32) {
        *b ^= 0xFF;
    }
    std::fs::write(&shard_path, bytes).unwrap();

    let gpu = shared_gpu();
    let budgets = MemoryBudgets {
        ram_bytes: 128 * 1024 * 1024,
        vram_bytes: 64 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [64, 64],
    };

    let now = Instant::now();
    let mut settled = false;
    let mut last_rep = None;
    for _ in 0..60 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(20),
        );
        let done = !rep.needs_repaint && rep.residency.in_flight == 0;
        last_rep = Some(rep);
        if done {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rep = last_rep.unwrap();
    assert!(settled, "corrupt shard caused spinloop or leaked in_flight");
    assert_eq!(rep.residency.in_flight, 0);
    assert_eq!(rep.residency.missing_active, 0);
    assert!(rep.residency.failed_bricks > 0);
    assert!(session.last_decode_error().is_some());
    session.close_clean();
}

#[test]
fn slice_plan_signature_hash_detects_interior_brick_changes() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let opts = m4d_viewer::FramePlanOptions {
        viewports: PanelViewports {
            xy: [256, 256],
            xz: [256, 256],
            yz: [256, 256],
            vol3d: [256, 256],
        },
        atlas_slot_capacity: 512,
        is_playing: false,
        quality_preference: true,
        horizon_frames: 0,
        timepoint: 0,
        previous_volume_lod: None,
    };
    let mut plan_a = compile_frame_plan(session.reader(), session.state(), opts);
    assert!(plan_a.slice_visible[0]);
    assert!(plan_a.slice_bricks[0].len() >= 3);
    let mut plan_b = plan_a.clone();
    let mid = plan_b.slice_bricks[0].len() / 2;
    plan_b.slice_bricks[0][mid].bz = plan_b.slice_bricks[0][mid].bz.wrapping_add(1);
    assert_eq!(plan_a.slice_bricks[0].len(), plan_b.slice_bricks[0].len());
    assert_eq!(
        plan_a.slice_bricks[0].first(),
        plan_b.slice_bricks[0].first()
    );
    assert_eq!(plan_a.slice_bricks[0].last(), plan_b.slice_bricks[0].last());
    assert_ne!(plan_a.signature_hash(), plan_b.signature_hash());

    plan_a.volume_bricks = std::sync::Arc::new(vec![
        BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 1,
            by: 0,
            bz: 0,
        },
    ]);
    plan_b.slice_bricks[0] = plan_a.slice_bricks[0].clone();
    plan_b.volume_bricks = std::sync::Arc::new(vec![
        BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 1,
            by: 1,
            bz: 0,
        },
    ]);
    assert_ne!(plan_a.signature_hash(), plan_b.signature_hash());
}

#[test]
fn ram_budget_shrink_preserves_published_and_resubmits_evicted_bricks() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("ram_evict_u16.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "RamEvictU16".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [256, 256, 128],
        timepoint_count: 3,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [256, 256, 128],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [128, 128, 128],
                scale_xyz: [2, 2, 1],
            },
        ],
        channels: vec![
            ChannelInfo {
                label: "Ch0".to_string(),
                source_type: "u16".to_string(),
                package_range: [0, 65535],
                source_range: [0.0, 65535.0],
                valid_observed_range: [0.0, 65535.0],
            },
            ChannelInfo {
                label: "Ch1".to_string(),
                source_type: "u16".to_string(),
                package_range: [0, 65535],
                source_range: [0.0, 65535.0],
                valid_observed_range: [0.0, 65535.0],
            },
        ],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest.clone()).unwrap();
    let mut payload = vec![100u16; BRICK_PAYLOAD_VOXELS];
    payload[0] = 500;
    for t in 0..3u32 {
        for c in 0..2u32 {
            for (lod, lvl) in manifest.levels.iter().enumerate() {
                let grid = lvl.brick_grid_xyz();
                for bz in 0..grid[2] {
                    for by in 0..grid[1] {
                        for bx in 0..grid[0] {
                            writer
                                .write_brick_u16(
                                    BrickKey {
                                        t,
                                        c,
                                        lod: lod as u32,
                                        bx,
                                        by,
                                        bz,
                                    },
                                    &payload,
                                )
                                .unwrap();
                        }
                    }
                }
            }
        }
    }
    let hist = vec![1u64; IntensityType::U16.histogram_bins()];
    let pkg = writer.finish(&[hist.clone(), hist], true).unwrap();

    let gpu = shared_gpu();
    let reader = std::sync::Arc::new(m4d_format::PackageReader::open(&pkg).unwrap());
    let state = m4d_viewer::ViewerState::from_manifest(
        reader.manifest(),
        reader.histograms(),
        MemoryBudgets {
            ram_bytes: 512 * 1024 * 1024,
            vram_bytes: 256 * 1024 * 1024,
        },
    );
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 256 * 1024 * 1024).unwrap();
    let mut residency = m4d_viewer::ResidencyManager::new(reader.clone(), 512 * 1024 * 1024);

    let make_plan = |t: u32| {
        compile_frame_plan(
            &reader,
            &state,
            m4d_viewer::FramePlanOptions {
                viewports: PanelViewports {
                    xy: [64, 64],
                    xz: [64, 64],
                    yz: [64, 64],
                    vol3d: [512, 512],
                },
                atlas_slot_capacity: renderer.atlas().layout().capacity(),
                is_playing: false,
                quality_preference: true,
                horizon_frames: 0,
                timepoint: t,
                previous_volume_lod: None,
            },
        )
    };
    let plan_t0 = make_plan(0);
    let plan_t1 = make_plan(1);
    let plan_t2 = make_plan(2);
    let opts = m4d_viewer::StageOptions {
        is_playing: false,
        defer_tail_upload: false,
        upload_budget: Duration::from_millis(50),
    };

    for _ in 0..80 {
        let rep = residency.stage_and_publish(
            gpu,
            &mut renderer,
            &plan_t0,
            &[plan_t1.clone(), plan_t2.clone()],
            opts,
        );
        if rep.has_published && !residency.has_pending_work() && rep.stats.missing_active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let ram_before = residency.ram_used_bytes();
    assert!(
        ram_before > 70 * 1024 * 1024,
        "expected >70 MiB cached across 3 timepoints, got {ram_before}"
    );
    assert!(
        residency
            .sample_cached_voxel(0, 0, 0, [10, 10, 10])
            .is_some()
    );

    residency.resize_ram_budget(64 * 1024 * 1024);
    let ram_after = residency.ram_used_bytes();
    assert!(
        ram_after < ram_before && ram_after <= 64 * 1024 * 1024,
        "expected RAM shrink from {ram_before} to <= 64 MiB, got {ram_after}"
    );
    assert!(
        residency
            .sample_cached_voxel(0, 0, 0, [10, 10, 10])
            .is_some(),
        "published t=0 bricks must stay pinned in RAM after resize_ram_budget"
    );

    let same_sig_rep = residency.stage_and_publish(
        gpu,
        &mut renderer,
        &plan_t0,
        &[plan_t1.clone(), plan_t2.clone()],
        opts,
    );
    assert!(
        same_sig_rep.stats.in_flight > 0 || residency.ram_used_bytes() > ram_after,
        "evicted horizon bricks must be re-submitted even when plan signature is unchanged"
    );

    let mut converged_t1 = false;
    for _ in 0..80 {
        let rep = residency.stage_and_publish(gpu, &mut renderer, &plan_t1, &[], opts);
        if rep.has_published
            && rep.displayed_timepoint == 1
            && rep.stats.missing_active == 0
            && !residency.has_pending_work()
        {
            converged_t1 = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        converged_t1,
        "evicted t=1 bricks must be re-submitted after resize_ram_budget"
    );
}

#[test]
fn oversubscribed_target_completes_multitick_coarse_fallback_and_slice_rejects_uncovered_depth() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let gpu = shared_gpu();

    let brick_bytes = IntensityType::U8.payload_bytes() as u64;
    let tiny_vram = brick_bytes * 16;
    let reader = std::sync::Arc::new(m4d_format::PackageReader::open(&pkg).unwrap());
    let mut state = m4d_viewer::ViewerState::from_manifest(
        reader.manifest(),
        reader.histograms(),
        MemoryBudgets {
            ram_bytes: 256 * 1024 * 1024,
            vram_bytes: tiny_vram,
        },
    );
    state.layout = LayoutMode::Volume3D;
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, tiny_vram).unwrap();
    let cap = renderer.atlas().layout().capacity();
    assert!((8..64).contains(&cap), "expected 8..64 slots, got {cap}");

    let mut oversub_plan = compile_frame_plan(
        &reader,
        &state,
        m4d_viewer::FramePlanOptions {
            viewports: PanelViewports {
                xy: [64, 64],
                xz: [64, 64],
                yz: [64, 64],
                vol3d: [512, 512],
            },
            atlas_slot_capacity: 512,
            is_playing: false,
            quality_preference: true,
            horizon_frames: 0,
            timepoint: 0,
            previous_volume_lod: None,
        },
    );
    assert_eq!(oversub_plan.volume_bricks.len(), 64);
    assert_eq!(oversub_plan.coarse_bricks.len(), 8);
    oversub_plan.tail_levels.clear();

    let mut residency = m4d_viewer::ResidencyManager::new(reader.clone(), 256 * 1024 * 1024);
    let one_brick_opts = m4d_viewer::StageOptions {
        is_playing: false,
        defer_tail_upload: false,
        upload_budget: Duration::from_nanos(1),
    };
    let mut saw_coarse_uploading = false;
    let mut settled_coarse = false;
    for _ in 0..80 {
        let rep =
            residency.stage_and_publish(gpu, &mut renderer, &oversub_plan, &[], one_brick_opts);
        if !rep.has_published && !residency.has_pending_work() && rep.stats.uploaded_this_tick > 0 {
            assert!(
                !rep.target_stalled,
                "multi-tick coarse fallback upload must not stall before coarse completes"
            );
            saw_coarse_uploading = true;
        }
        if rep.has_published && rep.published_volume_lod == 1 && rep.target_stalled {
            settled_coarse = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(saw_coarse_uploading && settled_coarse);

    let mut slice_renderer = VolumeRenderer::new(gpu, IntensityType::U8, 64 * 1024 * 1024).unwrap();
    let mut slice_res = m4d_viewer::ResidencyManager::new(reader.clone(), 256 * 1024 * 1024);
    state.layout = LayoutMode::Xy;
    state.slices.cursor_world = DVec3::new(64.0, 64.0, 10.0);
    let mut plan_z0_l1 = compile_frame_plan(
        &reader,
        &state,
        m4d_viewer::FramePlanOptions {
            viewports: PanelViewports {
                xy: [128, 128],
                xz: [64, 64],
                yz: [64, 64],
                vol3d: [64, 64],
            },
            atlas_slot_capacity: 256,
            is_playing: false,
            quality_preference: true,
            horizon_frames: 0,
            timepoint: 0,
            previous_volume_lod: None,
        },
    );
    plan_z0_l1.slice_lods[0] = 1;
    plan_z0_l1.slice_bricks[0] = vec![BrickKey {
        t: 0,
        c: 0,
        lod: 1,
        bx: 0,
        by: 0,
        bz: 0,
    }];
    plan_z0_l1.coarse_lod = None;
    plan_z0_l1.coarse_bricks = std::sync::Arc::new(Vec::new());
    let fast_opts = m4d_viewer::StageOptions {
        is_playing: false,
        defer_tail_upload: false,
        upload_budget: Duration::from_millis(50),
    };
    for _ in 0..40 {
        let rep =
            slice_res.stage_and_publish(gpu, &mut slice_renderer, &plan_z0_l1, &[], fast_opts);
        if rep.has_published && rep.stats.missing_active == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(slice_res.published().unwrap().slice_lods[0], 1);

    let mut plan_x3_l0 = plan_z0_l1.clone();
    plan_x3_l0.slice_visible = [true, true, false];
    plan_x3_l0.slice_lods = [0, 1, 0];
    plan_x3_l0.slice_bricks[0] = vec![BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 3,
        by: 3,
        bz: 0,
    }];
    plan_x3_l0.slice_bricks[1] = vec![BrickKey {
        t: 0,
        c: 0,
        lod: 1,
        bx: 0,
        by: 0,
        bz: 0,
    }];
    let first_tick = slice_res.stage_and_publish(
        gpu,
        &mut slice_renderer,
        &plan_x3_l0,
        &[],
        m4d_viewer::StageOptions {
            is_playing: false,
            defer_tail_upload: true,
            upload_budget: Duration::ZERO,
        },
    );
    assert!(first_tick.stats.missing_active > 0);
    assert!(
        !first_tick.stats.page_table_rebuilt,
        "slice fallback must not publish uncovered LOD 1 brick (0,0,0) for target LOD 0 brick (3,3,0)"
    );
    assert!(!slice_res.published().unwrap().slice_visible[1]);
}
