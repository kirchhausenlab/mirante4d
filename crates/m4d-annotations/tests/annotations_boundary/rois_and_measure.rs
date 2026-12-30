use super::create_test_m4d;
use glam::DQuat;
use m4d_annotations::{
    ActiveRoi, AnnotationSessionDir, DiscreteAccumulator, FijiDatasetContext, LABEL_CHUNK_VOXELS,
    LabelChunkKey, LineSampleMode, ProfileBrickCache, RoiImportSpec, RoiShape, RoiStore,
    SegmentationStore, TracksStore, UndoClock, canonical_quat, compute_continuous_stats,
    decode_fiji_roi, encode_fiji_roi_xy, export_fiji_path, export_table_csv, format_table_tsv,
    import_fiji_path, line_disk_offsets, line_voxel_basis, measure_discrete_roi,
    measure_seg_labels_readonly, sample_line_profile, sphericity,
};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, EncodedBrickKind,
    EncodedBrickPayload, FORMAT_VERSION, IntensityType, LevelInfo, Manifest, PackageReader,
    PackageWriter, PhysicalUnit,
};
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use uuid::Uuid;

fn create_sparse_multi_chunk_m4d(dir: &Path) -> std::path::PathBuf {
    let dest = dir.join("sparse_chunks.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Sparse".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [130, 130, 194],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 2.0, 3.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [130, 130, 194],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 1000],
            source_range: [-50.0, 950.0],
            valid_observed_range: [0.0, 1000.0],
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let const_brick = vec![500u16; BRICK_PAYLOAD_VOXELS];
    let mut hist = vec![0u64; 65536];
    let grid = [3u32, 3u32, 4u32];
    for bz in 0..grid[2] {
        for by in 0..grid[1] {
            for bx in 0..grid[0] {
                let key = BrickKey {
                    t: 0,
                    c: 0,
                    lod: 0,
                    bx,
                    by,
                    bz,
                };
                if (bx, by, bz) == (1, 1, 2) {
                    writer
                        .write_encoded_brick(
                            key,
                            &EncodedBrickPayload {
                                kind: EncodedBrickKind::Void,
                                min_val: 0,
                                max_val: 0,
                                bytes: None,
                            },
                        )
                        .unwrap();
                    continue;
                }
                writer.write_brick_u16(key, &const_brick).unwrap();
                let sx = (130 - bx * 64).min(64) as u64;
                let sy = (130 - by * 64).min(64) as u64;
                let sz = (194 - bz * 64).min(64) as u64;
                hist[500] += sx * sy * sz;
            }
        }
    }
    writer.finish(&[hist], true).unwrap();
    dest
}

#[test]
fn roi_store_undo_locks_dirtiness_and_cross_domain_mru_clock() {
    let dir = tempdir().unwrap();
    let clock = UndoClock::new();
    let mut seg = SegmentationStore::open_with_clock(
        &dir.path().join("seg.sqlite"),
        [64, 64, 64],
        vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        clock.clone(),
    )
    .unwrap();
    let mut tracks =
        TracksStore::open_with_clock(&dir.path().join("tracks.sqlite"), clock.clone()).unwrap();
    let mut rois =
        RoiStore::open_with_clock(&dir.path().join("rois.sqlite"), clock.clone()).unwrap();

    let shape_a = RoiShape::from_aabb_box([1.0, 2.0, 3.5], [5.0, 6.0, 3.5]);
    rois.set_active_roi_undoable(Some(ActiveRoi {
        shape: shape_a,
        timepoint: None,
        linked_saved_id: None,
    }));
    assert!(!rois.is_dirty());
    assert!(!rois.has_undo_or_redo());
    assert!(rois.undo().unwrap());
    assert!(!rois.is_dirty());
    assert!(rois.active_roi().is_none());
    assert!(rois.redo().unwrap());
    assert!(!rois.is_dirty());
    assert!(rois.active_roi().is_some());

    let seg_ch = seg.create_channel("S").unwrap();
    let mut chunk = vec![0u16; LABEL_CHUNK_VOXELS];
    chunk[0] = 1;
    let mut map = HashMap::new();
    map.insert(
        LabelChunkKey {
            channel: seg_ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        chunk,
    );
    seg.apply_l0_edits("Paint", map).unwrap();
    let s1 = seg.top_undo_seq().unwrap();

    let tr_ch = tracks.create_channel("T").unwrap();
    let tr = tracks.create_track(tr_ch.id, Some("Cell"), None).unwrap();
    let t1 = tracks.top_undo_seq().unwrap();
    assert!(t1 > s1);

    let r1_rec = rois
        .add_roi(Some("R1"), shape_a, None, Some([255, 0, 0]), true)
        .unwrap();
    let r1 = rois.top_undo_seq().unwrap();
    assert!(r1 > t1);
    assert!(rois.is_dirty());
    assert!(rois.has_undo_or_redo());

    assert!(rois.undo().unwrap());
    assert!(rois.top_valid_redo_seq().is_some());
    assert!(tracks.undo().unwrap());
    assert!(tracks.top_valid_redo_seq().unwrap() > rois.top_valid_redo_seq().unwrap());

    assert!(tracks.redo().unwrap());
    let t1_redone = tracks.top_undo_seq().unwrap();
    assert!(t1_redone > seg.top_undo_seq().unwrap());

    let mut locked = r1_rec.clone();
    locked.id = rois
        .add_roi(Some("Locked"), shape_a, Some(1), None, false)
        .unwrap()
        .id;
    assert!(rois.top_valid_redo_seq().is_none());
    assert!(!rois.can_redo());

    rois.update_roi_metadata(locked.id, "Locked".into(), [0, 255, 0], true, true, Some(1))
        .unwrap();
    assert!(rois.delete_roi(locked.id).is_err());
    assert!(
        rois.update_roi_geometry(locked.id, shape_a, Some(0))
            .is_err()
    );
    assert!(rois.clear_unlocked().is_err());

    let extra = rois
        .add_roi(Some("Free"), shape_a, None, None, false)
        .unwrap();
    assert_eq!(rois.clear_unlocked().unwrap(), 1);
    assert!(rois.get_roi(extra.id).unwrap().is_none());
    assert!(rois.get_roi(locked.id).unwrap().is_some());

    let save_path = dir.path().join("saved_rois.sqlite");
    rois.save_atomic(&save_path).unwrap();
    let mut rois2 = RoiStore::open(&dir.path().join("rois2.sqlite")).unwrap();
    let imported = rois2.import_sqlite(&save_path).unwrap();
    assert_eq!(imported.len(), 1);
    assert!(!rois2.is_dirty());
    let _ = tr;

    let backup = rois2.insert_batch(
        vec![RoiImportSpec {
            name: "Batch".into(),
            shape: shape_a,
            timepoint: None,
            color_rgb: None,
        }],
        true,
    );
    assert_eq!(backup.unwrap().len(), 1);
}

#[test]
fn three_way_crash_recovery_detects_roi_only_sessions() {
    let scratch = tempdir().unwrap();
    let pkg_id = Uuid::new_v4();

    let empty_dir =
        AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Empty").unwrap();
    let empty_path = empty_dir.dir().to_path_buf();
    drop(empty_dir);

    let roi_dir =
        AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "RoiOnly").unwrap();
    let mut rois = RoiStore::open(&roi_dir.rois_db_path()).unwrap();
    rois.add_roi(
        Some("Recovered"),
        RoiShape::from_aabb_box([0.0, 0.0, 0.5], [10.0, 10.0, 0.5]),
        None,
        None,
        false,
    )
    .unwrap();
    drop(rois);
    let roi_path = roi_dir.dir().to_path_buf();
    drop(roi_dir);

    let found = AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id);
    assert!(!empty_path.exists());
    assert!(roi_path.exists());
    assert_eq!(found.len(), 1);
    assert!(!found[0].has_segmentation);
    assert!(!found[0].has_tracks);
    assert!(found[0].has_rois);
    AnnotationSessionDir::discard(&found[0]).unwrap();
}

#[test]
fn fiji_roi_and_zip_roundtrip_respects_spec_and_skips() {
    let dir = tempdir().unwrap();
    let ctx = FijiDatasetContext {
        dims_xyz: [64, 64, 16],
        spacing_um: [0.5, 0.5, 1.0],
        timepoint_count: 5,
        default_z: 3,
    };

    let line_shape = RoiShape::Line {
        p0: [1.25, 2.75, 4.5],
        p1: [10.25, 14.75, 4.5],
        thickness_voxels: 5,
    };
    let line_bytes =
        encode_fiji_roi_xy("MyLine", line_shape, 4, Some(2), [255, 128, 0], ctx).unwrap();
    assert_eq!(&line_bytes[0..4], b"Iout");
    assert_eq!(i16::from_be_bytes([line_bytes[4], line_bytes[5]]), 228);
    assert_eq!(line_bytes[6], 3);
    let x1_ij = f32::from_be_bytes([
        line_bytes[18],
        line_bytes[19],
        line_bytes[20],
        line_bytes[21],
    ]);
    assert!((x1_ij - (1.25 / 0.5 - 0.5) as f32).abs() < 1e-4);

    let dec = decode_fiji_roi(&line_bytes, "fb", ctx).unwrap().unwrap();
    assert_eq!(dec.name, "MyLine");
    assert_eq!(dec.timepoint, Some(2));
    assert_eq!(dec.color_rgb, Some([255, 128, 0]));
    if let RoiShape::Line {
        p0,
        p1,
        thickness_voxels,
    } = dec.shape
    {
        assert!((p0[0] - 1.25).abs() < 1e-4);
        assert!((p0[1] - 2.75).abs() < 1e-4);
        assert!((p0[2] - 4.5).abs() < 1e-4);
        assert!((p1[0] - 10.25).abs() < 1e-4);
        assert!((p1[1] - 14.75).abs() < 1e-4);
        assert_eq!(thickness_voxels, 5);
    } else {
        panic!("expected Line");
    }

    let mut z0_line = line_bytes.clone();
    z0_line[56..60].copy_from_slice(&0u32.to_be_bytes());
    let h2 = u32::from_be_bytes([z0_line[60], z0_line[61], z0_line[62], z0_line[63]]) as usize;
    z0_line[h2 + 8..h2 + 12].copy_from_slice(&0u32.to_be_bytes());
    z0_line[h2 + 12..h2 + 16].copy_from_slice(&999u32.to_be_bytes());
    let dec_z0 = decode_fiji_roi(&z0_line, "fb", ctx).unwrap().unwrap();
    if let RoiShape::Line { p0, .. } = dec_z0.shape {
        assert!((p0[2] - 3.5).abs() < 1e-6);
    }
    assert_eq!(dec_z0.timepoint, Some(4));

    let mut rect_bytes = encode_fiji_roi_xy(
        "SubRect",
        RoiShape::from_aabb_box([1.25, 2.5, 2.5], [6.75, 8.25, 2.5]),
        2,
        None,
        [10, 20, 30],
        ctx,
    )
    .unwrap();
    let dec_rect = decode_fiji_roi(&rect_bytes, "fb", ctx).unwrap().unwrap();
    if matches!(dec_rect.shape, RoiShape::Box { .. }) {
        let (min, max) = dec_rect.shape.aabb();
        assert!((min[0] - 1.25).abs() < 1e-4);
        assert!((max[1] - 8.25).abs() < 1e-4);
    }
    rect_bytes[48..50].copy_from_slice(&1i16.to_be_bytes());
    assert!(decode_fiji_roi(&rect_bytes, "text", ctx).unwrap().is_none());
    rect_bytes[48..50].copy_from_slice(&0i16.to_be_bytes());
    rect_bytes[36..40].copy_from_slice(&12i32.to_be_bytes());
    assert!(
        decode_fiji_roi(&rect_bytes, "shape", ctx)
            .unwrap()
            .is_none()
    );

    let mut store = RoiStore::open(&dir.path().join("fiji.sqlite")).unwrap();
    let r_ell = store
        .add_roi(
            Some("Cell/3D:A"),
            RoiShape::from_aabb_ellipsoid([2.0, 2.0, 1.0], [8.0, 8.0, 5.0]),
            None,
            None,
            false,
        )
        .unwrap();
    let r_xz = store
        .add_roi(
            Some("XZ"),
            RoiShape::from_aabb_box([2.5, 1.0, 1.0], [2.5, 5.0, 5.0]),
            None,
            None,
            false,
        )
        .unwrap();
    let r_tilt = store
        .add_roi(
            Some("Tilt"),
            RoiShape::Line {
                p0: [1.0, 1.0, 1.0],
                p1: [4.0, 4.0, 4.0],
                thickness_voxels: 1,
            },
            None,
            None,
            false,
        )
        .unwrap();

    let zip_out = dir.path().join("rois.zip");
    let exp = export_fiji_path(&zip_out, &[r_ell, r_xz, r_tilt], ctx).unwrap();
    assert_eq!(exp.exported_entries, 4);
    assert_eq!(exp.skipped.len(), 2);

    let imp = import_fiji_path(&zip_out, ctx).unwrap();
    assert_eq!(imp.items.len(), 4);
    assert!(imp.skipped.is_empty());

    let csv_path = dir.path().join("res.csv");
    export_table_csv(&csv_path, &["A", "B"], &[vec!["1".into(), "2".into()]]).unwrap();
    assert_eq!(
        format_table_tsv(&["A", "B"], &[vec!["1".into(), "2".into()]]),
        "A\tB\n1\t2\n"
    );
}

#[test]
fn roi_measure_and_profile_match_analytical_oracles() {
    let dir = tempdir().unwrap();
    let m4d_path = create_test_m4d(dir.path());
    let reader = PackageReader::open(&m4d_path).unwrap();
    let cancel = AtomicBool::new(false);
    let sp = [0.5, 0.5, 1.0];

    let mut mcache = ProfileBrickCache::default();
    let box_3d = RoiShape::from_aabb_box([5.0, 5.0, 10.0], [10.0, 10.0, 20.0]);
    let m = measure_discrete_roi(&reader, &mut mcache, box_3d, 0, 0, sp, 1.0, &cancel).unwrap();
    assert_eq!(m.intensity.count, 1000);
    assert!((m.intensity.mean - 2000.0).abs() < 1e-9);
    assert!((m.intensity.stddev - 0.0).abs() < 1e-9);
    assert!((m.shape.volume.unwrap() - 250.0).abs() < 1e-9);
    assert!((m.shape.surface_area.unwrap() - 250.0).abs() < 1e-9);
    assert!(m.shape.sphericity.unwrap() <= 1.0);

    let flat_ell = RoiShape::from_aabb_ellipsoid([5.0, 5.0, 12.5], [10.0, 10.0, 12.5]);
    let me = measure_discrete_roi(&reader, &mut mcache, flat_ell, 0, 0, sp, 1.0, &cancel).unwrap();
    assert!(me.intensity.count > 0 && me.intensity.count <= 100);
    assert!((me.intensity.mean - 2000.0).abs() < 1e-9);
    assert!((me.shape.area.unwrap() - PI * 2.5 * 2.5).abs() < 1e-9);

    let sparse_path = create_sparse_multi_chunk_m4d(dir.path());
    let sparse_reader = PackageReader::open(&sparse_path).unwrap();
    let mut scache = ProfileBrickCache::default();
    let flat_const = RoiShape::from_aabb_ellipsoid([0.0, 0.0, 1.5], [64.0, 128.0, 1.5]);
    let mc = measure_discrete_roi(
        &sparse_reader,
        &mut scache,
        flat_const,
        0,
        0,
        [1.0, 2.0, 3.0],
        1.0,
        &cancel,
    )
    .unwrap();
    assert!(mc.intensity.count < 64 * 64);
    assert!((mc.intensity.mean - 450.0).abs() < 1e-9);

    let mut acc = DiscreteAccumulator::new();
    acc.add_repeated(10, 40_000, IntensityType::U16);
    acc.add_repeated(20, 40_000, IntensityType::U16);
    let stats = acc.finalize(&sparse_reader.manifest().channels[0]);
    assert_eq!(stats.count, 80_000);
    assert!((stats.mean - (-35.0)).abs() < 1e-9);
    assert!((stats.median - (-35.0)).abs() < 1e-9);

    let (dir_v, u_v, v_v) = line_voxel_basis(
        glam::DVec3::new(0.0, 0.0, 0.0),
        glam::DVec3::new(0.0, 0.12, 0.9927),
        glam::DVec3::ONE,
    )
    .unwrap();
    assert!(dir_v.dot(u_v).abs() < 1e-12);
    assert!(dir_v.dot(v_v).abs() < 1e-12);
    assert!(u_v.dot(v_v).abs() < 1e-12);

    assert_eq!(line_disk_offsets(2, glam::DVec3::X, [64, 64, 1]).len(), 2);
    assert_eq!(line_disk_offsets(3, glam::DVec3::X, [64, 64, 1]).len(), 3);
    let flat_stats = compute_continuous_stats(&mut [7.0, 7.0, 7.0]);
    assert!((flat_stats.mode - 7.0).abs() < 1e-12);

    let mut cache = ProfileBrickCache::default();
    let prof = sample_line_profile(
        &reader,
        &mut cache,
        [5.25, 7.25, 15.5],
        [9.75, 7.25, 15.5],
        2,
        0,
        0,
        sp,
        1.0,
        LineSampleMode::Trilinear,
        &cancel,
    )
    .unwrap();
    assert!((prof.stats.mean - 2000.0).abs() < 1e-6);

    let degen = sample_line_profile(
        &reader,
        &mut cache,
        [6.25, 6.25, 15.5],
        [6.25, 6.25, 15.5],
        1,
        0,
        0,
        sp,
        1.0,
        LineSampleMode::Nearest,
        &cancel,
    )
    .unwrap();
    assert_eq!(degen.stats.count, 1);
    assert_eq!(degen.angle_deg, 0.0);
}

#[test]
fn seg_measure_handles_sparse_z_gap_seams_and_void_separation() {
    let dir = tempdir().unwrap();
    let m4d_path = create_sparse_multi_chunk_m4d(dir.path());
    let reader = PackageReader::open(&m4d_path).unwrap();
    let seg_db = dir.path().join("seg.sqlite");
    let mut seg = SegmentationStore::open(
        &seg_db,
        reader.manifest().dimensions_xyz,
        reader.manifest().levels.clone(),
    )
    .unwrap();
    let ch = seg.create_channel("Cells").unwrap();
    let lbl = seg.allocate_label(ch.id, Some("C1")).unwrap();

    let mut edits = HashMap::new();
    let make_chunk = |lx0: usize, lx1: usize, ly0: usize, ly1: usize, lz0: usize, lz1: usize| {
        let mut v = vec![0u16; LABEL_CHUNK_VOXELS];
        for lz in lz0..lz1 {
            for ly in ly0..ly1 {
                for lx in lx0..lx1 {
                    v[(lz * 64 + ly) * 64 + lx] = lbl.label_id;
                }
            }
        }
        v
    };
    edits.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 1,
            by: 1,
            bz: 0,
        },
        make_chunk(0, 2, 0, 2, 62, 64),
    );
    edits.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 1,
        },
        make_chunk(62, 64, 0, 2, 0, 2),
    );
    edits.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 1,
            by: 1,
            bz: 2,
        },
        make_chunk(0, 2, 0, 2, 0, 2),
    );
    seg.apply_l0_edits("Sparse", edits).unwrap();

    let mut target = HashSet::new();
    target.insert(lbl.label_id);
    let cancel = AtomicBool::new(false);
    let res = measure_seg_labels_readonly(
        &seg_db,
        ch.id,
        Some(&target),
        &reader,
        &[0],
        &[0],
        [1.0, 2.0, 3.0],
        1.0,
        &cancel,
    )
    .unwrap();
    assert_eq!(res.len(), 1);
    let m = &res[0];
    assert_eq!(m.label_voxel_count, 24);
    assert!((m.volume - 24.0 * 6.0).abs() < 1e-9);
    let one_cube_sa = 2.0 * (4.0 * 6.0 + 2.0 * 6.0 + 2.0 * 4.0);
    assert!((m.surface_area - 3.0 * one_cube_sa).abs() < 1e-9);
    assert_eq!(m.intensity.count, 16);
    assert!((m.intensity.mean - 450.0).abs() < 1e-9);
    assert!((m.sphericity - sphericity(m.volume, m.surface_area)).abs() < 1e-12);
}

#[test]
fn oriented_roi_sqlite_fiji_polygon_and_oblique_measure_oracles() {
    let dir = tempdir().unwrap();
    let q_z = canonical_quat(DQuat::from_rotation_z(PI / 4.0).to_array());
    let q_obl = canonical_quat(DQuat::from_rotation_x(PI / 6.0).to_array());

    let rot_xy_box = RoiShape::Box {
        center: [6.0, 6.0, 2.5],
        half_extents: [2.0, 1.0, 0.0],
        rotation: q_z,
    };
    let mut store = RoiStore::open(&dir.path().join("oriented.sqlite")).unwrap();
    let saved = store
        .add_roi(Some("RotXY"), rot_xy_box, Some(0), Some([255, 0, 0]), true)
        .unwrap();
    let reloaded = store.get_roi(saved.id).unwrap().unwrap();
    assert_eq!(reloaded.shape.rotation_array(), q_z);

    let ctx = FijiDatasetContext {
        dims_xyz: [64, 64, 16],
        spacing_um: [0.5, 0.5, 1.0],
        timepoint_count: 2,
        default_z: 2,
    };
    let poly_bytes = encode_fiji_roi_xy("RotXY", rot_xy_box, 0, None, [255, 0, 0], ctx).unwrap();
    assert_eq!(poly_bytes[6], 0);
    let dec = decode_fiji_roi(&poly_bytes, "fb", ctx).unwrap().unwrap();
    let q_dec = DQuat::from_array(dec.shape.rotation_array());
    assert!(q_dec.dot(DQuat::from_array(q_z)).abs() > 0.9999);
    assert_eq!(dec.shape.flat_local_axis(), Some(2));
    assert!((dec.shape.half_extents()[0] - 2.0).abs() < 1e-3);
    assert!((dec.shape.half_extents()[1] - 1.0).abs() < 1e-3);

    let rot_xy_ell = RoiShape::Ellipsoid {
        center: [8.0, 8.0, 2.5],
        half_extents: [3.0, 1.5, 0.0],
        rotation: q_z,
    };
    let ell_bytes = encode_fiji_roi_xy("RotEll", rot_xy_ell, 0, None, [0, 255, 0], ctx).unwrap();
    assert_eq!(ell_bytes[6], 0);
    assert_eq!(i16::from_be_bytes([ell_bytes[16], ell_bytes[17]]), 64);

    let m4d_path = create_test_m4d(dir.path());
    let reader = PackageReader::open(&m4d_path).unwrap();
    let mut cache = ProfileBrickCache::default();
    let cancel = AtomicBool::new(false);
    let sp = [0.5, 0.5, 1.0];

    let obl_flat = RoiShape::Box {
        center: [7.5, 7.5, 12.5],
        half_extents: [2.0, 1.5, 0.0],
        rotation: q_obl,
    };
    let m_obl =
        measure_discrete_roi(&reader, &mut cache, obl_flat, 0, 0, sp, 1.0, &cancel).unwrap();
    assert!(m_obl.intensity.count > 0);
    assert!((m_obl.intensity.mean - 2000.0).abs() < 1e-6);
    assert!((m_obl.shape.area.unwrap() - 12.0).abs() < 1e-9);
    assert!((m_obl.int_den - 2000.0 * 12.0).abs() < 1e-3);

    let card_rot = RoiShape::Box {
        center: [7.5, 7.5, 12.5],
        half_extents: [2.0, 2.0, 0.0],
        rotation: q_z,
    };
    let m_card =
        measure_discrete_roi(&reader, &mut cache, card_rot, 0, 0, sp, 1.0, &cancel).unwrap();
    assert!(m_card.intensity.count > 0);
    assert!((m_card.intensity.mean - 2000.0).abs() < 1e-9);

    let rot_3d = RoiShape::Box {
        center: [7.5, 7.5, 15.0],
        half_extents: [1.5, 1.5, 2.0],
        rotation: q_z,
    };
    let m_3d = measure_discrete_roi(&reader, &mut cache, rot_3d, 0, 0, sp, 1.0, &cancel).unwrap();
    assert!(m_3d.intensity.count > 0);
    assert!((m_3d.intensity.mean - 2000.0).abs() < 1e-9);
    assert!((m_3d.shape.volume.unwrap() - 36.0).abs() < 1e-9);

    let overhang = RoiShape::Box {
        center: [0.0, 7.5, 15.0],
        half_extents: [4.0, 2.0, 2.0],
        rotation: q_z,
    };
    let m_oh = measure_discrete_roi(&reader, &mut cache, overhang, 0, 0, sp, 1.0, &cancel).unwrap();
    assert!(m_oh.intensity.count > 0);
    assert!((m_oh.shape.volume.unwrap() - 128.0).abs() < 1e-9);
}
