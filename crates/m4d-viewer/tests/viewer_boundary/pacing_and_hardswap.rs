use crate::shared_gpu;
use glam::DVec3;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_render::{OffscreenTarget, VolumeRenderer};
use m4d_testkit::packages::build_4d_series_pkg;
use m4d_viewer::{
    LayoutMode, MemoryBudgets, PanelKind, PanelViewports, PlaybackPhase, StereoResidencyInput,
    ViewerCommand, ViewerSession,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use uuid::Uuid;

fn build_single_level_multibrick_pkg(
    root: &Path,
    name: &str,
    timepoints: u32,
    bricks_x: u32,
) -> std::path::PathBuf {
    let dest = root.join(format!("{name}.m4d"));
    let dims = [bricks_x * BRICK_CORE_DIM, BRICK_CORE_DIM, BRICK_CORE_DIM];
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: name.to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: timepoints,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: dims,
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut payload = vec![80u8; BRICK_PAYLOAD_VOXELS];
    for t in 0..timepoints {
        let base = if t == 0 { 120u8 } else { 220u8 };
        payload.fill(base);
        payload[0] = base.saturating_add(15);
        for bx in 0..bricks_x {
            payload[1] = (bx as u8).saturating_add(1);
            writer
                .write_brick_u8(
                    BrickKey {
                        t,
                        c: 0,
                        lod: 0,
                        bx,
                        by: 0,
                        bz: 0,
                    },
                    &payload,
                )
                .unwrap();
        }
    }
    let hist = vec![1u64; IntensityType::U8.histogram_bins()];
    writer.finish(&[hist], true).unwrap()
}

fn any_lit_pixel(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4)
        .any(|p| p[0] > 20 || p[1] > 20 || p[2] > 20)
}

#[test]
fn playback_motion_and_pulse_waits_are_exact_and_warm_playback_does_not_spin() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_series_pkg(dir.path(), 3);
    let gpu = shared_gpu();
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 128 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_cb = Arc::clone(&wakes);
    session.set_wakeup(Some(Arc::new(move || {
        wakes_cb.fetch_add(1, Ordering::SeqCst);
    })));
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 128, 128, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [128, 128],
    };

    let mut now = Instant::now();
    let mut settled = false;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        if !rep.needs_repaint && !rep.immediate_repaint && rep.has_published {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(settled);
    assert!(wakes.load(Ordering::SeqCst) > 0);

    session.dispatch(ViewerCommand::Zoom3D { factor: 0.9 });
    let mw = session.motion_settle_wait(Instant::now()).unwrap();
    assert!(mw <= Duration::from_millis(80));
    assert_eq!(
        session.motion_settle_wait(Instant::now() + Duration::from_millis(200)),
        Some(Duration::ZERO)
    );
    session.dispatch(ViewerCommand::SetInteracting(false));

    let tr_ch = session
        .annotations_mut()
        .create_track_channel("PulseExact")
        .unwrap();
    let rec = session
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(tr_ch.id, Some("P"), None)
        .unwrap();
    session.annotations_mut().active_track_id = Some(rec.id);
    let pw = session.track_pulse_wait(now).unwrap();
    assert!(pw <= Duration::from_millis(66));
    assert_eq!(session.track_pulse_wait(now + pw), Some(Duration::ZERO));
    session.annotations_mut().active_track_id = None;

    session.playback_mut().set_fps(2.0, 0, now);
    session.playback_mut().play(0, now);
    let mut advancing = false;
    let mut last_rep = None;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        last_rep = Some(rep.clone());
        if rep.playback_phase == PlaybackPhase::Advancing && !rep.residency_pending {
            advancing = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rep = last_rep.unwrap();
    assert!(advancing);
    assert!(!rep.immediate_repaint);
    assert!(!rep.needs_repaint);
    let wait = session.playback().next_frame_wait(now).unwrap();
    assert!(wait > Duration::from_millis(100));
    now += wait;
    assert_eq!(
        session.playback().next_frame_wait(now),
        Some(Duration::ZERO)
    );
    session.close_clean();

    let pkg_multi = build_single_level_multibrick_pkg(dir.path(), "upload_budget_wake", 1, 6);
    let mut sess_m = ViewerSession::open(&pkg_multi, budgets).unwrap();
    let mut ren_m =
        VolumeRenderer::new(gpu, sess_m.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let mut saw_budget_immediate = false;
    let mut settled_m = false;
    for _ in 0..80 {
        let rep =
            sess_m.update_and_render(gpu, &mut ren_m, targets, vps, now, Duration::from_nanos(1));
        if rep.residency.uploaded_this_tick > 0 && rep.residency.missing_active > 0 {
            assert!(rep.immediate_repaint);
            saw_budget_immediate = true;
        }
        if rep.has_published && !rep.immediate_repaint && !rep.residency_pending {
            settled_m = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(saw_budget_immediate && settled_m);
    sess_m.close_clean();
}

#[test]
fn hardswap_holds_published_pixels_on_desktop_and_reports_unpublished_in_stereo() {
    let dir = tempdir().unwrap();
    let gpu = shared_gpu();
    let brick_bytes = IntensityType::U8.payload_bytes() as u64;
    let tiny_vram = brick_bytes * 16;
    let probe = VolumeRenderer::new(gpu, IntensityType::U8, tiny_vram).unwrap();
    let cap = probe.atlas().layout().capacity();
    drop(probe);
    assert!((8..=64).contains(&cap), "unexpected atlas capacity {cap}");

    let pkg = build_single_level_multibrick_pkg(dir.path(), "hardswap_2t", 2, cap as u32);
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: tiny_vram,
    };

    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
    session.dispatch(ViewerCommand::SetShowSlicePlanes3D(true));
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let mut t_3d = OffscreenTarget::new(gpu, 128, 128, true).unwrap();
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [128, 128],
    };

    let now = Instant::now();
    session.playback_mut().set_fps(1.0, 0, now);
    session.playback_mut().set_cache_ahead(1);
    session.playback_mut().play(0, now);
    let mut t1_ram_warm = false;
    for _ in 0..120 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            [&t_xy, &t_xz, &t_yz, &t_3d],
            vps,
            now,
            Duration::from_millis(50),
        );
        if rep.has_published && rep.displayed_timepoint == 0 && !rep.residency_pending {
            t1_ram_warm = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(t1_ram_warm);
    let t0_rgba = t_3d.read_rgba8(gpu).unwrap();
    assert!(any_lit_pixel(&t0_rgba));

    session.playback_mut().pause();
    session.dispatch(ViewerCommand::SetTimepoint(1));
    let swap_rep = session.update_and_render(
        gpu,
        &mut renderer,
        [&t_xy, &t_xz, &t_yz, &t_3d],
        vps,
        now,
        Duration::from_nanos(1),
    );
    assert!(!swap_rep.has_published);
    assert!(!swap_rep.rendered_panels[PanelKind::Xy.index()]);
    assert!(!swap_rep.rendered_panels[PanelKind::Volume3D.index()]);
    assert!(swap_rep.immediate_repaint);
    let held_rgba = t_3d.read_rgba8(gpu).unwrap();
    assert_eq!(held_rgba, t0_rgba);

    t_3d.ensure_size(gpu, 96, 96).unwrap();
    let vps_resized = PanelViewports {
        vol3d: [96, 96],
        ..vps
    };
    let fresh_target_rep = session.update_and_render(
        gpu,
        &mut renderer,
        [&t_xy, &t_xz, &t_yz, &t_3d],
        vps_resized,
        now,
        Duration::from_nanos(1),
    );
    assert!(!fresh_target_rep.has_published);
    assert!(!fresh_target_rep.rendered_panels[PanelKind::Xy.index()]);
    assert!(fresh_target_rep.rendered_panels[PanelKind::Volume3D.index()]);
    let resized_rgba = t_3d.read_rgba8(gpu).unwrap();
    assert!(
        !any_lit_pixel(&resized_rgba),
        "blank Volume3D resize during HardSwap must not draw held slice quads"
    );

    let mut settled_t1 = false;
    for _ in 0..80 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            [&t_xy, &t_xz, &t_yz, &t_3d],
            vps_resized,
            now,
            Duration::from_millis(50),
        );
        if rep.has_published && rep.displayed_timepoint == 1 && !rep.residency_pending {
            settled_t1 = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(settled_t1);
    assert!(any_lit_pixel(&t_3d.read_rgba8(gpu).unwrap()));
    session.close_clean();

    let mut s_sess = ViewerSession::open(&pkg, budgets).unwrap();
    let mut s_ren =
        VolumeRenderer::new(gpu, s_sess.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let view = s_sess.state().camera.to_camera_view([128, 128]);
    s_sess.playback_mut().set_fps(1.0, 0, now);
    s_sess.playback_mut().set_cache_ahead(1);
    s_sess.playback_mut().play(0, now);
    let mut s_warm = false;
    for _ in 0..120 {
        let rep = s_sess.step_stereo_residency(
            gpu,
            &mut s_ren,
            &StereoResidencyInput {
                eye_views: [&view, &view],
                vr_slice_plane: None,
                defer_tail_upload: false,
                now,
                upload_budget: Duration::from_millis(50),
            },
        );
        if rep.has_published
            && rep.displayed_timepoint == 0
            && rep.playback_phase == PlaybackPhase::Advancing
            && rep.residency.in_flight == 0
            && rep.residency.missing_active == 0
        {
            s_warm = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(s_warm);
    s_sess.playback_mut().pause();
    s_sess.dispatch(ViewerCommand::SetTimepoint(1));
    let s_swap = s_sess.step_stereo_residency(
        gpu,
        &mut s_ren,
        &StereoResidencyInput {
            eye_views: [&view, &view],
            vr_slice_plane: None,
            defer_tail_upload: false,
            now,
            upload_budget: Duration::from_nanos(1),
        },
    );
    assert!(!s_swap.has_published);
    assert!(s_swap.has_pending_work);
    let mut s_settled = false;
    for _ in 0..80 {
        let rep = s_sess.step_stereo_residency(
            gpu,
            &mut s_ren,
            &StereoResidencyInput {
                eye_views: [&view, &view],
                vr_slice_plane: None,
                defer_tail_upload: false,
                now,
                upload_budget: Duration::from_millis(50),
            },
        );
        if rep.has_published && rep.displayed_timepoint == 1 {
            s_settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(s_settled);
    s_sess.close_clean();
}

#[test]
fn single_timepoint_retry_failed_bricks_recovers_after_shard_restored() {
    let dir = tempdir().unwrap();
    let pkg = build_single_level_multibrick_pkg(dir.path(), "retry_1t", 1, 2);
    let shard_path = pkg.join("shards").join("s000000.bin");
    let orig_bytes = std::fs::read(&shard_path).unwrap();
    let mut corrupt = orig_bytes.clone();
    for b in corrupt.iter_mut() {
        *b ^= 0xFF;
    }
    std::fs::write(&shard_path, &corrupt).unwrap();

    let gpu = shared_gpu();
    let budgets = MemoryBudgets {
        ram_bytes: 128 * 1024 * 1024,
        vram_bytes: 64 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    session.dispatch(ViewerCommand::SetShowBoundingBox(false));
    session.dispatch(ViewerCommand::SetShowAxes(false));
    session.dispatch(ViewerCommand::SetShowSlicePlanes3D(false));
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 128, 128, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 128, 128, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [128, 128],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [128, 128],
    };
    let now = Instant::now();
    let mut failed_rep = None;
    for _ in 0..60 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(20),
        );
        if !rep.needs_repaint && rep.residency.in_flight == 0 {
            failed_rep = Some(rep);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rep = failed_rep.unwrap();
    assert!(rep.residency.failed_bricks > 0);
    assert!(session.last_decode_error().is_some());
    assert!(!any_lit_pixel(&t_3d.read_rgba8(gpu).unwrap()));

    assert!(session.retry_failed_bricks() > 0);
    let mut still_failed = None;
    for _ in 0..60 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(20),
        );
        if !rep.needs_repaint && rep.residency.in_flight == 0 {
            still_failed = Some(rep);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let sf = still_failed.unwrap();
    assert!(sf.residency.failed_bricks > 0);
    assert!(session.last_decode_error().is_some());

    std::fs::write(&shard_path, &orig_bytes).unwrap();
    assert!(session.retry_failed_bricks() > 0);
    assert!(session.last_decode_error().is_none());

    let mut recovered = None;
    for _ in 0..60 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(20),
        );
        if rep.has_published && !rep.needs_repaint && rep.residency.in_flight == 0 {
            recovered = Some(rep);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let rec = recovered.unwrap();
    assert_eq!(rec.residency.failed_bricks, 0);
    assert!(session.last_decode_error().is_none());
    assert!(any_lit_pixel(&t_3d.read_rgba8(gpu).unwrap()));
    session.close_clean();
}

#[test]
fn ram_cached_horizon_uploads_immediately_after_advance_and_hardswap_renders_before_skipping() {
    let dir = tempdir().unwrap();
    let gpu = shared_gpu();
    let brick_bytes = IntensityType::U8.payload_bytes() as u64;
    let tiny_vram = brick_bytes * 16;
    let probe = VolumeRenderer::new(gpu, IntensityType::U8, tiny_vram).unwrap();
    let cap = probe.atlas().layout().capacity();
    drop(probe);
    assert!(cap >= 8, "unexpected atlas capacity {cap}");

    let bricks_part_a = ((cap * 2) / 5).max(1) as u32;
    assert!((bricks_part_a as usize) * 2 <= (cap * 9) / 10);
    assert!((bricks_part_a as usize) * 3 > (cap * 9) / 10);
    let pkg_a = build_single_level_multibrick_pkg(dir.path(), "ram_horizon_a", 4, bricks_part_a);
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: tiny_vram,
    };
    let mut sess_a = ViewerSession::open(&pkg_a, budgets).unwrap();
    sess_a.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    let mut ren_a = VolumeRenderer::new(gpu, IntensityType::U8, tiny_vram).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 128, 128, true).unwrap();
    let trefs = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [128, 128],
    };

    let mut now = Instant::now();
    sess_a.playback_mut().set_cache_ahead(2);
    sess_a.playback_mut().set_fps(10.0, 0, now);
    sess_a.playback_mut().play(0, now);
    let mut warm_a = false;
    for _ in 0..120 {
        let rep =
            sess_a.update_and_render(gpu, &mut ren_a, trefs, vps, now, Duration::from_millis(50));
        if rep.playback_phase == PlaybackPhase::Advancing
            && rep.residency.in_flight == 0
            && !rep.immediate_repaint
            && !rep.residency_pending
        {
            warm_a = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(warm_a, "part A must settle into Advancing with t=2 in RAM");

    now += Duration::from_millis(120);
    let adv_rep =
        sess_a.update_and_render(gpu, &mut ren_a, trefs, vps, now, Duration::from_millis(50));
    assert_eq!(sess_a.state().timepoint, 1);
    assert_eq!(adv_rep.displayed_timepoint, 1);
    assert!(
        adv_rep.immediate_repaint,
        "advancing when RAM-cached t=2 fits GPU horizon must schedule immediate upload tick instead of sleeping"
    );

    let mut settled_after = false;
    for _ in 0..40 {
        let rep =
            sess_a.update_and_render(gpu, &mut ren_a, trefs, vps, now, Duration::from_millis(50));
        if !rep.immediate_repaint && !rep.residency_pending {
            settled_after = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        settled_after,
        "after staging RAM-cached horizon frame t=2, playback must sleep with zero Mailbox spin"
    );
    sess_a.close_clean();

    let pkg_b = build_single_level_multibrick_pkg(dir.path(), "hardswap_noskip_b", 3, cap as u32);
    let mut sess_b = ViewerSession::open(&pkg_b, budgets).unwrap();
    sess_b.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    let mut ren_b = VolumeRenderer::new(gpu, IntensityType::U8, tiny_vram).unwrap();
    let mut now_b = Instant::now();
    sess_b.playback_mut().set_cache_ahead(1);
    sess_b.playback_mut().set_fps(10.0, 0, now_b);
    sess_b.playback_mut().play(0, now_b);
    let mut warm_b = false;
    for _ in 0..120 {
        let rep = sess_b.update_and_render(
            gpu,
            &mut ren_b,
            trefs,
            vps,
            now_b,
            Duration::from_millis(50),
        );
        if rep.playback_phase == PlaybackPhase::Advancing && rep.residency.in_flight == 0 {
            warm_b = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(warm_b);

    now_b += Duration::from_millis(120);
    let rep_start_t1 =
        sess_b.update_and_render(gpu, &mut ren_b, trefs, vps, now_b, Duration::from_nanos(1));
    assert_eq!(sess_b.state().timepoint, 1);
    assert_eq!(rep_start_t1.displayed_timepoint, 0);

    let mut committed_t1_rendered = false;
    for _ in 0..200 {
        now_b += Duration::from_millis(25);
        let rep =
            sess_b.update_and_render(gpu, &mut ren_b, trefs, vps, now_b, Duration::from_nanos(1));
        if rep.has_published && rep.displayed_timepoint == 1 {
            assert_eq!(
                sess_b.state().timepoint,
                1,
                "t=1 must not be skipped on the exact tick it first publishes"
            );
            assert!(
                rep.rendered_panels[PanelKind::Volume3D.index()],
                "t=1 must render to the 3D panel before playback advances to t=2"
            );
            committed_t1_rendered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(committed_t1_rendered);

    let mut advanced_to_t2 = false;
    for _ in 0..60 {
        now_b += Duration::from_millis(120);
        let rep = sess_b.update_and_render(
            gpu,
            &mut ren_b,
            trefs,
            vps,
            now_b,
            Duration::from_millis(50),
        );
        if sess_b.state().timepoint == 2 && rep.displayed_timepoint == 2 && rep.has_published {
            advanced_to_t2 = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        advanced_to_t2,
        "last_settled must not deadlock playback after committing t=1"
    );
    sess_b.close_clean();
}

#[test]
fn undo_tracks_reconciles_selection_blocks_during_drag_and_seg_commit_error_resyncs() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_series_pkg(dir.path(), 2);
    let gpu = shared_gpu();
    let budgets = MemoryBudgets {
        ram_bytes: 128 * 1024 * 1024,
        vram_bytes: 64 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&pkg, budgets).unwrap();
    session.dispatch(ViewerCommand::SetShowBoundingBox(false));
    session.dispatch(ViewerCommand::SetShowAxes(false));
    session.dispatch(ViewerCommand::SetShowSlicePlanes3D(false));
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

    let ch = session
        .annotations_mut()
        .create_track_channel("UndoTr")
        .unwrap();
    let tid = session
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(ch.id, Some("T1"), None)
        .unwrap()
        .id;
    session.annotations_mut().active_track_id = Some(tid);
    session.annotations_mut().hovered_track_id = Some(tid);
    let now = Instant::now();
    assert!(session.track_pulse_wait(now).is_some());

    session.annotations_mut().drag_track_override = Some((tid, 0, DVec3::new(1.0, 2.0, 3.0)));
    assert!(!session.annotations_mut().undo_tracks().unwrap());
    assert_eq!(session.annotations().active_track_id, Some(tid));
    session.annotations_mut().drag_track_override = None;

    assert!(session.annotations_mut().undo_tracks().unwrap());
    assert_eq!(session.annotations().active_track_id, None);
    assert_eq!(session.annotations().hovered_track_id, None);
    assert!(session.track_pulse_wait(now).is_none());

    assert!(session.annotations_mut().redo_tracks().unwrap());
    let seg_ch = session
        .annotations_mut()
        .create_seg_channel("ErrSync")
        .unwrap();
    session
        .annotations_mut()
        .set_seg_channel_style(seg_ch.id, true, 1.0)
        .unwrap();
    session.annotations_mut().brush_radius = 12.0;
    let dims = session.manifest().dimensions_xyz;
    let center = [
        f64::from(dims[0]) * 0.5,
        f64::from(dims[1]) * 0.5,
        f64::from(dims[2]) * 0.5,
    ];
    let started = session
        .annotations_mut()
        .begin_seg_stroke(PanelKind::Xy, 0, center, false, glam::DQuat::IDENTITY, None)
        .unwrap();
    assert!(started);
    let _ = session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        now,
        Duration::from_millis(50),
    );
    let preview_lit = renderer
        .label_atlas()
        .page_table()
        .entries()
        .iter()
        .filter(|e| e.flags != m4d_render::ENTRY_EMPTY)
        .count();
    assert!(preview_lit > 0);
    session
        .annotations_mut()
        .seg_mut()
        .unwrap()
        .delete_channel(seg_ch.id)
        .unwrap();
    assert!(session.annotations_mut().finish_seg_stroke(false).is_err());
    let _ = session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        now,
        Duration::from_millis(50),
    );
    let after_lit = renderer
        .label_atlas()
        .page_table()
        .entries()
        .iter()
        .filter(|e| e.flags != m4d_render::ENTRY_EMPTY)
        .count();
    assert_eq!(
        after_lit, 0,
        "failed finish_seg_stroke must trigger full_sync_needed to clear uncommitted preview voxels"
    );
    session.close_clean();
}
