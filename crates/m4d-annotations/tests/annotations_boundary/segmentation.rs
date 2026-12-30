use crate::create_test_m4d;
use m4d_annotations::{
    AnnotationSessionDir, BrushParams, BrushShape, ConnectedFillParams, FillCriterion, FillScope,
    LabelChunkKey, MorphOp, MorphologyParams, SegmentationStore, TiffExportLayout,
    apply_brush_stroke, apply_morphology, connected_fill, export_labels_tiff_16bit,
    export_labels_tiff_range,
};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageReader, PackageWriter, PhysicalUnit,
};
use std::fs::File;
use std::io::BufReader;
use tempfile::tempdir;
use tiff::decoder::{Decoder, DecodingResult};
use uuid::Uuid;

#[test]
fn segmentation_brush_fill_all_morphology_ops_lod_undo_export_and_crash_recovery() {
    let dir = tempdir().unwrap();
    let pkg_path = create_test_m4d(dir.path());
    let reader = PackageReader::open(&pkg_path).unwrap();
    let pkg_id = reader.manifest().package_identifier;
    let scratch = dir.path().join("scratch");

    {
        let session = AnnotationSessionDir::create_new(Some(&scratch), pkg_id, "AnnSrc").unwrap();
        let mut seg = SegmentationStore::open(
            &session.segmentation_db_path(),
            reader.manifest().dimensions_xyz,
            reader.manifest().levels.clone(),
        )
        .unwrap();
        let ch = seg.create_channel("Cells").unwrap();
        let lbl1 = seg.allocate_label(ch.id, Some("Cell A")).unwrap();
        assert_eq!(lbl1.label_id, 1);

        apply_brush_stroke(
            &mut seg,
            &BrushParams {
                channel_id: ch.id,
                t: 0,
                label_id: lbl1.label_id,
                shape: BrushShape::Sphere3D,
                radius_voxels: 3.0,
                spacing_um: [0.5, 0.5, 1.0],
                physical_radius: false,
                only_unlabeled: false,
                erase_only_label: None,
            },
            &[[30.0, 30.0, 30.0]],
        )
        .unwrap();

        let l0 = seg
            .read_chunk(LabelChunkKey {
                channel: ch.id,
                t: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap();
        assert_eq!(l0[(30 * 64 + 30) * 64 + 30], 1);

        let l1 = seg
            .read_chunk(LabelChunkKey {
                channel: ch.id,
                t: 0,
                lod: 1,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap();
        assert_eq!(l1[(30 * 64 + 15) * 64 + 15], 1);

        let xz_fill = connected_fill(
            &mut seg,
            &reader,
            &ConnectedFillParams {
                seg_channel_id: ch.id,
                source_channel: 0,
                t: 0,
                label_id: 3,
                seed_voxel: [15, 15, 15],
                seed_ray_voxel: None,
                criterion: FillCriterion::RawRange {
                    min: 1500.0,
                    max: 2500.0,
                },
                max_radius_voxels: None,
                scope: FillScope::SliceXz,
                only_unlabeled: true,
                max_voxels: Some(50_000),
            },
        )
        .unwrap();
        assert_eq!(xz_fill.filled_voxels, 100);
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 16, 15]).unwrap(), 0);
        seg.undo().unwrap();

        let yz_fill = connected_fill(
            &mut seg,
            &reader,
            &ConnectedFillParams {
                seg_channel_id: ch.id,
                source_channel: 0,
                t: 0,
                label_id: 3,
                seed_voxel: [15, 15, 15],
                seed_ray_voxel: None,
                criterion: FillCriterion::RawRange {
                    min: 1500.0,
                    max: 2500.0,
                },
                max_radius_voxels: None,
                scope: FillScope::SliceYz,
                only_unlabeled: true,
                max_voxels: Some(50_000),
            },
        )
        .unwrap();
        assert_eq!(yz_fill.filled_voxels, 100);
        assert_eq!(seg.pick_label_at(ch.id, 0, [16, 15, 15]).unwrap(), 0);
        seg.undo().unwrap();

        let fill_res = connected_fill(
            &mut seg,
            &reader,
            &ConnectedFillParams {
                seg_channel_id: ch.id,
                source_channel: 0,
                t: 0,
                label_id: 2,
                seed_voxel: [15, 15, 15],
                seed_ray_voxel: None,
                criterion: FillCriterion::Relative {
                    percent: 50.0,
                    stored_min: 0.0,
                    stored_max: 65535.0,
                    invert: false,
                },
                max_radius_voxels: None,
                scope: FillScope::Volume3D,
                only_unlabeled: true,
                max_voxels: Some(50_000),
            },
        )
        .unwrap();
        assert_eq!(fill_res.filled_voxels, 1000);

        let base_morph = |op: MorphOp, radius: f64| MorphologyParams {
            channel_id: ch.id,
            t: 0,
            target_label: 2,
            op,
            radius,
            physical_radius: false,
            spacing_um: [0.5, 0.5, 1.0],
            overwrite_others: true,
        };

        apply_morphology(&mut seg, &base_morph(MorphOp::Dilate, 4.0)).unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [6, 15, 15]).unwrap(), 2);
        seg.undo().unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [6, 15, 15]).unwrap(), 0);

        apply_morphology(&mut seg, &base_morph(MorphOp::Erode, 2.0)).unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [10, 15, 15]).unwrap(), 0);
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 2);
        seg.undo().unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [10, 15, 15]).unwrap(), 2);

        apply_morphology(&mut seg, &base_morph(MorphOp::Open, 2.0)).unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 2);
        seg.undo().unwrap();

        apply_brush_stroke(
            &mut seg,
            &BrushParams {
                channel_id: ch.id,
                t: 0,
                label_id: 0,
                shape: BrushShape::Sphere3D,
                radius_voxels: 1.0,
                spacing_um: [1.0, 1.0, 1.0],
                physical_radius: false,
                only_unlabeled: false,
                erase_only_label: Some(2),
            },
            &[[15.0, 15.0, 15.0]],
        )
        .unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 0);
        apply_morphology(&mut seg, &base_morph(MorphOp::Close, 2.0)).unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 2);
        seg.undo().unwrap();
        seg.undo().unwrap();

        seg.undo().unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 0);
        seg.redo().unwrap();
        assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 2);

        apply_brush_stroke(
            &mut seg,
            &BrushParams {
                channel_id: ch.id,
                t: 1,
                label_id: 2,
                shape: BrushShape::Sphere3D,
                radius_voxels: 2.0,
                spacing_um: [1.0, 1.0, 1.0],
                physical_radius: false,
                only_unlabeled: false,
                erase_only_label: None,
            },
            &[[15.0, 15.0, 15.0]],
        )
        .unwrap();

        let stack_dir = dir.path().join("stacks3d");
        let stack_count = export_labels_tiff_range(
            &mut seg,
            ch.id,
            0,
            1,
            TiffExportLayout::Stack3D,
            &stack_dir,
            "cell",
        )
        .unwrap();
        assert_eq!(stack_count, 2);
        assert!(stack_dir.join("cell_t0000.tif").exists());
        assert!(stack_dir.join("cell_t0001.tif").exists());

        let tif_out = dir.path().join("exported_labels.tif");
        export_labels_tiff_16bit(&mut seg, ch.id, 0, &tif_out).unwrap();
        let mut dec = Decoder::new(BufReader::new(File::open(&tif_out).unwrap())).unwrap();
        dec.seek_to_image(15).unwrap();
        let DecodingResult::U16(slice15) = dec.read_image().unwrap() else {
            panic!("expected u16 TIFF slice");
        };
        assert_eq!(slice15[15 * 64 + 15], 2);

        let saved_db = dir.path().join("saved_seg.sqlite");
        seg.save_atomic(&saved_db).unwrap();
        assert!(saved_db.exists());
    }

    let recoverable = AnnotationSessionDir::find_recoverable(Some(&scratch), pkg_id);
    assert_eq!(recoverable.len(), 1);
    assert!(recoverable[0].has_segmentation);

    let mut recovered = AnnotationSessionDir::recover(&recoverable[0]).unwrap();
    let mut seg = SegmentationStore::open(
        &recovered.segmentation_db_path(),
        reader.manifest().dimensions_xyz,
        reader.manifest().levels.clone(),
    )
    .unwrap();
    assert_eq!(seg.pick_label_at(0, 0, [15, 15, 15]).unwrap(), 2);
    assert_eq!(seg.pick_label_at(0, 1, [15, 15, 15]).unwrap(), 2);

    recovered.mark_clean_close();
    drop(seg);
    drop(recovered);
    assert!(AnnotationSessionDir::find_recoverable(Some(&scratch), pkg_id).is_empty());
}

#[test]
fn iso_connected_fill_crosses_brick_boundaries_uses_forward_dda_only_and_absolute_rejects_outside()
{
    let dir = tempdir().unwrap();
    let pkg_dir = dir.path().join("iso_two_components.m4d");
    let dims = [128u32, 64, 64];
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "IsoTwoComp".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: dims,
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "ISO".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [0.0, 65535.0],
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut writer = PackageWriter::create(&pkg_dir, manifest).unwrap();
    let mut brick0 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    let mut brick1 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    let mut comp_a_count = 0usize;
    for z in 24..36u32 {
        for y in 24..36u32 {
            for x in 56..74u32 {
                comp_a_count += 1;
                if x < 64 {
                    brick0[((z as usize + 1) * 66 + (y as usize + 1)) * 66 + (x as usize + 1)] =
                        40000;
                } else {
                    let lx = (x - 64) as usize;
                    brick1[((z as usize + 1) * 66 + (y as usize + 1)) * 66 + (lx + 1)] = 40000;
                }
            }
            for x in 92..106u32 {
                let lx = (x - 64) as usize;
                brick1[((z as usize + 1) * 66 + (y as usize + 1)) * 66 + (lx + 1)] = 40000;
            }
        }
    }
    writer
        .write_brick_u16(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &brick0,
        )
        .unwrap();
    writer
        .write_brick_u16(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 1,
                by: 0,
                bz: 0,
            },
            &brick1,
        )
        .unwrap();
    let mut hist = vec![0u64; 65536];
    hist[0] = u64::from(dims[0] * dims[1] * dims[2]);
    writer.finish(&[hist], true).unwrap();

    let reader = PackageReader::open(&pkg_dir).unwrap();
    let mut seg = SegmentationStore::open(
        &dir.path().join("iso_seg.sqlite"),
        reader.manifest().dimensions_xyz,
        reader.manifest().levels.clone(),
    )
    .unwrap();
    let ch = seg.create_channel("ISO").unwrap();
    let lbl = seg.allocate_label(ch.id, Some("CompA")).unwrap();

    let abs_reject = connected_fill(
        &mut seg,
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [55, 30, 30],
            seed_ray_voxel: Some(([55.5, 30.5, 30.5], [1.0, 0.0, 0.0])),
            criterion: FillCriterion::RawRange {
                min: 30000.0,
                max: 50000.0,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: true,
            max_voxels: None,
        },
    )
    .unwrap();
    assert!(abs_reject.seed_rejected && abs_reject.filled_voxels == 0);

    let iso_backward_reject = connected_fill(
        &mut seg,
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [55, 30, 30],
            seed_ray_voxel: Some(([55.5, 30.5, 30.5], [-1.0, 0.0, 0.0])),
            criterion: FillCriterion::Iso {
                min: 30000.0,
                max: 50000.0,
                max_seed_search_voxels: 4.0,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: true,
            max_voxels: None,
        },
    )
    .unwrap();
    assert!(iso_backward_reject.seed_rejected && iso_backward_reject.filled_voxels == 0);

    let iso_ok = connected_fill(
        &mut seg,
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: lbl.label_id,
            seed_voxel: [54, 30, 30],
            seed_ray_voxel: Some(([54.8, 30.5, 30.5], [1.0, 0.0, 0.0])),
            criterion: FillCriterion::Iso {
                min: 30000.0,
                max: 50000.0,
                max_seed_search_voxels: 4.0,
            },
            max_radius_voxels: None,
            scope: FillScope::Volume3D,
            only_unlabeled: true,
            max_voxels: None,
        },
    )
    .unwrap();
    assert!(!iso_ok.seed_rejected);
    assert_eq!(iso_ok.filled_voxels, comp_a_count);
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [56, 30, 30]).unwrap(),
        lbl.label_id
    );
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [73, 30, 30]).unwrap(),
        lbl.label_id
    );
    assert_eq!(seg.pick_label_at(ch.id, 0, [98, 30, 30]).unwrap(), 0);
}
