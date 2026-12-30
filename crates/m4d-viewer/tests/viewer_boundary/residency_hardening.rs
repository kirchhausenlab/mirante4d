use crate::shared_gpu;
use glam::DVec3;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_render::{OffscreenTarget, VolumeRenderer};
use m4d_testkit::packages::{build_4d_2lod_multibrick_pkg, build_4d_series_pkg};
use m4d_viewer::{LayoutMode, MemoryBudgets, PanelViewports, ViewerSession, compile_frame_plan};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use uuid::Uuid;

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
        glass_reference: None,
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
