use m4d_annotations::{LabelChunkKey, SegmentationStore};
use m4d_format::{BrickData, BrickKey, IntensityType, PackageReader};
use m4d_packaging::{
    BackgroundMaskConfig, ChannelSourceConfig, ChannelSourceKind, PackagingConfig, PackagingError,
    SourceDataset, detect_border_padding, inspect_source, inspect_sources,
    resolve_background_seeds, run_packaging,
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
    let BrickData::U16 { voxels: v, .. } = b0 else {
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
    bg_cfg.background = BackgroundMaskConfig {
        values: vec![0.0],
        seeds: Vec::new(),
        remove_nonfinite: false,
        dilation_radius: 1,
        share_with_other_channels: false,
    };
    run_packaging(&bg_cfg, &cancel, None).unwrap();
    let bg_rdr = PackageReader::open(&bg_dest).unwrap();
    let brick = bg_rdr
        .read_brick(BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap();
    assert!(!brick.is_core_voxel_valid(0, 0, 0));
    assert!(!brick.is_core_voxel_valid(4, 4, 4));
    assert!(brick.is_core_voxel_valid(5, 5, 5));
    assert!(brick.is_core_voxel_valid(7, 7, 7));
    let BrickData::U16 {
        voxels: bv,
        valid_mask,
    } = brick
    else {
        panic!("expected U16 brick");
    };
    assert!(valid_mask.is_some());
    assert_eq!(bv[(6 * 66 + 6) * 66 + 6], 40000);
    assert_eq!(bv[(8 * 66 + 8) * 66 + 8], 0);
    assert_eq!(bv[(5 * 66 + 5) * 66 + 5], 40000);
    assert_eq!(bg_rdr.histograms()[0].iter().sum::<u64>(), 6 * 6 * 6);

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
            source_paths: vec![ch0_path],
            label: "Actin".to_string(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundMaskConfig {
                values: Vec::new(),
                seeds: vec![[0, 0, 0]],
                remove_nonfinite: false,
                dilation_radius: 0,
                share_with_other_channels: true,
            },
        },
        ChannelSourceConfig {
            source_paths: vec![ch1_path],
            label: "Membrane".to_string(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
        ChannelSourceConfig {
            source_paths: vec![seg_path],
            label: "Nuclei".to_string(),
            kind: ChannelSourceKind::Segmentation,
            repeat_across_time: true,
            background: BackgroundMaskConfig::default(),
        },
    ];

    let cancel = Arc::new(AtomicBool::new(false));
    let out = run_packaging(&cfg, &cancel, None).unwrap();
    assert!(out.warnings.is_empty());

    let rdr = PackageReader::open(&dest).unwrap();
    assert_eq!(rdr.manifest().channels.len(), 2);
    assert_eq!(rdr.manifest().packaged_segmentations.len(), 1);

    let d0 = rdr
        .read_brick(BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap();
    let d1 = rdr
        .read_brick(BrickKey {
            t: 0,
            c: 1,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap();
    assert!(!d0.is_core_voxel_valid(0, 0, 0));
    assert!(!d1.is_core_voxel_valid(0, 0, 0));
    assert!(d0.is_core_voxel_valid(5, 5, 3));
    assert!(d1.is_core_voxel_valid(5, 5, 3));
    let BrickData::U16 { voxels: b0, .. } = d0 else {
        panic!("expected U16");
    };
    let BrickData::U16 { voxels: b1, .. } = d1 else {
        panic!("expected U16");
    };
    assert_eq!(b0[(4 * 66 + 6) * 66 + 6], 30000);
    assert_eq!(b1[(4 * 66 + 6) * 66 + 6], 45000);

    let seg_db = dest.join(&rdr.manifest().packaged_segmentations[0].relative_path);
    let seg_bytes = std::fs::read(&seg_db).unwrap();
    assert_eq!(&seg_bytes[18..20], &[1, 1]);
    assert!(!seg_db.with_extension("sqlite-wal").exists());
    assert!(!seg_db.with_extension("sqlite-shm").exists());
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
fn u8_packaging_output_and_multi_value_autodetect_dilation_and_t0_reuse() {
    let dir = tempdir().unwrap();
    let src_path = dir.path().join("u8_multi_pad.ome.tif");
    let ome_xml = r#"<?xml version="1.0" encoding="UTF-8"?><OME xmlns="http://www.openmicroscopy.org/Schemas/OME/2016-06"><Image ID="Image:0"><Pixels DimensionOrder="XYZCT" SizeX="72" SizeY="40" SizeZ="12" SizeC="1" SizeT="2" PhysicalSizeX="0.25" PhysicalSizeY="0.25" PhysicalSizeZ="0.5" PhysicalSizeXUnit="um"><Channel ID="Channel:0" Name="Ch0"/></Pixels></Image></OME>"#;
    let [nx, ny, nz] = [72u32, 40u32, 12u32];
    {
        let file = File::create(&src_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let mut first = true;
        for t in 0..2u32 {
            for z in 0..nz {
                let mut plane = vec![0u16; (nx * ny) as usize];
                for y in 0..ny {
                    for x in 0..nx {
                        let idx = (y * nx + x) as usize;
                        if z < 3 {
                            plane[idx] = 999;
                        } else if (8..66).contains(&x)
                            && (6..34).contains(&y)
                            && (3..10).contains(&z)
                        {
                            let val = 20000 + ((x * 37 + y * 53 + z * 97 + t * 500) % 15000);
                            plane[idx] = val as u16;
                        } else if t == 1 && (4..8).contains(&x) && (10..20).contains(&y) && z == 5 {
                            plane[idx] = 32000;
                        } else {
                            plane[idx] = 100;
                        }
                    }
                }
                let mut img = enc.new_image::<Gray16>(nx, ny).unwrap();
                if first {
                    img.encoder()
                        .write_tag(tiff::tags::Tag::ImageDescription, ome_xml)
                        .unwrap();
                    first = false;
                }
                img.write_data(&plane).unwrap();
            }
        }
    }

    let (ds, _) = SourceDataset::open(&src_path).unwrap();
    let detected = detect_border_padding(&ds, &[0]).unwrap();
    assert!(
        detected
            .iter()
            .any(|c| !c.is_nonfinite && (c.value - 100.0).abs() < 1e-6),
        "expected border padding 100 in {detected:?}"
    );
    assert!(
        detected
            .iter()
            .any(|c| !c.is_nonfinite && (c.value - 999.0).abs() < 1e-6),
        "expected z=0..3 bad slab padding 999 in {detected:?}"
    );
    assert!(
        detected.iter().all(|c| c.value < 5000.0),
        "noisy interior must not be detected as padding: {detected:?}"
    );

    let dest = dir.path().join("out_u8.m4d");
    let mut cfg = PackagingConfig::default_for(src_path, dest.clone());
    cfg.target_intensity = IntensityType::U8;
    cfg.background = BackgroundMaskConfig {
        values: detected
            .iter()
            .filter(|c| !c.is_nonfinite)
            .map(|c| c.value)
            .collect(),
        seeds: Vec::new(),
        remove_nonfinite: false,
        dilation_radius: 1,
        share_with_other_channels: false,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    run_packaging(&cfg, &cancel, None).unwrap();

    let rdr = PackageReader::open(&dest).unwrap();
    assert_eq!(rdr.manifest().intensity_type, IntensityType::U8);

    let mut expected_valid = 0u64;
    let is_raw_fg = |x: u32, y: u32, z: u32| -> bool {
        (8..66).contains(&x) && (6..34).contains(&y) && (3..10).contains(&z)
    };
    let is_eroded_fg = |x: u32, y: u32, z: u32| -> bool {
        for dz in -1i32..=1 {
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let nx_i = x as i32 + dx;
                    let ny_i = y as i32 + dy;
                    let nz_i = z as i32 + dz;
                    if nx_i >= 0
                        && nx_i < nx as i32
                        && ny_i >= 0
                        && ny_i < ny as i32
                        && nz_i >= 0
                        && nz_i < nz as i32
                        && !is_raw_fg(nx_i as u32, ny_i as u32, nz_i as u32)
                    {
                        return false;
                    }
                }
            }
        }
        true
    };

    for t in 0..2u32 {
        let b0 = rdr
            .read_brick(BrickKey {
                t,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap();
        let b1 = rdr
            .read_brick(BrickKey {
                t,
                c: 0,
                lod: 0,
                bx: 1,
                by: 0,
                bz: 0,
            })
            .unwrap();
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let exp = is_eroded_fg(x, y, z);
                    if exp {
                        expected_valid += 1;
                    }
                    let got = if x < 64 {
                        b0.is_core_voxel_valid(x, y, z)
                    } else {
                        b1.is_core_voxel_valid(x - 64, y, z)
                    };
                    assert_eq!(got, exp, "mask mismatch at t={t} ({x},{y},{z})");
                }
            }
        }
        assert!(
            !b0.is_core_voxel_valid(6, 15, 5),
            "t=0 mask must be reused at t={t}"
        );
        if let BrickData::U8 { voxels, valid_mask } = &b1 {
            assert!(valid_mask.is_some());
            assert!(b1.is_core_voxel_valid(0, 15, 5));
            let val_at_boundary = voxels[(6 * 66 + 16) * 66 + 2];
            assert!(val_at_boundary > 0, "push-pull must fill boundary halo");
        }
    }

    assert_eq!(rdr.histograms()[0].iter().sum::<u64>(), expected_valid);
    assert!(
        rdr.manifest().channels[0].valid_observed_range[0] >= 20000.0,
        "calibration must exclude masked padding values: {:?}",
        rdr.manifest().channels[0].valid_observed_range
    );

    if rdr.manifest().levels.len() > 1 {
        let coarse = rdr
            .read_brick(BrickKey {
                t: 0,
                c: 0,
                lod: 1,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap();
        assert!(!coarse.is_core_voxel_valid(0, 0, 0));
        assert!(coarse.is_core_voxel_valid(15, 10, 6));
    }
}

#[test]
fn large_tiff_slice_sequence_does_not_leak_file_descriptors() {
    let dir = tempdir().unwrap();
    let seq_dir = dir.path().join("seq_200");
    std::fs::create_dir_all(&seq_dir).unwrap();
    let (w, h, n_slices) = (16u32, 16u32, 200u32);
    for z in 0..n_slices {
        let p = seq_dir.join(format!("slice_{z:05}.tif"));
        let f = std::fs::File::create(&p).unwrap();
        let mut enc = TiffEncoder::new(f).unwrap();
        let pixels: Vec<u8> = (0..(w * h) as usize)
            .map(|i| ((i as u32 + z) % 250) as u8)
            .collect();
        enc.write_image::<tiff::encoder::colortype::Gray8>(w, h, &pixels)
            .unwrap();
    }

    #[cfg(target_os = "linux")]
    let fd_count = || -> usize {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(Result::ok)
            .count()
    };

    #[cfg(target_os = "linux")]
    let fds_before = fd_count();

    let (ds, insp) = SourceDataset::open(&seq_dir).unwrap();
    assert_eq!(insp.dimensions_xyz, [w, h, n_slices]);
    let _ = detect_border_padding(&ds, &[0]).unwrap();
    drop(ds);

    let out_pkg = dir.path().join("seq_200.m4d");
    let mut cfg = PackagingConfig::default_for(seq_dir.clone(), out_pkg.clone());
    cfg.dataset_name = "Seq200".into();
    cfg.target_intensity = IntensityType::U8;
    let cancel = Arc::new(AtomicBool::new(false));
    let out = run_packaging(&cfg, &cancel, None).unwrap();
    assert_eq!(out.manifest.dimensions_xyz, [w, h, n_slices]);

    #[cfg(target_os = "linux")]
    {
        let fds_after = fd_count();
        assert!(
            fds_after <= fds_before + 16,
            "packaging 200 single-page TIFF slices leaked file descriptors: before={fds_before}, after={fds_after}"
        );
    }
}

#[test]
fn multi_file_channel_subset_natural_order_and_dedup() {
    let dir = tempdir().unwrap();
    let shared_dir = dir.path().join("shared_capture");
    std::fs::create_dir_all(&shared_dir).unwrap();

    let write_const_stack = |name: &str, w: u32, h: u32, z_count: u32, val: u16| {
        let p = shared_dir.join(name);
        let f = File::create(&p).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(f)).unwrap();
        let plane = vec![val; (w * h) as usize];
        for _ in 0..z_count {
            enc.write_image::<Gray16>(w, h, &plane).unwrap();
        }
        p
    };

    let ch_a_t1 = write_const_stack("chA_t1.tif", 16, 16, 4, 1000);
    let ch_a_t2 = write_const_stack("chA_t2.tif", 16, 16, 4, 2000);
    let ch_a_t10 = write_const_stack("chA_t10.tif", 16, 16, 4, 3000);
    let ch_b_t1 = write_const_stack("chB_t1.tif", 16, 16, 4, 4000);
    let ch_b_t2 = write_const_stack("chB_t2.tif", 16, 16, 4, 5000);
    let ch_b_t10 = write_const_stack("chB_t10.tif", 16, 16, 4, 6000);
    let _unrelated_size = write_const_stack("unrelated_99x99.tif", 24, 24, 2, 123);
    std::fs::write(shared_dir.join("notes.txt"), "ignored").unwrap();
    let mrc_path = dir.path().join("other.mrc");
    write_synthetic_mrc_f32(&mrc_path, 16, 16, 4, 1);

    assert!(matches!(
        SourceDataset::open_paths(&[]),
        Err(PackagingError::UnsupportedSource(_))
    ));
    assert!(matches!(
        SourceDataset::open_paths(&[ch_a_t1.clone(), mrc_path]),
        Err(PackagingError::UnsupportedSource(_))
    ));

    let insp_a = inspect_sources(&[
        ch_a_t10.clone(),
        ch_a_t2.clone(),
        ch_a_t1.clone(),
        ch_a_t2.clone(),
    ])
    .unwrap();
    assert_eq!(insp_a.dimensions_xyz, [16, 16, 4]);
    assert_eq!(insp_a.timepoint_count, 3);
    assert_eq!(insp_a.file_count, 3);

    let out_pkg = dir.path().join("subset_channels.m4d");
    let mut cfg = PackagingConfig::default_for(ch_a_t1.clone(), out_pkg.clone());
    cfg.dataset_name = "SubsetChannels".into();
    cfg.target_intensity = IntensityType::U16;
    cfg.channels = vec![
        ChannelSourceConfig {
            source_paths: vec![ch_a_t10, ch_a_t1, ch_a_t2],
            label: String::new(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
        ChannelSourceConfig {
            source_paths: vec![ch_b_t2, ch_b_t10, ch_b_t1],
            label: String::new(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
    ];

    let cancel = Arc::new(AtomicBool::new(false));
    let out = run_packaging(&cfg, &cancel, None).unwrap();
    assert_eq!(out.manifest.timepoint_count, 3);
    assert_eq!(out.manifest.channels.len(), 2);
    assert_eq!(out.manifest.channels[0].label, "Channel 1");
    assert_eq!(out.manifest.channels[1].label, "Channel 2");

    let rdr = PackageReader::open(&out_pkg).unwrap();
    let read_voxel = |t: u32, c: u32| -> u16 {
        match rdr
            .read_brick(BrickKey {
                t,
                c,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap()
        {
            BrickData::Constant(v) => v,
            BrickData::U16 { voxels, .. } => voxels[(66 + 1) * 66 + 1],
            other => panic!("expected U16 brick, got {other:?}"),
        }
    };
    assert_eq!(read_voxel(0, 0), 1000);
    assert_eq!(read_voxel(1, 0), 2000);
    assert_eq!(read_voxel(2, 0), 3000);
    assert_eq!(read_voxel(0, 1), 4000);
    assert_eq!(read_voxel(1, 1), 5000);
    assert_eq!(read_voxel(2, 1), 6000);
}
