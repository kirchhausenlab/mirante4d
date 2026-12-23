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
