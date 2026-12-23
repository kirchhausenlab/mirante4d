use crate::authoring_hardening::two_lod_levels;
use crate::create_test_m4d;
use m4d_annotations::{
    BrushParams, BrushShape, ConnectedFillParams, FillCriterion, FillScope, LABEL_CHUNK_VOXELS,
    LabelChunkKey, MorphOp, MorphologyParams, SegmentationStore, apply_brush_stroke,
    apply_morphology, find_connected_region,
};
use m4d_format::{LevelInfo, PackageReader};
use std::collections::HashMap;
use tempfile::tempdir;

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

#[test]
fn sqlite_finalize_delete_mode_ro_import_chunk_bounds_and_csv_hardening() {
    use crate::store_integrity::two_level_pyramid;
    use m4d_annotations::{TracksStore, export_tracks_csv, import_tracks_csv};
    use rusqlite::Connection;
    use std::fs;

    let dir = tempdir().unwrap();
    let dims = [64, 64, 64];
    let levels = two_level_pyramid(dims);

    let live_seg_path = dir.path().join("live_seg.sqlite");
    let mut seg = SegmentationStore::open(&live_seg_path, dims, levels.clone()).unwrap();
    let ch = seg.create_channel("C").unwrap();
    let lbl = seg.allocate_label(ch.id, Some("L1")).unwrap();
    let mut vox = vec![0u16; LABEL_CHUNK_VOXELS];
    vox[0] = lbl.label_id;
    let mut map = HashMap::new();
    map.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        vox,
    );
    seg.apply_l0_edits("init", map).unwrap();
    let saved_seg = dir.path().join("exported_seg.sqlite");
    seg.save_atomic(&saved_seg).unwrap();
    let seg_hdr = fs::read(&saved_seg).unwrap();
    assert_eq!(&seg_hdr[18..20], &[1, 1]);
    assert!(!saved_seg.with_extension("sqlite-wal").exists());
    assert!(!saved_seg.with_extension("sqlite-shm").exists());
    seg.finalize_for_distribution().unwrap();
    let fin_hdr = fs::read(&live_seg_path).unwrap();
    assert_eq!(&fin_hdr[18..20], &[1, 1]);

    let live_tr_path = dir.path().join("live_tr.sqlite");
    let mut tracks = TracksStore::open(&live_tr_path).unwrap();
    let tch = tracks.create_channel("T").unwrap();
    let tr = tracks.create_track(tch.id, Some("Tr1"), None).unwrap();
    tracks.set_point(tr.id, 0, [1.0, 2.0, 3.0]).unwrap();
    let saved_tr = dir.path().join("exported_tr.sqlite");
    tracks.save_atomic(&saved_tr).unwrap();
    let tr_hdr = fs::read(&saved_tr).unwrap();
    assert_eq!(&tr_hdr[18..20], &[1, 1]);

    let oob_chunk_db = dir.path().join("oob_chunk.sqlite");
    {
        let mut src = SegmentationStore::open(&oob_chunk_db, dims, levels.clone()).unwrap();
        let sch = src.create_channel("S").unwrap();
        let _ = src.allocate_label(sch.id, Some("A")).unwrap();
        drop(src);
        let c = Connection::open(&oob_chunk_db).unwrap();
        let blob = zstd::bulk::compress(&vec![0u8; LABEL_CHUNK_VOXELS * 2], 1).unwrap();
        c.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data) VALUES (0, 0, 9, 0, 0, 0, ?1)",
            rusqlite::params![blob],
        )
        .unwrap();
    }
    let mut dst_seg =
        SegmentationStore::open(&dir.path().join("dst.sqlite"), dims, levels).unwrap();
    assert!(dst_seg.import_sqlite(&oob_chunk_db, None, false).is_err());
    assert!(dst_seg.list_channels().unwrap().is_empty());

    let oob_bx_db = dir.path().join("oob_bx.sqlite");
    {
        let mut src = SegmentationStore::open(&oob_bx_db, dims, two_level_pyramid(dims)).unwrap();
        let sch = src.create_channel("S2").unwrap();
        let _ = src.allocate_label(sch.id, Some("A")).unwrap();
        drop(src);
        let c = Connection::open(&oob_bx_db).unwrap();
        let blob = zstd::bulk::compress(&vec![0u8; LABEL_CHUNK_VOXELS * 2], 1).unwrap();
        c.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data) VALUES (0, 0, 0, 5, 0, 0, ?1)",
            rusqlite::params![blob],
        )
        .unwrap();
    }
    assert!(dst_seg.import_sqlite(&oob_bx_db, None, false).is_err());
    assert!(dst_seg.list_channels().unwrap().is_empty());

    let bom_csv = dir.path().join("bom.csv");
    fs::write(
        &bom_csv,
        "\u{FEFF}track_id,t,x,y,z,parent_id\n1,0,1.0,2.0,,1\n1,1,2.0,3.0,abc,1\n1,2,3.0,4.0,NaN,1\n2,1,5.0,6.0,7.0,1\n",
    )
    .unwrap();
    let (csv_ch, pt_cnt) = import_tracks_csv(&mut tracks, &bom_csv, "Bom").unwrap();
    assert_eq!(pt_cnt, 2);
    let tr_list = tracks.list_tracks(csv_ch.id).unwrap();
    assert_eq!(tr_list.len(), 2);
    assert!(tr_list[0].parent_id.is_none());
    assert_eq!(tr_list[1].parent_id, Some(tr_list[0].id));
    let pts0 = tracks.points_for_track(tr_list[0].id).unwrap();
    assert_eq!(pts0.len(), 1);
    assert_eq!(pts0[0].z, 0.0);

    let cycle_csv = dir.path().join("cycle.csv");
    fs::write(
        &cycle_csv,
        "track_id,t,x,y,z,parent_id\n1,0,0,0,0,2\n2,0,1,1,1,1\n",
    )
    .unwrap();
    assert!(import_tracks_csv(&mut tracks, &cycle_csv, "Cycle").is_err());
    let exported_csv = dir.path().join("exp.csv");
    assert_eq!(
        export_tracks_csv(&tracks, csv_ch.id, &exported_csv).unwrap(),
        2
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        struct RestorePerm(std::path::PathBuf);
        impl Drop for RestorePerm {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }
        let ro_dir = dir.path().join("ro %?# dir");
        fs::create_dir_all(&ro_dir).unwrap();
        let wal_seg = ro_dir.join("wal_seg.sqlite");
        {
            let mut s = SegmentationStore::open(&wal_seg, dims, two_level_pyramid(dims)).unwrap();
            let c = s.create_channel("RO").unwrap();
            let _ = s.allocate_label(c.id, Some("R1")).unwrap();
        }
        let _guard = RestorePerm(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let loaded = dst_seg.import_sqlite(&wal_seg, Some("RO"), true).unwrap();
        assert_eq!(loaded.len(), 1);
        let dbl_slash = std::path::PathBuf::from(format!("/{}", wal_seg.display()));
        assert_eq!(
            dst_seg
                .import_sqlite(&dbl_slash, Some("RO2"), true)
                .unwrap()
                .len(),
            1
        );

        let wal_tr = ro_dir.join("wal_tr.sqlite");
        drop(_guard);
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
        {
            let mut t = TracksStore::open(&wal_tr).unwrap();
            let c = t.create_channel("ROT").unwrap();
            let tr = t.create_track(c.id, Some("RT"), None).unwrap();
            t.set_point(tr.id, 0, [1.0, 2.0, 3.0]).unwrap();
        }
        let _guard2 = RestorePerm(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(tracks.import_sqlite(&wal_tr).unwrap().len(), 1);
        drop(_guard2);
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();

        let dirty_dir = dir.path().join("dirty_wal");
        fs::create_dir_all(&dirty_dir).unwrap();
        let dirty_db = dirty_dir.join("dirty.sqlite");
        let mut s = SegmentationStore::open(&dirty_db, dims, two_level_pyramid(dims)).unwrap();
        let _ = s.create_channel("Dirty").unwrap();
        fs::write(dirty_dir.join("dirty.sqlite-wal"), vec![1u8; 64]).unwrap();
        let link_db = dir.path().join("dirty_link.sqlite");
        std::os::unix::fs::symlink(&dirty_db, &link_db).unwrap();
        let _guard3 = RestorePerm(dirty_dir.clone());
        fs::set_permissions(&dirty_dir, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(dst_seg.import_sqlite(&dirty_db, None, true).is_err());
        assert!(dst_seg.import_sqlite(&link_db, None, true).is_err());
    }
}
