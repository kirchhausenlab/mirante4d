use crate::shared_gpu;
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageReader, PackageWriter, PhysicalUnit,
};
use m4d_render::{OffscreenTarget, SlicePlane, VolumeRenderer};
use m4d_testkit::packages::{build_4d_2lod_multibrick_pkg, build_4d_series_pkg};
use m4d_viewer::{
    AxisSnap, FramePlanOptions, LayoutMode, MemoryBudgets, PanelKind, PanelViewports,
    ViewerCommand, ViewerSession, compile_frame_plan, compute_ideal_2d_lod,
};
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use uuid::Uuid;

fn build_aniso_3lod_pkg(dir: &Path) -> std::path::PathBuf {
    let dest = dir.join("aniso_3lod.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Aniso3Lod".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [256, 256, 192],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.25, 0.25, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [256, 256, 192],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [128, 128, 192],
                scale_xyz: [2, 2, 1],
            },
            LevelInfo {
                dimensions_xyz: [64, 64, 96],
                scale_xyz: [4, 4, 2],
            },
        ],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [10.0, 240.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest.clone()).unwrap();
    let mut brick = vec![0u8; BRICK_PAYLOAD_VOXELS];
    for (i, v) in brick.iter_mut().enumerate() {
        *v = (20 + (i % 200)) as u8;
    }
    for (lod, lvl) in manifest.levels.iter().enumerate() {
        let g = lvl.brick_grid_xyz();
        for bz in 0..g[2] {
            for by in 0..g[1] {
                for bx in 0..g[0] {
                    writer
                        .write_brick_u8(
                            BrickKey {
                                t: 0,
                                c: 0,
                                lod: lod as u32,
                                bx,
                                by,
                                bz,
                            },
                            &brick,
                        )
                        .unwrap();
                }
            }
        }
    }
    let hist = vec![1u64; 256];
    writer.finish(&[hist], true).unwrap()
}

#[test]
fn sections_3d_only_plan_render_and_pick_visible_layout_slices() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_4d_series_pkg(dir.path(), 1);
    let reader = PackageReader::open(&pkg).unwrap();

    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, 32 * 1024 * 1024).unwrap();
    let targets = [
        OffscreenTarget::new(gpu, 128, 128, false).unwrap(),
        OffscreenTarget::new(gpu, 128, 128, false).unwrap(),
        OffscreenTarget::new(gpu, 128, 128, false).unwrap(),
        OffscreenTarget::new(gpu, 128, 128, true).unwrap(),
    ];
    let trefs = [&targets[0], &targets[1], &targets[2], &targets[3]];
    let full_vps = PanelViewports {
        xy: [128, 128],
        xz: [128, 128],
        yz: [128, 128],
        vol3d: [128, 128],
    };

    session.dispatch(ViewerCommand::SetShowSlicePlanes3D(true));

    for (layout, expected_slices, expected_rendered) in [
        (
            LayoutMode::Xy3D,
            [true, false, false],
            [true, false, false, true],
        ),
        (
            LayoutMode::Xz3D,
            [false, true, false],
            [false, true, false, true],
        ),
        (
            LayoutMode::Yz3D,
            [false, false, true],
            [false, false, true, true],
        ),
        (
            LayoutMode::Volume3D,
            [false, false, false],
            [false, false, false, true],
        ),
        (
            LayoutMode::FourPanelRight,
            [true, true, true],
            [true, true, true, true],
        ),
    ] {
        session.dispatch(ViewerCommand::SetLayout(layout));
        let plan = compile_frame_plan(
            &reader,
            session.state(),
            FramePlanOptions {
                viewports: full_vps,
                atlas_slot_capacity: 512,
                is_playing: false,
                quality_preference: true,
                horizon_frames: 1,
                timepoint: 0,
                previous_volume_lod: None,
            },
        );
        assert_eq!(
            plan.slice_visible, expected_slices,
            "plan.slice_visible mismatch for {layout:?}"
        );
        for (i, vis) in expected_slices.iter().enumerate() {
            if !vis {
                assert!(
                    plan.slice_bricks[i].is_empty(),
                    "hidden slice {i} must have zero planned bricks in {layout:?}"
                );
            }
        }

        let mut rendered_ever = [false; 4];
        let mut settled_repaint = true;
        for _ in 0..40 {
            let r = session.update_and_render(
                gpu,
                &mut renderer,
                trefs,
                full_vps,
                Instant::now(),
                Duration::from_millis(8),
            );
            for (ever, &now_r) in rendered_ever.iter_mut().zip(r.rendered_panels.iter()) {
                *ever |= now_r;
            }
            settled_repaint = r.needs_repaint;
            if !r.needs_repaint {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            rendered_ever, expected_rendered,
            "rendered_panels mismatch for {layout:?}"
        );
        assert!(
            !settled_repaint,
            "hidden dirty panels must not block settling in {layout:?}"
        );
    }

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    session.dispatch(ViewerCommand::Snap3DAxis(AxisSnap::PosY));
    for c in 0..session.state().channels.len() {
        session.dispatch(ViewerCommand::SetChannelVisible {
            ch: c,
            visible: false,
        });
    }
    let _ = session.update_and_render(
        gpu,
        &mut renderer,
        trefs,
        full_vps,
        Instant::now(),
        Duration::from_millis(8),
    );
    let pick_4p = session.pick_panel(PanelKind::Volume3D, 64.0, 48.0, [128, 128]);
    assert!(
        pick_4p.hit,
        "4-panel with Sections must pick face-on XZ plane when viewing along Y"
    );

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Xy3D));
    let _ = session.update_and_render(
        gpu,
        &mut renderer,
        trefs,
        full_vps,
        Instant::now(),
        Duration::from_millis(8),
    );
    let pick_xy3d = session.pick_panel(PanelKind::Volume3D, 64.0, 48.0, [128, 128]);
    assert!(
        !pick_xy3d.hit,
        "XY+3D with Sections must NOT pick hidden XZ/YZ planes"
    );
    session.close_clean();

    let mb_pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let mb_reader = PackageReader::open(&mb_pkg).unwrap();
    let mut mb_session = ViewerSession::open(&mb_pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut mb_renderer =
        VolumeRenderer::new(gpu, mb_session.manifest().intensity_type, 64 * 1024 * 1024).unwrap();
    mb_session.dispatch(ViewerCommand::SetShowSlicePlanes3D(true));
    mb_session.dispatch(ViewerCommand::SetLayout(LayoutMode::Xy3D));
    for _ in 0..80 {
        let r = mb_session.update_and_render(
            gpu,
            &mut mb_renderer,
            trefs,
            full_vps,
            Instant::now(),
            Duration::from_millis(8),
        );
        if !r.needs_repaint {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    mb_session.dispatch(ViewerCommand::SetLayout(LayoutMode::Xz3D));
    let mut settled = false;
    for _ in 0..80 {
        let r = mb_session.update_and_render(
            gpu,
            &mut mb_renderer,
            trefs,
            full_vps,
            Instant::now(),
            Duration::from_millis(8),
        );
        if !r.needs_repaint {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(settled, "multibrick Xy3D -> Xz3D must settle cleanly");
    let xz_plan = compile_frame_plan(
        &mb_reader,
        mb_session.state(),
        FramePlanOptions {
            viewports: full_vps,
            atlas_slot_capacity: mb_renderer.atlas().layout().capacity(),
            is_playing: false,
            quality_preference: true,
            horizon_frames: 1,
            timepoint: 0,
            previous_volume_lod: None,
        },
    );
    for &k in &xz_plan.slice_bricks[1] {
        assert!(
            mb_renderer
                .page_table()
                .lookup_cpu(k.bx, k.by, k.bz, k.c, k.lod)
                .is_some(),
            "multibrick Xz3D must publish newly-revealed XZ brick {k:?} into GPU page table"
        );
    }
    mb_session.close_clean();
}

#[test]
fn xy_only_allocates_zero_3d_resources_and_2d_first_leftover_3d_never_deadlocks() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_aniso_3lod_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();

    let xz_zoomed_out = SlicePlane::orthogonal_xz(DVec3::new(32.0, 32.0, 64.0), 64.0, [200, 200]);
    assert_eq!(
        compute_ideal_2d_lod(reader.manifest(), &[xz_zoomed_out]),
        1,
        "anisotropic XZ plane at 0.64 um/px must allow L1 since Z scale_xyz == 1"
    );

    let xy_zoomed_in = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 64.0), 32.0, [256, 256]);
    assert_eq!(
        compute_ideal_2d_lod(reader.manifest(), &[xy_zoomed_in]),
        0,
        "zoomed-in XY plane at 0.25 um/px must demand L0"
    );

    let zero_vp = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 64.0), 32.0, [0, 0]);
    assert_eq!(
        compute_ideal_2d_lod(reader.manifest(), &[zero_vp]),
        0,
        "zero-viewport slice plane must default to 0, not max_lod"
    );

    let rot_tiny = DQuat::from_rotation_x(0.5_f64.to_radians());
    let xy_tilted = SlicePlane {
        origin_world: DVec3::new(32.0, 32.0, 64.0),
        u_axis: rot_tiny * DVec3::X,
        v_axis: rot_tiny * DVec3::Y,
        half_extent_uv: [96.0, 96.0],
        viewport: [160, 160],
    };
    assert_eq!(
        compute_ideal_2d_lod(reader.manifest(), &[xy_tilted]),
        2,
        "tiny 0.5 deg oblique tilt must remain smooth and pick L2 at 1.2 um/px"
    );

    let budgets = MemoryBudgets {
        ram_bytes: 128 * 1024 * 1024,
        vram_bytes: 10 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, budgets.vram_bytes).unwrap();
    let cap = renderer.atlas().layout().capacity();
    assert!(
        (20..40).contains(&cap),
        "expected tight U8 atlas capacity in [20, 40), got {cap}"
    );

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Xy));
    let xy_only_vps = PanelViewports {
        xy: [256, 256],
        xz: [0, 0],
        yz: [0, 0],
        vol3d: [0, 0],
    };
    let plan_xy = compile_frame_plan(
        &reader,
        session.state(),
        FramePlanOptions {
            viewports: xy_only_vps,
            atlas_slot_capacity: cap,
            is_playing: false,
            quality_preference: true,
            horizon_frames: 1,
            timepoint: 0,
            previous_volume_lod: None,
        },
    );
    assert!(!plan_xy.show_3d);
    assert!(plan_xy.volume_bricks.is_empty());
    assert!(plan_xy.tail_levels.is_empty());
    assert!(plan_xy.tail_floor.is_none());
    assert_eq!(plan_xy.slice_lods[0], 0);
    assert_eq!(plan_xy.slice_bricks[0].len(), 16);
    assert_eq!(plan_xy.coarse_lod, Some(1));
    assert_eq!(
        plan_xy.coarse_bricks.len(),
        4,
        "XY-only coarse fallback at L1 must include only the 4 slice-intersecting bricks (not 12 full-volume L1 bricks)"
    );

    let seg_ch = session.annotations_mut().create_seg_channel("Seg").unwrap();
    session.annotations_mut().select_seg_channel(seg_ch.id);
    let t_xy = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 256, 256, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];

    let mut settled_xy = None;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            xy_only_vps,
            Instant::now(),
            Duration::from_millis(20),
        );
        if !rep.needs_repaint && rep.residency.missing_active == 0 {
            settled_xy = Some(rep);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rep_xy = settled_xy.expect("XY-only must settle cleanly");
    assert_eq!(rep_xy.slice_lods[0], 0);
    assert_eq!(rep_xy.seg_label_lods, Some((Some(0), None)));
    assert!(
        renderer.atlas().resident_count()
            <= plan_xy.slice_bricks[0].len() + plan_xy.coarse_bricks.len(),
        "XY-only must allocate only slice L0 + slice-only coarse bricks, got {}",
        renderer.atlas().resident_count()
    );
    let (pt_l0, pt_l1) = crate::page_table_lod_counts(&renderer);
    assert_eq!(pt_l0, 16);
    assert_eq!(pt_l1, 0);

    session.dispatch(ViewerCommand::SetSliceCursor(DVec3::new(32.0, 32.0, 10.0)));
    let mut settled_z0 = false;
    for _ in 0..120 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            xy_only_vps,
            Instant::now(),
            Duration::from_nanos(1),
        );
        if !rep.needs_repaint && rep.residency.missing_active == 0 {
            settled_z0 = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        settled_z0,
        "XY-only at z=10 with 1-brick budget must settle"
    );

    session.dispatch(ViewerCommand::SetSliceCursor(DVec3::new(32.0, 32.0, 150.0)));
    let mut settled_z1 = false;
    for _ in 0..120 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            xy_only_vps,
            Instant::now(),
            Duration::from_nanos(1),
        );
        if !rep.needs_repaint && rep.residency.missing_active == 0 {
            settled_z1 = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        settled_z1,
        "scrolling Z at same timepoint under tight VRAM with 1-brick budget must never stall"
    );

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Xy3D));
    let xy3d_vps = PanelViewports {
        xy: [256, 256],
        xz: [0, 0],
        yz: [0, 0],
        vol3d: [256, 256],
    };
    let mut settled_xy3d = None;
    for _ in 0..120 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            xy3d_vps,
            Instant::now(),
            Duration::from_nanos(1),
        );
        if !rep.needs_repaint && rep.residency.missing_active == 0 {
            settled_xy3d = Some(rep);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rep_xy3d =
        settled_xy3d.expect("XY+3D under tight VRAM + 1-brick budget must never livelock");
    assert_eq!(rep_xy3d.slice_lods[0], 0);
    assert!(rep_xy3d.volume_lod >= 1);

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    let vol_only_vps = PanelViewports {
        xy: [0, 0],
        xz: [0, 0],
        yz: [0, 0],
        vol3d: [256, 256],
    };
    let mut settled_3d = None;
    for _ in 0..120 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vol_only_vps,
            Instant::now(),
            Duration::from_millis(20),
        );
        if !rep.needs_repaint && rep.residency.missing_active == 0 {
            settled_3d = Some(rep);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rep_3d = settled_3d.expect("3D-only must settle cleanly");
    assert_eq!(
        rep_3d.seg_label_lods,
        Some((None, Some(rep_3d.volume_lod))),
        "3D-only must not allocate 2D segmentation label LOD"
    );

    session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    let four_vps = PanelViewports {
        xy: [256, 256],
        xz: [256, 256],
        yz: [256, 256],
        vol3d: [256, 256],
    };
    let plan_4p_tight = compile_frame_plan(
        &reader,
        session.state(),
        FramePlanOptions {
            viewports: four_vps,
            atlas_slot_capacity: 12,
            is_playing: false,
            quality_preference: true,
            horizon_frames: 1,
            timepoint: 0,
            previous_volume_lod: None,
        },
    );
    assert_eq!(plan_4p_tight.slice_lods[0], plan_4p_tight.slice_lods[1]);
    assert_eq!(plan_4p_tight.slice_lods[1], plan_4p_tight.slice_lods[2]);
    assert!(plan_4p_tight.slice_lods[0] >= 1);
    assert!(plan_4p_tight.slice_non_const_slots < 12);
    session.close_clean();
}
