use crate::shared_gpu;
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_render::{OffscreenTarget, VolumeRenderer};
use m4d_testkit::packages::build_4d_2lod_multibrick_pkg;
use m4d_viewer::{
    LayoutMode, MemoryBudgets, PanelKind, PanelViewports, ViewerCommand, ViewerSession,
};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use uuid::Uuid;

#[test]
fn resident_tail_avoids_reloads_and_sparse_labels_never_bleed_into_empty_chunks() {
    let dir = tempdir().unwrap();
    let pkg_dir = build_4d_2lod_multibrick_pkg(dir.path());
    let gpu = shared_gpu();

    let mut session = ViewerSession::open(&pkg_dir, MemoryBudgets::auto_detect()).unwrap();
    let mut renderer = VolumeRenderer::new(
        gpu,
        session.manifest().intensity_type,
        session.state().budgets.vram_bytes,
    )
    .unwrap();

    let t_xy = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 512, 512, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [256, 256],
        xz: [256, 256],
        yz: [256, 256],
        vol3d: [512, 512],
    };

    let now = Instant::now();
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
        if !rep.needs_repaint && rep.resident_volume_lod == Some(0) {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(settled);

    let mut reload_ops = 0usize;
    for cmd in [
        ViewerCommand::Zoom3D { factor: 10.0 },
        ViewerCommand::Zoom3D { factor: 0.1 },
        ViewerCommand::SetLayout(LayoutMode::Volume3D),
        ViewerCommand::SetLayout(LayoutMode::FourPanelRight),
    ] {
        session.dispatch(cmd);
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            now,
            Duration::from_millis(50),
        );
        reload_ops += rep.residency.decoded_this_tick + rep.residency.uploaded_this_tick;
    }
    assert_eq!(reload_ops, 0);

    session.dispatch(ViewerCommand::SetChannelVisible {
        ch: 0,
        visible: false,
    });
    session.dispatch(ViewerCommand::SetChannelVisible {
        ch: 1,
        visible: false,
    });
    session.dispatch(ViewerCommand::SetSliceCursor(DVec3::new(32.5, 32.5, 32.5)));
    let ch = session
        .annotations_mut()
        .create_seg_channel("SparseTest")
        .unwrap();
    let mut red = session
        .annotations_mut()
        .allocate_label(Some("Red"))
        .unwrap();
    red.color_srgb = [1.0, 0.0, 0.0];
    session.annotations_mut().update_label(&red).unwrap();
    session
        .annotations_mut()
        .set_seg_channel_style(ch.id, true, 1.0)
        .unwrap();
    session.annotations_mut().brush_radius = 12.0;
    session.annotations_mut().brush_3d = true;
    session
        .annotations_mut()
        .begin_seg_stroke(
            PanelKind::Xy,
            0,
            [32.0, 32.0, 32.0],
            false,
            DQuat::IDENTITY,
            None,
        )
        .unwrap();
    session.annotations_mut().finish_seg_stroke(false).unwrap();
    session.mark_all_dirty();

    let rep_lbl = session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        now,
        Duration::from_millis(50),
    );
    assert_eq!(rep_lbl.seg_label_lods, Some((Some(0), Some(0))));

    let xy_px = t_xy.read_rgba8(gpu).unwrap();
    let plane_xy = session.state().slices.to_slice_plane(PanelKind::Xy, vps.xy);
    let sample_xy = |vox: DVec3| -> [u8; 4] {
        let w = m4d_format::voxel_to_physical(session.manifest(), vox);
        let rel = w - plane_xy.origin_world;
        let u = rel.dot(plane_xy.u_axis) / plane_xy.half_extent_uv[0];
        let v = rel.dot(plane_xy.v_axis) / plane_xy.half_extent_uv[1];
        let px = ((u * 0.5 + 0.5) * f64::from(vps.xy[0])).floor() as usize;
        let py = ((0.5 - v * 0.5) * f64::from(vps.xy[1])).floor() as usize;
        let idx = (py * vps.xy[0] as usize + px) * 4;
        [xy_px[idx], xy_px[idx + 1], xy_px[idx + 2], xy_px[idx + 3]]
    };
    let painted = sample_xy(DVec3::new(32.5, 32.5, 32.5));
    let empty = sample_xy(DVec3::new(96.5, 32.5, 32.5));
    assert!(painted[0] > 180 && painted[1] < 40);
    assert!(empty[0] < 40 && empty[1] < 40 && empty[2] < 45);
    session.close_clean();
}

#[test]
fn multi_lod_segmentation_gpu_sync_and_hidden_intensity_3d_label_picking() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("seg_2lod.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Seg2Lod".to_string(),
        dataset_description: "2-LOD seg test".to_string(),
        dimensions_xyz: [128, 128, 128],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [128, 128, 128],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [2, 2, 2],
            },
        ],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let brick = vec![40u8; BRICK_PAYLOAD_VOXELS];
    for bz in 0..2 {
        for by in 0..2 {
            for bx in 0..2 {
                writer
                    .write_brick_u8(
                        BrickKey {
                            t: 0,
                            c: 0,
                            lod: 0,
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
    writer
        .write_brick_u8(
            BrickKey {
                t: 0,
                c: 0,
                lod: 1,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &brick,
        )
        .unwrap();
    let mut hist = vec![0u64; 256];
    hist[40] = 128 * 128 * 128;
    writer.finish(&[hist], true).unwrap();

    let gpu = shared_gpu();
    let budgets = MemoryBudgets {
        ram_bytes: 256 * 1024 * 1024,
        vram_bytes: 128 * 1024 * 1024,
    };
    let mut session = ViewerSession::open(&dest, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    session.dispatch(ViewerCommand::SetChannelVisible {
        ch: 0,
        visible: false,
    });
    assert!(session.pick_panel(PanelKind::Xy, 32.0, 32.0, [64, 64]).hit);

    let seg_ch = session
        .annotations_mut()
        .create_seg_channel("Mask")
        .unwrap();
    session.annotations_mut().brush_3d = true;
    session.annotations_mut().brush_radius = 16.0;
    assert!(
        session
            .annotations_mut()
            .begin_seg_stroke(
                PanelKind::Xy,
                0,
                [48.5, 64.5, 64.5],
                false,
                DQuat::IDENTITY,
                Some(DVec3::Z),
            )
            .unwrap()
    );
    assert!(
        session
            .annotations_mut()
            .move_seg_stroke([64.5, 64.5, 64.5])
            .unwrap()
    );
    assert!(
        session
            .annotations_mut()
            .move_seg_stroke([80.5, 64.5, 64.5])
            .unwrap()
    );
    assert!(session.annotations_mut().finish_seg_stroke(false).unwrap());
    assert_eq!(
        session
            .annotations()
            .seg()
            .unwrap()
            .undo_history()
            .undo_len(),
        1
    );

    session.annotations_mut().select_seg_channel(seg_ch.id);
    session.mark_all_dirty();

    let t_xy = OffscreenTarget::new(gpu, 128, 128, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 128, 128, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 128, 128, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [128, 128],
        xz: [128, 128],
        yz: [128, 128],
        vol3d: [64, 64],
    };
    session.dispatch(ViewerCommand::Zoom3D { factor: 2.5 });
    let rep = session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        Instant::now(),
        Duration::from_millis(50),
    );
    assert_eq!(rep.slice_lods[0], 0);
    assert_eq!(rep.volume_lod, 1);

    let c_xy = (64 * 128 + 64) * 4;
    let px_xy = t_xy.read_rgba8(gpu).unwrap();
    assert!(px_xy[c_xy].max(px_xy[c_xy + 1]).max(px_xy[c_xy + 2]) > 80);
    let c = (32 * 64 + 32) * 4;
    let px_3d = t_3d.read_rgba8(gpu).unwrap();
    assert!(px_3d[c].max(px_3d[c + 1]).max(px_3d[c + 2]) > 80);

    session.dispatch(ViewerCommand::ResetCamera);
    assert!(
        session
            .pick_panel(PanelKind::Volume3D, 32.0, 32.0, [64, 64])
            .hit
    );
    session.close_clean();
}

#[test]
fn recovered_session_marks_channels_dirty_and_preserves_recoverable_on_error() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let pkg_id = m4d_format::PackageReader::open(&pkg)
        .unwrap()
        .manifest()
        .package_identifier;
    struct Cleanup(Uuid);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for rec in m4d_annotations::AnnotationSessionDir::find_recoverable(None, self.0) {
                let _ = m4d_annotations::AnnotationSessionDir::discard(&rec);
            }
        }
    }
    let _guard = Cleanup(pkg_id);
    let budgets = MemoryBudgets::auto_detect();

    {
        let mut crashed = ViewerSession::open(&pkg, budgets).unwrap();
        let ro_ch = crashed
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .create_channel_with_mode("PackagedRO", true)
            .unwrap();
        let seg_ch = crashed
            .annotations_mut()
            .create_seg_channel("RecoveredSeg")
            .unwrap();
        assert_ne!(ro_ch.id, seg_ch.id);
        crashed.annotations_mut().select_seg_channel(seg_ch.id);
        let tracks = crashed.annotations_mut().tracks_mut().unwrap();
        let tr_ch = tracks.create_channel("RecoveredTracks").unwrap();
        let tr = tracks.create_track(tr_ch.id, Some("T1"), None).unwrap();
        tracks.set_point(tr.id, 0, [5.0, 6.0, 7.0]).unwrap();
    }

    let mut reopened = ViewerSession::open(&pkg, budgets).unwrap();
    assert_eq!(reopened.annotations().recoverable_sessions().len(), 1);
    assert!(reopened.annotations().recoverable_sessions()[0].has_segmentation);
    assert!(reopened.annotations().recoverable_sessions()[0].has_tracks);

    let rec_clone = reopened.annotations().recoverable_sessions()[0].clone();
    let held_lock = m4d_annotations::AnnotationSessionDir::recover(&rec_clone).unwrap();
    assert!(reopened.annotations_mut().recover_session(0).is_err());
    assert_eq!(reopened.annotations().recoverable_sessions().len(), 1);
    drop(held_lock);

    let tracks_db = rec_clone.dir.join("tracks.sqlite");
    let orig_tracks_bytes = std::fs::read(&tracks_db).unwrap();
    std::fs::write(&tracks_db, b"corrupt sqlite payload").unwrap();
    assert!(reopened.annotations_mut().recover_session(0).is_err());
    assert_eq!(reopened.annotations().recoverable_sessions().len(), 1);
    assert!(rec_clone.dir.exists());
    std::fs::write(&tracks_db, orig_tracks_bytes).unwrap();

    reopened.annotations_mut().recover_session(0).unwrap();
    assert!(reopened.annotations().recoverable_sessions().is_empty());
    assert!(reopened.annotations().has_unsaved_changes());
    let seg_store = reopened.annotations().seg().unwrap();
    assert!(seg_store.any_dirty());
    let seg_channels = seg_store.list_channels().unwrap();
    let ro = seg_channels.iter().find(|c| c.read_only).unwrap();
    let rw = seg_channels.iter().find(|c| !c.read_only).unwrap();
    assert!(!seg_store.is_channel_dirty(ro.id));
    assert!(seg_store.is_channel_dirty(rw.id));
    assert!(reopened.annotations().tracks().unwrap().any_dirty());

    let parked = reopened.park();
    assert!(parked.has_unsaved_changes());
    let mut resumed = ViewerSession::resume(parked, budgets)
        .unwrap_or_else(|(_, e)| panic!("resume recovered session failed: {e}"));
    assert!(resumed.annotations().has_unsaved_changes());
    resumed.close_clean();
}

#[test]
fn stroke_full_sync_fill_cancel_lod1_picking_and_selection_reconciliation() {
    let dir = tempdir().unwrap();
    let pkg_dir = build_4d_2lod_multibrick_pkg(dir.path());
    let gpu = shared_gpu();
    let budgets = MemoryBudgets::auto_detect();

    let mut session = ViewerSession::open(&pkg_dir, budgets).unwrap();
    let mut renderer = VolumeRenderer::new(
        gpu,
        session.manifest().intensity_type,
        session.state().budgets.vram_bytes,
    )
    .unwrap();

    let seg_a = session
        .annotations_mut()
        .create_seg_channel("SegA")
        .unwrap();
    let seg_b = session
        .annotations_mut()
        .create_seg_channel("SegB")
        .unwrap();
    session.annotations_mut().select_seg_channel(seg_b.id);
    session.dispatch(ViewerCommand::SetSelection(
        m4d_viewer::ChannelSelection::Segmentation(seg_b.id),
    ));
    let reader = std::sync::Arc::clone(session.reader());
    assert!(session.annotations_mut().start_fill_at(
        reader,
        &m4d_viewer::FillSeedRequest {
            source_channel: 0,
            t: 0,
            voxel: [16, 16, 16],
            iso_range: None,
            seed_ray_voxel: None,
            displayed_scale: 1.0,
        },
    ));
    assert!(session.annotations().is_seg_job_running());

    session.annotations_mut().brush_3d = true;
    session.annotations_mut().brush_radius = 10.0;
    assert!(
        session
            .annotations_mut()
            .begin_seg_stroke(
                PanelKind::Xy,
                0,
                [32.5, 32.5, 32.5],
                false,
                DQuat::IDENTITY,
                None,
            )
            .unwrap()
    );
    assert!(!session.annotations().is_seg_job_running());
    assert!(session.annotations().has_active_seg_stroke());

    session.dispatch(ViewerCommand::StepTimepoint(1));
    assert_eq!(session.state().timepoint, 0);
    assert!(!session.annotations_mut().undo_seg().unwrap());

    assert!(
        session
            .annotations_mut()
            .move_seg_stroke([96.5, 32.5, 32.5])
            .unwrap()
    );

    session.dispatch(ViewerCommand::SetChannelVisible {
        ch: 0,
        visible: false,
    });
    session.dispatch(ViewerCommand::SetChannelVisible {
        ch: 1,
        visible: false,
    });
    session.dispatch(ViewerCommand::SetSliceCursor(DVec3::new(32.5, 32.5, 32.5)));
    let mut active_lbl = session
        .annotations()
        .seg()
        .unwrap()
        .list_labels(seg_b.id)
        .unwrap()[0]
        .clone();
    active_lbl.color_srgb = [1.0, 0.0, 0.0];
    session.annotations_mut().update_label(&active_lbl).unwrap();
    session
        .annotations_mut()
        .set_seg_channel_style(seg_b.id, true, 1.0)
        .unwrap();

    let t_xy = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 256, 256, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 256, 256, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [256, 256],
        xz: [256, 256],
        yz: [256, 256],
        vol3d: [256, 256],
    };

    let now = Instant::now();
    session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        now,
        Duration::from_millis(50),
    );
    renderer.label_atlas_mut().clear(gpu);
    assert!(
        session
            .annotations_mut()
            .sync_labels_to_gpu(gpu, &mut renderer, 0, Some(0), Some(0),)
    );
    session.mark_all_dirty();
    session.update_and_render(
        gpu,
        &mut renderer,
        targets,
        vps,
        now,
        Duration::from_millis(50),
    );

    let xy_px = t_xy.read_rgba8(gpu).unwrap();
    let plane_xy = session.state().slices.to_slice_plane(PanelKind::Xy, vps.xy);
    let sample_xy = |vox: DVec3| -> [u8; 4] {
        let w = m4d_format::voxel_to_physical(session.manifest(), vox);
        let rel = w - plane_xy.origin_world;
        let u = rel.dot(plane_xy.u_axis) / plane_xy.half_extent_uv[0];
        let v = rel.dot(plane_xy.v_axis) / plane_xy.half_extent_uv[1];
        let px = ((u * 0.5 + 0.5) * f64::from(vps.xy[0])).floor() as usize;
        let py = ((0.5 - v * 0.5) * f64::from(vps.xy[1])).floor() as usize;
        let idx = (py * vps.xy[0] as usize + px) * 4;
        [xy_px[idx], xy_px[idx + 1], xy_px[idx + 2], xy_px[idx + 3]]
    };
    let move1_px = sample_xy(DVec3::new(32.5, 32.5, 32.5));
    let move2_px = sample_xy(DVec3::new(96.5, 32.5, 32.5));
    assert!(move1_px[0] > 180 && move1_px[1] < 40);
    assert!(move2_px[0] > 180 && move2_px[1] < 40);

    assert!(session.annotations_mut().finish_seg_stroke(false).unwrap());
    assert!(!session.annotations().has_active_seg_stroke());

    let parked = session.park();
    let mut resumed = ViewerSession::resume(parked, budgets)
        .unwrap_or_else(|(_, e)| panic!("resume failed: {e}"));
    resumed
        .annotations_mut()
        .sync_labels_to_gpu(gpu, &mut renderer, 0, Some(1), Some(1));
    assert_eq!(
        resumed
            .annotations()
            .sample_visible_label_cached(0, [32, 32, 32]),
        active_lbl.label_id
    );
    let mut one_vox = vec![0u16; m4d_annotations::LABEL_CHUNK_VOXELS];
    one_vox[(10 * 64 + 10) * 64 + 10] = active_lbl.label_id;
    let mut single_edit = std::collections::HashMap::new();
    single_edit.insert(
        m4d_annotations::LabelChunkKey {
            channel: seg_b.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        one_vox,
    );
    resumed
        .annotations_mut()
        .seg_mut()
        .unwrap()
        .apply_l0_edits("SingleVox", single_edit)
        .unwrap();
    resumed
        .annotations_mut()
        .sync_labels_to_gpu(gpu, &mut renderer, 0, Some(0), Some(1));
    assert_eq!(
        resumed
            .annotations()
            .sample_visible_label_cached(0, [10, 10, 10]),
        active_lbl.label_id
    );
    assert_eq!(
        resumed
            .annotations()
            .sample_visible_label_cached(0, [11, 10, 10]),
        0
    );
    resumed
        .annotations_mut()
        .set_seg_channel_style(seg_b.id, false, 1.0)
        .unwrap();
    assert!(
        resumed
            .annotations_mut()
            .sync_labels_to_gpu(gpu, &mut renderer, 0, Some(1), Some(1),)
    );

    resumed.annotations_mut().clear_all_labels().unwrap();
    assert_eq!(resumed.annotations().active_label_id, 0);
    assert!(
        !resumed
            .annotations_mut()
            .paint_at(0, [32.5, 32.5, 32.5], false, None)
            .unwrap()
    );

    resumed.dispatch(ViewerCommand::SetSelection(
        m4d_viewer::ChannelSelection::Segmentation(seg_b.id),
    ));
    resumed
        .annotations_mut()
        .delete_seg_channel(seg_b.id)
        .unwrap();
    resumed.reconcile_selection();
    assert_eq!(
        resumed.state().selection,
        m4d_viewer::ChannelSelection::Segmentation(seg_a.id)
    );

    let tr_ch1 = resumed
        .annotations_mut()
        .create_track_channel("Tr1")
        .unwrap();
    let t1 = resumed
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(tr_ch1.id, Some("Obj1"), None)
        .unwrap();
    resumed.annotations_mut().active_track_id = Some(t1.id);
    let tr_ch2 = resumed
        .annotations_mut()
        .create_track_channel("Tr2")
        .unwrap();
    assert_eq!(resumed.annotations().active_track_channel, Some(tr_ch2.id));
    assert_eq!(resumed.annotations().active_track_id, None);
    resumed.annotations_mut().select_track_channel(tr_ch1.id);
    assert_eq!(resumed.annotations().active_track_id, Some(t1.id));
    resumed.annotations_mut().select_track_channel(tr_ch2.id);
    assert_eq!(resumed.annotations().active_track_id, None);
    resumed.dispatch(ViewerCommand::SetSelection(
        m4d_viewer::ChannelSelection::Tracks(tr_ch2.id),
    ));
    resumed
        .annotations_mut()
        .delete_track_channel(tr_ch2.id)
        .unwrap();
    resumed.reconcile_selection();
    assert_eq!(
        resumed.state().selection,
        m4d_viewer::ChannelSelection::Tracks(tr_ch1.id)
    );
    resumed.close_clean();
}
