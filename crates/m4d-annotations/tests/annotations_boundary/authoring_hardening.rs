use crate::create_test_m4d;
use m4d_annotations::{
    BrushParams, BrushShape, ConnectedFillParams, FillCriterion, FillScope, LABEL_CHUNK_VOXELS,
    LabelChunkKey, MorphOp, MorphologyParams, SegmentationStore, TiffExportLayout, TracksStore,
    apply_brush_stroke, apply_morphology, connected_fill, erase_connected_component,
    export_labels_tiff_16bit, export_labels_tiff_range, export_tracks_csv, find_connected_region,
};
use m4d_format::{LevelInfo, PackageReader};
use std::collections::HashMap;
use std::fs::{self, File};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tempfile::tempdir;
use tiff::decoder::{Decoder, DecodingResult};

fn two_lod_levels() -> Vec<LevelInfo> {
    vec![
        LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        },
        LevelInfo {
            dimensions_xyz: [32, 32, 64],
            scale_xyz: [2, 2, 1],
        },
    ]
}

#[test]
fn morph_close_preserves_neighbor_labels_and_fill_respects_barriers_and_progress() {
    let dir = tempdir().unwrap();
    let pkg = create_test_m4d(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();

    let mut seg = SegmentationStore::open(
        &dir.path().join("morph.sqlite"),
        [64, 64, 64],
        two_lod_levels(),
    )
    .unwrap();
    let ch = seg.create_channel("Seg").unwrap();
    let l1 = seg.allocate_label(ch.id, Some("Target")).unwrap();
    let l2 = seg.allocate_label(ch.id, Some("Neighbor")).unwrap();

    let k0 = LabelChunkKey {
        channel: ch.id,
        t: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let idx = |x: usize, y: usize, z: usize| (z * 64 + y) * 64 + x;
    let mut vox = vec![0u16; LABEL_CHUNK_VOXELS];
    for z in 10..=14 {
        for y in 10..=14 {
            for x in 10..=14 {
                vox[idx(x, y, z)] = l1.label_id;
            }
        }
    }
    vox[idx(12, 12, 12)] = 0;
    for z in 10..=14 {
        for y in 10..=14 {
            vox[idx(15, y, z)] = l2.label_id;
        }
    }
    let mut edits = HashMap::new();
    edits.insert(k0, vox);
    seg.apply_l0_edits("Seed", edits).unwrap();

    apply_morphology(
        &mut seg,
        &MorphologyParams {
            channel_id: ch.id,
            t: 0,
            target_label: l1.label_id,
            op: MorphOp::Close,
            radius: 1.0,
            physical_radius: false,
            spacing_um: [1.0, 1.0, 1.0],
            overwrite_others: true,
        },
    )
    .unwrap();
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [12, 12, 12]).unwrap(),
        l1.label_id
    );
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [15, 12, 12]).unwrap(),
        l2.label_id
    );

    let ch_bar = seg.create_channel("Barrier").unwrap();
    let paint_lbl = seg.allocate_label(ch_bar.id, Some("Fill")).unwrap();
    let mut wall_lbl = seg.allocate_label(ch_bar.id, Some("Wall")).unwrap();
    wall_lbl.locked = true;
    seg.upsert_label(&wall_lbl).unwrap();

    let k_bar = LabelChunkKey {
        channel: ch_bar.id,
        t: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let mut wall_vox = vec![0u16; LABEL_CHUNK_VOXELS];
    for z in 20..=30 {
        for y in 20..=30 {
            for x in 20..=30 {
                if x == 20 || x == 30 || y == 20 || y == 30 || z == 20 || z == 30 {
                    wall_vox[idx(x, y, z)] = wall_lbl.label_id;
                }
            }
        }
    }
    let mut wall_edits = HashMap::new();
    wall_edits.insert(k_bar, wall_vox);
    seg.apply_l0_edits("Wall", wall_edits).unwrap();

    let fill_params = ConnectedFillParams {
        seg_channel_id: ch_bar.id,
        source_channel: 0,
        t: 0,
        label_id: paint_lbl.label_id,
        seed_voxel: [2, 2, 2],
        seed_ray_voxel: None,
        criterion: FillCriterion::RawRange {
            min: 50.0,
            max: 150.0,
        },
        max_radius_voxels: None,
        scope: FillScope::Volume3D,
        only_unlabeled: false,
        max_voxels: None,
    };
    let fill_res = connected_fill(&mut seg, &reader, &fill_params).unwrap();
    assert!(fill_res.filled_voxels > 0);
    assert_eq!(
        seg.pick_label_at(ch_bar.id, 0, [2, 2, 2]).unwrap(),
        paint_lbl.label_id
    );
    assert_eq!(
        seg.pick_label_at(ch_bar.id, 0, [20, 25, 25]).unwrap(),
        wall_lbl.label_id
    );
    assert_eq!(seg.pick_label_at(ch_bar.id, 0, [25, 25, 25]).unwrap(), 0);

    wall_lbl.locked = false;
    seg.upsert_label(&wall_lbl).unwrap();
    seg.clear_label_at_t(ch_bar.id, paint_lbl.label_id, 0)
        .unwrap();
    let mut only_unlabeled_params = fill_params;
    only_unlabeled_params.only_unlabeled = true;
    let res2 = connected_fill(&mut seg, &reader, &only_unlabeled_params).unwrap();
    assert!(res2.filled_voxels > 0);
    assert_eq!(seg.pick_label_at(ch_bar.id, 0, [25, 25, 25]).unwrap(), 0);

    let progress = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    let reg =
        find_connected_region(&reader, &fill_params, None, Some(&cancel), Some(&progress)).unwrap();
    assert!(reg.voxel_count > 4096);
    assert_eq!(progress.load(Ordering::Relaxed), reg.voxel_count);

    cancel.store(true, Ordering::Relaxed);
    let canceled = find_connected_region(&reader, &fill_params, None, Some(&cancel), None).unwrap();
    assert!(canceled.canceled);
}

#[test]
fn tiff_export_sanitizes_base_name_and_atomic_saves_overwrite_cleanly() {
    let dir = tempdir().unwrap();
    let mut seg = SegmentationStore::open(
        &dir.path().join("exp.sqlite"),
        [16, 16, 4],
        two_lod_levels(),
    )
    .unwrap();
    let ch = seg.create_channel("Seg").unwrap();
    let l1 = seg.allocate_label(ch.id, Some("L1")).unwrap();
    let k0 = LabelChunkKey {
        channel: ch.id,
        t: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let mut vox = vec![0u16; LABEL_CHUNK_VOXELS];
    vox[(2 * 64 + 5) * 64 + 7] = l1.label_id;
    let mut edits = HashMap::new();
    edits.insert(k0, vox);
    seg.apply_l0_edits("Seed", edits).unwrap();

    let export_dir = dir.path().join("nested_out");
    let count = export_labels_tiff_range(
        &mut seg,
        ch.id,
        0,
        0,
        TiffExportLayout::Slices2D,
        &export_dir,
        "../escape/evil..name",
    )
    .unwrap();
    assert_eq!(count, 4);
    assert!(!dir.path().join("escape").exists());
    let z2_path = export_dir.join("escape_evil_name_z0002.tif");
    assert!(z2_path.is_file());
    let mut dec = Decoder::new(File::open(&z2_path).unwrap()).unwrap();
    match dec.read_image().unwrap() {
        DecodingResult::U16(px) => {
            assert_eq!(px.len(), 16 * 16);
            assert_eq!(px[5 * 16 + 7], l1.label_id);
        }
        other => panic!("expected U16 TIFF, got {other:?}"),
    }

    let stack_path = dir.path().join("stack.tif");
    fs::write(&stack_path, b"stale").unwrap();
    export_labels_tiff_16bit(&mut seg, ch.id, 0, &stack_path).unwrap();
    let mut stack_dec = Decoder::new(File::open(&stack_path).unwrap()).unwrap();
    stack_dec.seek_to_image(2).unwrap();
    match stack_dec.read_image().unwrap() {
        DecodingResult::U16(px) => assert_eq!(px[5 * 16 + 7], l1.label_id),
        other => panic!("expected U16 stack TIFF, got {other:?}"),
    }

    let seg_save = dir.path().join("saved_seg.sqlite");
    fs::write(&seg_save, b"overwrite me").unwrap();
    seg.save_atomic(&seg_save).unwrap();
    let reopened_seg = SegmentationStore::open(&seg_save, [16, 16, 4], two_lod_levels()).unwrap();
    assert_eq!(reopened_seg.list_channels().unwrap().len(), 1);

    let mut tracks = TracksStore::open(&dir.path().join("tracks.sqlite")).unwrap();
    let tch = tracks.create_channel("T").unwrap();
    let tr = tracks.create_track(tch.id, Some("Cell"), None).unwrap();
    tracks.set_point(tr.id, 0, [1.0, 2.0, 3.0]).unwrap();
    let tr_save = dir.path().join("saved_tracks.sqlite");
    fs::write(&tr_save, b"overwrite me").unwrap();
    tracks.save_atomic(&tr_save).unwrap();
    let reopened_tr = TracksStore::open(&tr_save).unwrap();
    assert_eq!(reopened_tr.list_tracks(tch.id).unwrap().len(), 1);

    let csv_path = dir.path().join("tracks.csv");
    fs::write(&csv_path, b"overwrite me").unwrap();
    assert_eq!(export_tracks_csv(&tracks, tch.id, &csv_path).unwrap(), 1);
    assert!(fs::read_to_string(&csv_path).unwrap().contains("Cell"));

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let non_utf8 = dir
            .path()
            .join(OsStr::from_bytes(b"non_utf8_\xff_seg.sqlite"));
        seg.save_atomic(&non_utf8).unwrap();
        let reopened = SegmentationStore::open(&non_utf8, [16, 16, 4], two_lod_levels()).unwrap();
        assert_eq!(reopened.list_channels().unwrap().len(), 1);
    }
}

#[test]
fn read_only_and_locked_undo_enforcement_and_lod2_coarse_preview() {
    let dir = tempdir().unwrap();
    let pkg = create_test_m4d(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();

    let mut seg = SegmentationStore::open(
        &dir.path().join("ro.sqlite"),
        [64, 64, 64],
        two_lod_levels(),
    )
    .unwrap();
    let rw = seg.create_channel("Editable").unwrap();
    let rw_lbl = seg.allocate_label(rw.id, Some("L1")).unwrap();
    let src_path = dir.path().join("src_ro.sqlite");
    seg.save_atomic(&src_path).unwrap();

    let mut seg2 = SegmentationStore::open(
        &dir.path().join("ro2.sqlite"),
        [64, 64, 64],
        two_lod_levels(),
    )
    .unwrap();
    let ro_list = seg2
        .import_sqlite(&src_path, Some("Packaged"), true)
        .unwrap();
    let ro = &ro_list[0];
    assert!(ro.read_only);
    assert!(!seg2.any_dirty());

    assert!(seg2.rename_channel(ro.id, "New").is_err());
    assert!(seg2.delete_channel(ro.id).is_err());
    assert!(seg2.allocate_label(ro.id, Some("X")).is_err());
    let mut mutated_lbl = seg2.list_labels(ro.id).unwrap()[0].clone();
    mutated_lbl.name = "Tampered".into();
    assert!(seg2.upsert_label(&mutated_lbl).is_err());
    assert!(seg2.reorder_label(ro.id, rw_lbl.label_id, 1).is_err());
    assert!(seg2.delete_label(ro.id, rw_lbl.label_id, 2).is_err());
    assert!(seg2.clear_label_at_t(ro.id, rw_lbl.label_id, 0).is_err());
    assert!(seg2.clear_all_labels(ro.id).is_err());
    assert!(
        apply_brush_stroke(
            &mut seg2,
            &BrushParams {
                channel_id: ro.id,
                t: 0,
                label_id: rw_lbl.label_id,
                shape: BrushShape::Sphere3D,
                radius_voxels: 2.0,
                spacing_um: [1.0, 1.0, 1.0],
                physical_radius: false,
                only_unlabeled: false,
                erase_only_label: None,
            },
            &[[10.0, 10.0, 10.0]],
        )
        .is_err()
    );
    assert!(
        apply_morphology(
            &mut seg2,
            &MorphologyParams {
                channel_id: ro.id,
                t: 0,
                target_label: rw_lbl.label_id,
                op: MorphOp::Dilate,
                radius: 1.0,
                physical_radius: false,
                spacing_um: [1.0, 1.0, 1.0],
                overwrite_others: false,
            },
        )
        .is_err()
    );
    assert!(
        connected_fill(
            &mut seg2,
            &reader,
            &ConnectedFillParams {
                seg_channel_id: ro.id,
                source_channel: 0,
                t: 0,
                label_id: rw_lbl.label_id,
                seed_voxel: [10, 10, 10],
                seed_ray_voxel: None,
                criterion: FillCriterion::RawRange {
                    min: 0.0,
                    max: 65535.0,
                },
                max_radius_voxels: Some(2),
                scope: FillScope::Volume3D,
                only_unlabeled: false,
                max_voxels: Some(10),
            },
        )
        .is_err()
    );
    assert!(
        erase_connected_component(
            &mut seg2,
            ro.id,
            0,
            [10, 10, 10],
            None,
            FillScope::Volume3D,
            None
        )
        .is_err()
    );
    seg2.set_label_visibility(ro.id, rw_lbl.label_id, false)
        .unwrap();
    assert!(!seg2.any_dirty());
    assert!(!seg2.list_labels(ro.id).unwrap()[0].visible);

    let ed = seg2.create_channel("Ed").unwrap();
    let mut ed_lbl = seg2.allocate_label(ed.id, Some("LockMe")).unwrap();
    apply_brush_stroke(
        &mut seg2,
        &BrushParams {
            channel_id: ed.id,
            t: 0,
            label_id: ed_lbl.label_id,
            shape: BrushShape::Sphere3D,
            radius_voxels: 2.0,
            spacing_um: [1.0, 1.0, 1.0],
            physical_radius: false,
            only_unlabeled: false,
            erase_only_label: None,
        },
        &[[20.0, 20.0, 20.0]],
    )
    .unwrap();
    assert_eq!(
        seg2.pick_label_at(ed.id, 0, [20, 20, 20]).unwrap(),
        ed_lbl.label_id
    );
    ed_lbl.locked = true;
    seg2.upsert_label(&ed_lbl).unwrap();
    assert!(seg2.undo().is_err());
    assert_eq!(seg2.undo_history().undo_len(), 1);
    assert_eq!(
        seg2.pick_label_at(ed.id, 0, [20, 20, 20]).unwrap(),
        ed_lbl.label_id
    );
    ed_lbl.locked = false;
    seg2.upsert_label(&ed_lbl).unwrap();
    assert!(!seg2.undo().unwrap().is_empty());
    assert_eq!(seg2.pick_label_at(ed.id, 0, [20, 20, 20]).unwrap(), 0);

    let levels3 = vec![
        LevelInfo {
            dimensions_xyz: [256, 256, 64],
            scale_xyz: [1, 1, 1],
        },
        LevelInfo {
            dimensions_xyz: [128, 128, 64],
            scale_xyz: [2, 2, 1],
        },
        LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [4, 4, 1],
        },
    ];
    let mut seg3 =
        SegmentationStore::open(&dir.path().join("lod3.sqlite"), [256, 256, 64], levels3).unwrap();
    let c3 = seg3.create_channel("MultiLod").unwrap();
    let k_move1 = LabelChunkKey {
        channel: c3.id,
        t: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let k_move2 = LabelChunkKey {
        channel: c3.id,
        t: 0,
        lod: 0,
        bx: 2,
        by: 0,
        bz: 0,
    };
    let mut v1 = vec![0u16; LABEL_CHUNK_VOXELS];
    let mut v2 = vec![0u16; LABEL_CHUNK_VOXELS];
    v1[0] = 7;
    v2[0] = 9;
    let mut overrides = HashMap::new();
    overrides.insert(k_move1, v1);
    overrides.insert(k_move2, v2);
    let preview = seg3.compute_coarse_preview(&overrides, &[k_move2]).unwrap();
    let lod2_key = LabelChunkKey {
        channel: c3.id,
        t: 0,
        lod: 2,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let lod2 = preview.get(&lod2_key).expect("lod2 preview chunk");
    assert_eq!(lod2[0], 7);
    assert_eq!(lod2[32], 9);
}

#[test]
fn issue14_brush_fill_morphology_and_store_validation_guards() {
    let dir = tempdir().unwrap();
    let pkg_path = create_test_m4d(dir.path());
    let reader = PackageReader::open(&pkg_path).unwrap();

    let mut seg = SegmentationStore::open(
        &dir.path().join("seg_valid.sqlite"),
        [64, 64, 64],
        two_lod_levels(),
    )
    .unwrap();
    let ch = seg.create_channel("C").unwrap();
    let lbl = seg.allocate_label(ch.id, Some("L1")).unwrap();

    let base_brush = BrushParams {
        channel_id: ch.id,
        t: 0,
        label_id: lbl.label_id,
        shape: BrushShape::Sphere3D,
        radius_voxels: 2.0,
        spacing_um: [1.0, 1.0, 1.0],
        physical_radius: false,
        only_unlabeled: false,
        erase_only_label: None,
    };

    let mut nan_r = base_brush;
    nan_r.radius_voxels = f64::NAN;
    assert!(
        apply_brush_stroke(&mut seg, &nan_r, &[[8.0, 8.0, 8.0]])
            .unwrap()
            .is_empty()
    );

    assert!(
        apply_brush_stroke(&mut seg, &base_brush, &[[f64::NAN, 8.0, 8.0]])
            .unwrap()
            .is_empty()
    );

    let mut nan_norm = base_brush;
    nan_norm.shape = BrushShape::DiskNormal([f64::NAN, 0.0, 1.0]);
    assert!(
        apply_brush_stroke(&mut seg, &nan_norm, &[[8.0, 8.0, 8.0]])
            .unwrap()
            .is_empty()
    );

    assert!(
        apply_brush_stroke(
            &mut seg,
            &base_brush,
            &[[1e30, 8.0, 8.0], [-1e30, 8.0, 8.0]]
        )
        .unwrap()
        .is_empty(),
        "huge finite brush coordinates must not panic on i64 overflow"
    );

    let mut huge_norm = base_brush;
    huge_norm.shape = BrushShape::DiskNormal([1e200, 0.0, 0.0]);
    assert!(
        !apply_brush_stroke(&mut seg, &huge_norm, &[[8.0, 8.0, 8.0]])
            .unwrap()
            .is_empty(),
        "DiskNormal with large finite vector must normalize without f64 overflow"
    );
    let disk_chunk = seg
        .read_chunk(LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap();
    assert_eq!(disk_chunk[(8 * 64 + 8) * 64 + 8], lbl.label_id);
    assert_eq!(
        disk_chunk[(8 * 64 + 8) * 64 + 10],
        0,
        "DiskNormal([1e200, 0, 0]) must stay planar along X rather than degenerating to a sphere"
    );
    seg.clear_label_at_t(ch.id, lbl.label_id, 0).unwrap();

    let mut disk_xy = base_brush;
    disk_xy.shape = BrushShape::DiskXy;
    assert!(
        apply_brush_stroke(&mut seg, &disk_xy, &[[8.0, 8.0, -5.0], [8.0, 8.0, 80.0]])
            .unwrap()
            .is_empty(),
        "out-of-bounds 2D disk brush must not clamp onto boundary slices"
    );
    assert!(seg.list_occupied_l0_chunks(ch.id, 0).unwrap().is_empty());

    let mut zero_seg = SegmentationStore::open(
        &dir.path().join("seg_zero.sqlite"),
        [0, 0, 0],
        vec![LevelInfo {
            dimensions_xyz: [0, 0, 0],
            scale_xyz: [1, 1, 1],
        }],
    )
    .unwrap();
    let zch = zero_seg.create_channel("Z").unwrap();
    let zlbl = zero_seg.allocate_label(zch.id, None).unwrap();
    let mut zbrush = base_brush;
    zbrush.channel_id = zch.id;
    zbrush.label_id = zlbl.label_id;
    zbrush.shape = BrushShape::DiskXy;
    assert!(
        apply_brush_stroke(&mut zero_seg, &zbrush, &[[0.0, 0.0, 0.0]])
            .unwrap()
            .is_empty()
    );

    let nan_raw = m4d_annotations::find_connected_region(
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [8, 8, 8],
            seed_ray_voxel: None,
            criterion: FillCriterion::RawRange {
                min: f32::NAN,
                max: 65535.0,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: false,
            max_voxels: Some(100),
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert!(nan_raw.seed_rejected);
    assert_eq!(nan_raw.voxel_count, 0);

    let nan_rel = m4d_annotations::find_connected_region(
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [8, 8, 8],
            seed_ray_voxel: None,
            criterion: FillCriterion::Relative {
                percent: f32::NAN,
                stored_min: 0.0,
                stored_max: 65535.0,
                invert: false,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: false,
            max_voxels: Some(100),
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert!(nan_rel.seed_rejected);
    assert_eq!(nan_rel.voxel_count, 0);

    let nan_dda = m4d_annotations::find_connected_region(
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [8, 8, 8],
            seed_ray_voxel: Some(([f64::NAN, 8.0, 8.0], [1.0, 0.0, 0.0])),
            criterion: FillCriterion::Iso {
                min: 60000.0,
                max: 65535.0,
                max_seed_search_voxels: 16.0,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: false,
            max_voxels: Some(100),
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert!(nan_dda.seed_rejected);

    let huge_dda_origin = find_connected_region(
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [8, 8, 8],
            seed_ray_voxel: Some(([1e19, 0.0, 0.0], [1.0, 0.0, 0.0])),
            criterion: FillCriterion::Iso {
                min: 60000.0,
                max: 65535.0,
                max_seed_search_voxels: 1e20,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: false,
            max_voxels: Some(100),
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert!(huge_dda_origin.seed_rejected);

    let huge_dda_dist = find_connected_region(
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [8, 8, 8],
            seed_ray_voxel: Some(([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
            criterion: FillCriterion::Iso {
                min: 60000.0,
                max: 65535.0,
                max_seed_search_voxels: 1e12,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: false,
            max_voxels: Some(100),
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert!(huge_dda_dist.seed_rejected);

    let huge_rad = m4d_annotations::find_connected_region(
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [8, 8, 8],
            seed_ray_voxel: None,
            criterion: FillCriterion::RawRange {
                min: 0.0,
                max: 65535.0,
            },
            max_radius_voxels: Some(u32::MAX),
            scope: FillScope::Volume3D,
            only_unlabeled: false,
            max_voxels: Some(8),
        },
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(huge_rad.voxel_count, 8);

    assert!(
        apply_morphology(
            &mut seg,
            &MorphologyParams {
                channel_id: ch.id,
                t: 0,
                target_label: lbl.label_id,
                op: MorphOp::Dilate,
                radius: 200.0,
                physical_radius: false,
                spacing_um: [1.0, 1.0, 1.0],
                overwrite_others: false,
            },
        )
        .is_err()
    );
    assert!(
        m4d_annotations::expand_or_shrink_label(&mut seg, ch.id, 0, lbl.label_id, i32::MIN, false)
            .is_err()
    );
    assert!(seg.set_channel_opacity(ch.id, f32::NAN).is_err());

    let mut bad_lod = HashMap::new();
    bad_lod.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 1,
            bx: 0,
            by: 0,
            bz: 0,
        },
        vec![0u16; LABEL_CHUNK_VOXELS],
    );
    assert!(seg.apply_l0_edits("bad lod", bad_lod).is_err());

    let mut bad_len = HashMap::new();
    bad_len.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        vec![0u16; 16],
    );
    assert!(seg.apply_l0_edits("bad len", bad_len).is_err());
}
