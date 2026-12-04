use m4d_annotations::{LabelChunkKey, SegmentationStore};
use m4d_format::{BrickData, BrickKey, IntensityType, PackageReader};
use m4d_packaging::{
    BackgroundReplacementConfig, ChannelSourceConfig, ChannelSourceKind, PackagingConfig,
    PackagingError, SourceDataset, inspect_source, resolve_background_seeds, run_packaging,
};
use m4d_testkit::sources::{
    write_synthetic_float32_tiff_with_nan, write_synthetic_imagej_hyperstack,
    write_synthetic_mrc_f32, write_synthetic_ome_tiff, write_synthetic_tiff_dir_sequence,
};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::Gray16;
use tiff::tags::Tag;

#[test]
fn ome_tiff_mode_a_and_mode_b_produce_identical_v1_packages() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("stack.ome.tif");
    write_synthetic_ome_tiff(&src, 68, 68, 16, 2, 2);

    let insp = inspect_source(&src).unwrap();
    assert_eq!(insp.dimensions_xyz, [68, 68, 16]);
    assert_eq!(insp.timepoint_count, 2);
    assert_eq!(insp.channels.len(), 2);
    assert_eq!(insp.channels[0].label, "GFP");
    assert_eq!(insp.channels[1].label, "RFP");
    assert_eq!(insp.voxel_spacing_micrometers, Some([0.25, 0.25, 1.0]));
    assert_eq!(insp.time_step_seconds, Some(0.5));

    let out_a = dir.path().join("mode_a.m4d");
    let out_b = dir.path().join("mode_b.m4d");
    let cancel = Arc::new(AtomicBool::new(false));

    let mut cfg_a = PackagingConfig::default_for(src.clone(), out_a.clone());
    cfg_a.dataset_name = "OmeTest".to_string();
    cfg_a.target_intensity = IntensityType::U16;
    let res_a = run_packaging(&cfg_a, &cancel, None).unwrap();
    assert!(!res_a.used_mode_b);

    let mut cfg_b = cfg_a.clone();
    cfg_b.destination_path = out_b.clone();
    cfg_b.force_mode_b = true;
    let res_b = run_packaging(&cfg_b, &cancel, None).unwrap();
    assert!(res_b.used_mode_b);

    let rdr_a = PackageReader::open(&out_a).unwrap();
    let rdr_b = PackageReader::open(&out_b).unwrap();
    assert_eq!(rdr_a.manifest().levels, rdr_b.manifest().levels);
    assert!(rdr_a.manifest().levels.len() >= 2);
    assert_eq!(rdr_a.manifest().levels[1].scale_xyz, [2, 2, 1]);
    assert_eq!(rdr_a.histograms(), rdr_b.histograms());

    for lod in 0..rdr_a.manifest().levels.len() as u32 {
        let grid = rdr_a.manifest().levels[lod as usize].brick_grid_xyz();
        for t in 0..2 {
            for c in 0..2 {
                for bz in 0..grid[2] {
                    for by in 0..grid[1] {
                        for bx in 0..grid[0] {
                            let key = BrickKey {
                                t,
                                c,
                                lod,
                                bx,
                                by,
                                bz,
                            };
                            assert_eq!(
                                rdr_a.read_brick(key).unwrap(),
                                rdr_b.read_brick(key).unwrap(),
                                "mismatch at {key:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    let b0 = rdr_a
        .read_brick(BrickKey {
            t: 1,
            c: 1,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap();
    let BrickData::U16(v) = b0 else {
        panic!("expected U16 brick");
    };
    let expected = (2 * 10000 + 2 * 5000 + 5 * 40 + 7 * 20 + 3 * 80) as u16;
    assert_eq!(v[(4 * 66 + 8) * 66 + 6], expected);
    assert_eq!(rdr_a.histograms()[0].iter().sum::<u64>(), 68 * 68 * 16 * 2);
}

#[test]
fn imagej_hyperstack_multifile_tiff_dir_and_float32_nan_sanitization() {
    let dir = tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let ij_path = dir.path().join("hyperstack.tif");
    write_synthetic_imagej_hyperstack(&ij_path, 24, 20, 6, 2, 2);
    let ij_insp = inspect_source(&ij_path).unwrap();
    assert_eq!(ij_insp.dimensions_xyz, [24, 20, 6]);
    assert_eq!(ij_insp.channels.len(), 2);
    assert_eq!(ij_insp.timepoint_count, 2);
    assert_eq!(ij_insp.time_step_seconds, Some(2.0));
    let ij_dest = dir.path().join("ij.m4d");
    run_packaging(
        &PackagingConfig::default_for(ij_path, ij_dest.clone()),
        &cancel,
        None,
    )
    .unwrap();
    let ij_rdr = PackageReader::open(&ij_dest).unwrap();
    assert_eq!(ij_rdr.manifest().channels.len(), 2);
    assert_eq!(ij_rdr.manifest().timepoint_count, 2);

    let seq_dir = dir.path().join("seq_tiffs");
    write_synthetic_tiff_dir_sequence(&seq_dir, 20, 16, 4, 3);
    let seq_insp = inspect_source(&seq_dir).unwrap();
    assert_eq!(seq_insp.dimensions_xyz, [20, 16, 4]);
    assert_eq!(seq_insp.timepoint_count, 3);
    assert_eq!(seq_insp.file_count, 3);
    let seq_dest = dir.path().join("seq.m4d");
    run_packaging(
        &PackagingConfig::default_for(seq_dir, seq_dest.clone()),
        &cancel,
        None,
    )
    .unwrap();
    let seq_rdr = PackageReader::open(&seq_dest).unwrap();
    assert_eq!(seq_rdr.manifest().timepoint_count, 3);
    assert_eq!(seq_rdr.histograms()[0].iter().sum::<u64>(), 20 * 16 * 4 * 3);

    let f32_path = dir.path().join("nan_inf.tif");
    write_synthetic_float32_tiff_with_nan(&f32_path, 16, 16, 4);
    let f32_dest = dir.path().join("f32.m4d");
    run_packaging(
        &PackagingConfig::default_for(f32_path, f32_dest.clone()),
        &cancel,
        None,
    )
    .unwrap();
    let f32_rdr = PackageReader::open(&f32_dest).unwrap();
    let ch = &f32_rdr.manifest().channels[0];
    assert_eq!(ch.source_type, "f32");
    assert!(ch.valid_observed_range[0].is_finite());
    assert!(ch.valid_observed_range[1].is_finite());
    assert!(
        ch.valid_observed_range[0] < 0.0 && ch.valid_observed_range[1] > 5.0,
        "float32 observed domain must ignore NaN/Inf and capture finite bounds: {:?}",
        ch.valid_observed_range
    );
}

#[test]
fn mrc_f32_4d_packaging_background_replacement_and_cancellation() {
    let dir = tempdir().unwrap();
    let mrc_path = dir.path().join("tomo.mrc");
    write_synthetic_mrc_f32(&mrc_path, 32, 32, 16, 2);

    let insp = inspect_source(&mrc_path).unwrap();
    assert_eq!(insp.dimensions_xyz, [32, 32, 16]);
    assert_eq!(insp.timepoint_count, 2);
    let sp = insp.voxel_spacing_micrometers.unwrap();
    assert!((sp[0] - 0.05).abs() < 1e-6);

    let dest = dir.path().join("tomo.m4d");
    let cancel = Arc::new(AtomicBool::new(false));
    let mut cfg = PackagingConfig::default_for(mrc_path.clone(), dest.clone());
    cfg.target_intensity = IntensityType::U16;
    run_packaging(&cfg, &cancel, None).unwrap();

    let rdr = PackageReader::open(&dest).unwrap();
    assert_eq!(rdr.manifest().timepoint_count, 2);
    assert_eq!(rdr.histograms()[0].iter().sum::<u64>(), 32 * 32 * 16 * 2);

    let bg_tif = dir.path().join("bg.tif");
    {
        let file = File::create(&bg_tif).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        for z in 0..16u32 {
            let mut plane = vec![0u16; 16 * 16];
            for y in 4..12u32 {
                for x in 4..12u32 {
                    if (4..12).contains(&z) {
                        let interior_hole =
                            (7..=8).contains(&x) && (7..=8).contains(&y) && (7..=8).contains(&z);
                        plane[(y * 16 + x) as usize] = if interior_hole { 0 } else { 40000 };
                    }
                }
            }
            enc.write_image::<Gray16>(16, 16, &plane).unwrap();
        }
    }
    let bg_dest = dir.path().join("bg.m4d");
    let mut bg_cfg = PackagingConfig::default_for(bg_tif, bg_dest.clone());
    bg_cfg.background = BackgroundReplacementConfig {
        enabled: true,
        values: Vec::new(),
        seeds: Vec::new(),
        threshold: 0.0,
        replacement_value: 12345,
        dilation_radius: 1,
        share_with_other_channels: false,
    };
    run_packaging(&bg_cfg, &cancel, None).unwrap();
    let bg_rdr = PackageReader::open(&bg_dest).unwrap();
    let BrickData::U16(bv) = bg_rdr
        .read_brick(BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap()
    else {
        panic!("expected U16 brick");
    };
    assert_eq!(bv[(66 + 1) * 66 + 1], 12345);
    assert_eq!(bv[(5 * 66 + 5) * 66 + 5], 12345);
    assert_eq!(bv[(6 * 66 + 6) * 66 + 6], 40000);
    assert_eq!(bv[(8 * 66 + 8) * 66 + 8], 0);

    let cancelled_dest = dir.path().join("cancelled.m4d");
    let cancel_flag = Arc::new(AtomicBool::new(true));
    let cancel_cfg = PackagingConfig::default_for(mrc_path, cancelled_dest.clone());
    assert!(matches!(
        run_packaging(&cancel_cfg, &cancel_flag, None).unwrap_err(),
        PackagingError::Cancelled
    ));
    assert!(!cancelled_dest.exists());
}

#[test]
fn multi_channel_separate_sources_packaged_segmentation_and_shared_background() {
    let dir = tempdir().unwrap();
    let ch0_path = dir.path().join("ch0.ome.tif");
    let ch1_path = dir.path().join("ch1.ome.tif");
    let seg_path = dir.path().join("seg.tif");

    let write_single_channel_4d = |path: &Path, bg_val: u16, fg_val: u16| {
        let file = File::create(path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let ome_xml = r#"<?xml version="1.0" encoding="UTF-8"?><OME xmlns="http://www.openmicroscopy.org/Schemas/OME/2016-06"><Image ID="Image:0"><Pixels DimensionOrder="XYZCT" SizeX="16" SizeY="16" SizeZ="8" SizeC="1" SizeT="2" PhysicalSizeX="0.2" PhysicalSizeY="0.2" PhysicalSizeZ="0.5" PhysicalSizeXUnit="um"><Channel ID="Channel:0" Name="Ch"/></Pixels></Image></OME>"#;
        let mut first = true;
        for t in 0..2u32 {
            for z in 0..8u32 {
                let mut plane = vec![bg_val; 16 * 16];
                for y in 4..12u32 {
                    for x in 4..12u32 {
                        if (2..6).contains(&z) {
                            plane[(y * 16 + x) as usize] = fg_val + (t as u16) * 100;
                        }
                    }
                }
                let mut img = enc.new_image::<Gray16>(16, 16).unwrap();
                if first {
                    img.encoder()
                        .write_tag(Tag::ImageDescription, ome_xml)
                        .unwrap();
                    first = false;
                }
                img.write_data(&plane).unwrap();
            }
        }
    };

    write_single_channel_4d(&ch0_path, 50, 30000);
    write_single_channel_4d(&ch1_path, 700, 45000);

    {
        let file = File::create(&seg_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        for z in 0..8u32 {
            let mut plane = vec![0u16; 16 * 16];
            for y in 5..11u32 {
                for x in 5..11u32 {
                    if (2..6).contains(&z) {
                        plane[(y * 16 + x) as usize] = if x < 8 { 1 } else { 2 };
                    }
                }
            }
            enc.write_image::<Gray16>(16, 16, &plane).unwrap();
        }
    }

    let (ds0, _) = SourceDataset::open(&ch0_path).unwrap();
    let resolved = resolve_background_seeds(&ds0, 0, 0, &[[0, 0, 0], [6, 6, 3]]).unwrap();
    assert_eq!(resolved.len(), 2);
    assert_eq!(resolved[0].value, 50.0);
    assert_eq!(resolved[1].value, 30000.0);

    let dest = dir.path().join("multi.m4d");
    let mut cfg = PackagingConfig::default_for(ch0_path.clone(), dest.clone());
    cfg.dataset_name = "MultiDataset".to_string();
    cfg.channels = vec![
        ChannelSourceConfig {
            source_path: ch0_path,
            label: "Actin".to_string(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundReplacementConfig {
                enabled: true,
                values: Vec::new(),
                seeds: vec![[0, 0, 0]],
                threshold: 0.0,
                replacement_value: 0,
                dilation_radius: 0,
                share_with_other_channels: true,
            },
        },
        ChannelSourceConfig {
            source_path: ch1_path,
            label: "Membrane".to_string(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundReplacementConfig::default(),
        },
        ChannelSourceConfig {
            source_path: seg_path,
            label: "Nuclei".to_string(),
            kind: ChannelSourceKind::Segmentation,
            repeat_across_time: true,
            background: BackgroundReplacementConfig::default(),
        },
    ];

    let cancel = Arc::new(AtomicBool::new(false));
    let out = run_packaging(&cfg, &cancel, None).unwrap();
    assert!(out.warnings.is_empty());

    let rdr = PackageReader::open(&dest).unwrap();
    assert_eq!(rdr.manifest().channels.len(), 2);
    assert_eq!(rdr.manifest().packaged_segmentations.len(), 1);

    let BrickData::U16(b0) = rdr
        .read_brick(BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap()
    else {
        panic!("expected U16");
    };
    let BrickData::U16(b1) = rdr
        .read_brick(BrickKey {
            t: 0,
            c: 1,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap()
    else {
        panic!("expected U16");
    };
    assert_eq!(b0[(66 + 1) * 66 + 1], 0);
    assert_eq!(b1[(66 + 1) * 66 + 1], 0);
    assert_eq!(b0[(4 * 66 + 6) * 66 + 6], 30000);
    assert_eq!(b1[(4 * 66 + 6) * 66 + 6], 45000);

    let seg_db = dest.join(&rdr.manifest().packaged_segmentations[0].relative_path);
    let mut seg_store = SegmentationStore::open(
        &seg_db,
        rdr.manifest().dimensions_xyz,
        rdr.manifest().levels.clone(),
    )
    .unwrap();
    let channels = seg_store.list_channels().unwrap();
    let cid = channels[0].id;
    assert_eq!(seg_store.list_labels(cid).unwrap().len(), 2);

    for t in 0..2u32 {
        let chunk = seg_store
            .read_chunk(LabelChunkKey {
                channel: cid,
                t,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap();
        assert_eq!(chunk[(3 * 64 + 6) * 64 + 6], 1);
        assert_eq!(chunk[(3 * 64 + 6) * 64 + 9], 2);
        assert_eq!(chunk[0], 0);
    }
}

#[test]
fn u8_packaging_output_and_background_replacement_threshold_with_explicit_values() {
    let dir = tempdir().unwrap();
    let src_path = dir.path().join("u8_bg.tif");
    let ome_xml = r#"<?xml version="1.0" encoding="UTF-8"?><OME xmlns="http://www.openmicroscopy.org/Schemas/OME/2016-06"><Image ID="Image:0"><Pixels DimensionOrder="XYZCT" SizeX="16" SizeY="16" SizeZ="8" SizeC="1" SizeT="1" PhysicalSizeX="0.25" PhysicalSizeY="0.25" PhysicalSizeZ="0.5" PhysicalSizeXUnit="um"><Channel ID="Channel:0" Name="Ch0"/></Pixels></Image></OME>"#;
    {
        let file = File::create(&src_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        for z in 0..8u32 {
            let mut plane = vec![102u16; 16 * 16];
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let idx = (y * 16 + x) as usize;
                    if (5..11).contains(&x) && (5..11).contains(&y) && (2..6).contains(&z) {
                        plane[idx] = 40000;
                    } else if x == 0 && y == 0 {
                        plane[idx] = 100;
                    } else if x == 1 && y == 0 {
                        plane[idx] = 105;
                    }
                }
            }
            let mut img = enc.new_image::<Gray16>(16, 16).unwrap();
            if z == 0 {
                img.encoder()
                    .write_tag(tiff::tags::Tag::ImageDescription, ome_xml)
                    .unwrap();
            }
            img.write_data(&plane).unwrap();
        }
    }

    let dest = dir.path().join("out_u8.m4d");
    let mut cfg = PackagingConfig::default_for(src_path, dest.clone());
    cfg.target_intensity = IntensityType::U8;
    cfg.background = BackgroundReplacementConfig {
        enabled: true,
        values: vec![100.0],
        seeds: Vec::new(),
        threshold: 5.0,
        replacement_value: 0,
        dilation_radius: 0,
        share_with_other_channels: false,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    run_packaging(&cfg, &cancel, None).unwrap();

    let rdr = PackageReader::open(&dest).unwrap();
    assert_eq!(rdr.manifest().intensity_type, IntensityType::U8);
    let BrickData::U8(b0) = rdr
        .read_brick(BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap()
    else {
        panic!("expected U8 brick payload");
    };
    assert_eq!(b0[(66 + 1) * 66 + 1], 0);
    assert_eq!(b0[(66 + 1) * 66 + 2], 0);
    assert_eq!(b0[(66 + 1) * 66 + 3], 0);
    assert!(b0[(4 * 66 + 7) * 66 + 7] > 200);
}
