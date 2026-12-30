use m4d_format::os::{
    local_disk_scratch_root, open_exclusive_lock, read_exact_at, system_memory, write_all_at,
    write_file_atomic,
};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_MASK_WORDS, BRICK_PAYLOAD_VOXELS, BrickData, BrickKey,
    ChannelInfo, EncodedBrickKind, EncodedBrickPayload, FORMAT_VERSION, FormatError, IntensityType,
    Manifest, PackageReader, PackageWriter, PhysicalUnit, auto_contrast_window,
    compute_anisotropy_aware_levels, encode_masked_brick_u8, encode_masked_brick_u16,
};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use uuid::Uuid;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join("v1_minimal.m4d")
}

fn should_update_goldens() -> bool {
    matches!(
        std::env::var("M4D_UPDATE_GOLDENS").as_deref(),
        Ok("1" | "true" | "TRUE" | "yes")
    )
}

fn make_manifest(dims: [u32; 3], t_count: u32, itype: IntensityType, id: Uuid) -> Manifest {
    let levels = compute_anisotropy_aware_levels(dims, Some([0.1, 0.1, 0.25]));
    Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: id,
        dataset_name: "Synthetic".to_string(),
        dataset_description: "Format boundary test".to_string(),
        dimensions_xyz: dims,
        timepoint_count: t_count,
        voxel_spacing_micrometers: Some([0.1, 0.1, 0.25]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: Some(0.5),
        glass_reference: None,
        intensity_type: itype,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels,
        channels: vec![ChannelInfo {
            label: "488".to_string(),
            source_type: match itype {
                IntensityType::U8 => "u8",
                IntensityType::U16 => "u16",
            }
            .to_string(),
            package_range: [0, itype.max_value()],
            source_range: [0.0, f64::from(itype.max_value())],
            valid_observed_range: [0.0, f64::from(itype.max_value())],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    }
}

#[test]
fn v1_u16_u8_multishard_constant_omission_and_crc_corruption_rejection() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("synth_u16.m4d");
    let manifest = make_manifest([128, 64, 64], 2, IntensityType::U16, Uuid::new_v4());
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();

    let mut varied0 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    let mut varied1 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    for i in 0..BRICK_PAYLOAD_VOXELS {
        varied0[i] = ((i * 17) % 4096) as u16;
        varied1[i] = ((i * 31 + 7) % 8192) as u16;
    }
    let constant = vec![42u16; BRICK_PAYLOAD_VOXELS];

    let k0 = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let k1 = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 1,
        by: 0,
        bz: 0,
    };
    let k2 = BrickKey {
        t: 1,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    writer.write_brick_u16(k0, &varied0).unwrap();
    writer.write_brick_u16(k1, &constant).unwrap();
    writer.start_new_shard().unwrap();
    writer.write_brick_u16(k2, &varied1).unwrap();

    let mut hist = vec![0u64; IntensityType::U16.histogram_bins()];
    hist[10] = 100;
    hist[500] = 900;
    let published = writer.finish(&[hist], false).unwrap();
    assert_eq!(published, dest);

    let reader = PackageReader::open(&dest).unwrap();
    assert_eq!(reader.manifest().format_version, 1);
    assert_eq!(reader.manifest().shard_count, 2);
    assert_eq!(reader.manifest().levels[1].scale_xyz, [2, 2, 1]);

    let rec0 = reader.lookup_brick(k0).unwrap();
    assert!(!rec0.is_constant());
    assert_eq!(rec0.shard_id, 0);
    assert_eq!((rec0.min_val, rec0.max_val), (0, 4095));

    let rec1 = reader.lookup_brick(k1).unwrap();
    assert!(rec1.is_constant());
    assert_eq!(rec1.compressed_len, 0);
    assert_eq!((rec1.min_val, rec1.max_val), (42, 42));

    let rec2 = reader.lookup_brick(k2).unwrap();
    assert!(!rec2.is_constant());
    assert_eq!(rec2.shard_id, 1);

    assert_eq!(
        reader.read_brick(k0).unwrap(),
        BrickData::U16 {
            voxels: varied0,
            valid_mask: None,
        }
    );
    assert_eq!(reader.read_brick(k1).unwrap(), BrickData::Constant(42));
    assert_eq!(
        reader.read_brick(k2).unwrap(),
        BrickData::U16 {
            voxels: varied1,
            valid_mask: None,
        }
    );
    assert_eq!(
        auto_contrast_window(&reader.histograms()[0], 0.01),
        [10.0, 500.0]
    );

    let shard_path = dest.join("shards").join("s000000.bin");
    let mut corrupt = std::fs::read(&shard_path).unwrap();
    corrupt[0] ^= 0xFF;
    std::fs::write(&shard_path, corrupt).unwrap();
    assert!(matches!(
        reader.read_brick(k0).unwrap_err(),
        FormatError::ChecksumMismatch(_)
    ));

    let hist_path = dest.join("histograms.bin");
    let orig_hist = std::fs::read(&hist_path).unwrap();
    let mut bad_hist = orig_hist.clone();
    bad_hist[24] ^= 0x01;
    std::fs::write(&hist_path, bad_hist).unwrap();
    assert!(PackageReader::open(&dest).is_err());
    std::fs::write(&hist_path, orig_hist).unwrap();

    let idx_path = dest.join("index.bin");
    let mut bad_idx = std::fs::read(&idx_path).unwrap();
    bad_idx[40] ^= 0x01;
    std::fs::write(&idx_path, bad_idx).unwrap();
    assert!(PackageReader::open(&dest).is_err());

    let u8_dest = dir.path().join("synth_u8.m4d");
    let u8_manifest = make_manifest([64, 64, 64], 1, IntensityType::U8, Uuid::new_v4());
    let mut u8_writer = PackageWriter::create(&u8_dest, u8_manifest).unwrap();
    let mut u8_brick = vec![0u8; BRICK_PAYLOAD_VOXELS];
    for (i, v) in u8_brick.iter_mut().enumerate() {
        *v = (i % 251) as u8;
    }
    u8_writer.write_brick_u8(k0, &u8_brick).unwrap();
    let mut u8_hist = vec![0u64; 256];
    u8_hist[120] = 64 * 64 * 64;
    u8_writer.finish(&[u8_hist], true).unwrap();
    let u8_reader = PackageReader::open(&u8_dest).unwrap();
    assert_eq!(
        u8_reader.read_brick(k0).unwrap(),
        BrickData::U8 {
            voxels: u8_brick,
            valid_mask: None,
        }
    );
}

#[test]
fn v1_binary_container_golden_matches_schema_and_deterministic_bytes() {
    let fixed_id = Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap();
    let dir = tempdir().unwrap();
    let actual_pkg = dir.path().join("v1_minimal.m4d");
    let manifest = make_manifest([64, 64, 64], 1, IntensityType::U8, fixed_id);
    let mut writer = PackageWriter::create(&actual_pkg, manifest).unwrap();
    let mut brick = vec![0u8; BRICK_PAYLOAD_VOXELS];
    for lz in 0..66usize {
        for ly in 0..66usize {
            for lx in 0..66usize {
                brick[(lz * 66 + ly) * 66 + lx] = ((lx + ly * 3 + lz * 7) % 256) as u8;
            }
        }
    }
    let key = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    writer.write_brick_u8(key, &brick).unwrap();
    let hist = vec![1024u64; 256];
    writer.finish(&[hist], true).unwrap();

    let gdir = golden_dir();
    let files = [
        "manifest.json",
        "index.bin",
        "histograms.bin",
        "shards/s000000.bin",
    ];
    if should_update_goldens() {
        std::fs::create_dir_all(gdir.join("shards")).unwrap();
        for rel in files {
            std::fs::copy(actual_pkg.join(rel), gdir.join(rel)).unwrap();
        }
    } else {
        for rel in files {
            let expected = std::fs::read(gdir.join(rel)).unwrap_or_else(|e| {
                panic!(
                    "missing format golden {} ({e}); run with M4D_UPDATE_GOLDENS=1",
                    gdir.join(rel).display()
                )
            });
            let actual = std::fs::read(actual_pkg.join(rel)).unwrap();
            assert_eq!(
                actual, expected,
                "v1 binary golden mismatch in {rel}; schema or serialization drifted"
            );
        }
    }

    let reader = PackageReader::open(&gdir).unwrap();
    assert_eq!(reader.manifest().package_identifier, fixed_id);
    assert_eq!(
        reader.read_brick(key).unwrap(),
        BrickData::U8 {
            voxels: brick,
            valid_mask: None,
        }
    );
}

#[test]
fn anisotropy_aware_levels_and_exclusive_lock_contention() {
    let iso = compute_anisotropy_aware_levels([256, 256, 256], Some([1.0, 1.0, 1.0]));
    assert_eq!(iso.len(), 3);
    assert_eq!(iso[0].scale_xyz, [1, 1, 1]);
    assert_eq!(iso[1].scale_xyz, [2, 2, 2]);
    assert_eq!(iso[2].scale_xyz, [4, 4, 4]);

    let aniso = compute_anisotropy_aware_levels([512, 512, 64], Some([0.1, 0.1, 0.5]));
    assert_eq!(aniso[0].scale_xyz, [1, 1, 1]);
    assert_eq!(aniso[1].scale_xyz, [2, 2, 1]);
    assert_eq!(aniso[2].scale_xyz, [4, 4, 1]);
    assert_eq!(aniso[3].scale_xyz, [8, 8, 2]);
    assert_eq!(aniso[3].dimensions_xyz, [64, 64, 32]);

    let dir = tempdir().unwrap();
    let lock_path = dir.path().join("session.lock");
    let first = open_exclusive_lock(&lock_path).unwrap();
    assert!(open_exclusive_lock(&lock_path).is_err());
    drop(first);
    assert!(open_exclusive_lock(&lock_path).is_ok());

    let io_path = dir.path().join("sample.bin");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&io_path)
        .unwrap();
    write_all_at(&file, b"WORLD", 5).unwrap();
    write_all_at(&file, b"HELLO", 0).unwrap();
    let mut out = [0u8; 10];
    read_exact_at(&file, &mut out, 0).unwrap();
    assert_eq!(&out, b"HELLOWORLD");

    let target = dir.path().join("published.bin");
    write_file_atomic(&target, b"first", false).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"first");
    assert!(write_file_atomic(&target, b"second", false).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"first");
    write_file_atomic(&target, b"second", true).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"second");

    let mem = system_memory();
    assert!(
        mem.total_bytes > 0 && mem.available_bytes > 0 && mem.available_bytes <= mem.total_bytes
    );
    let scratch = local_disk_scratch_root().unwrap();
    assert!(scratch.is_dir());
}

#[test]
fn telemetry_monitor_samples_on_demand_and_brick_range_count_matches_index() {
    use m4d_format::telemetry::{GpuAdapterMatch, TelemetryMonitor};
    use std::time::Duration;

    let monitor = TelemetryMonitor::new(GpuAdapterMatch::new("", 0));
    assert!(!monitor.is_active());
    monitor.set_active(true);
    assert!(monitor.is_active());
    let mut snap = monitor.snapshot();
    for _ in 0..80 {
        if snap.system_ram_total_bytes > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
        snap = monitor.snapshot();
    }
    assert!(snap.system_ram_total_bytes > 0);
    assert!(snap.system_ram_available_bytes <= snap.system_ram_total_bytes);
    assert!(snap.app_ram_rss_bytes > 0);
    monitor.set_active(false);
    assert!(!monitor.is_active());

    let dir = tempdir().unwrap();
    let dest = dir.path().join("range_count.m4d");
    let manifest = make_manifest([128, 128, 64], 1, IntensityType::U8, Uuid::new_v4());
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut varied = vec![0u8; BRICK_PAYLOAD_VOXELS];
    varied[0] = 10;
    varied[1] = 200;
    let constant = vec![7u8; BRICK_PAYLOAD_VOXELS];
    for by in 0..2 {
        for bx in 0..2 {
            let key = BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx,
                by,
                bz: 0,
            };
            if (bx, by) == (1, 1) {
                writer.write_brick_u8(key, &constant).unwrap();
            } else {
                writer.write_brick_u8(key, &varied).unwrap();
            }
        }
    }
    let mut hist = vec![0u64; 256];
    hist[10] = 100;
    hist[200] = 100;
    writer.finish(&[hist], false).unwrap();

    let reader = PackageReader::open(&dest).unwrap();
    assert_eq!(
        reader.count_non_constant_bricks_in_range(0, 0, &[0], [0, 0, 0], [2, 2, 1]),
        3
    );
    assert_eq!(
        reader.count_non_constant_bricks_in_range(0, 0, &[0], [1, 1, 0], [2, 2, 1]),
        0
    );
    assert_eq!(
        reader.count_non_constant_bricks_in_range(0, 0, &[0], [0, 0, 0], [1, 2, 1]),
        2
    );
}

#[test]
fn v1_void_and_boundary_masked_brick_roundtrip_and_dual_crc() {
    let dir = tempdir().unwrap();

    for itype in [IntensityType::U8, IntensityType::U16] {
        let dest = dir.path().join(format!("masked_{itype:?}.m4d"));
        let manifest = make_manifest([128, 64, 64], 1, itype, Uuid::new_v4());
        let mut writer = PackageWriter::create(&dest, manifest).unwrap();

        let k_void = BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        };
        let k_bnd = BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 1,
            by: 0,
            bz: 0,
        };

        let void_payload = EncodedBrickPayload {
            kind: EncodedBrickKind::Void,
            bytes: None,
            min_val: 0,
            max_val: 0,
        };
        writer.write_encoded_brick(k_void, &void_payload).unwrap();

        let mut mask = Box::new([0u32; BRICK_MASK_WORDS]);
        for z in 10..20usize {
            for y in 10..20usize {
                for x in 10..20usize {
                    let bit = (z * 64 + y) * 64 + x;
                    mask[bit >> 5] |= 1u32 << (bit & 31);
                }
            }
        }

        let (expected_min, expected_max, encoded_bnd) = match itype {
            IntensityType::U8 => {
                let mut vox = vec![0u8; BRICK_PAYLOAD_VOXELS];
                for z in 9..=20usize {
                    for y in 9..=20usize {
                        for x in 9..=20usize {
                            let idx = ((z + 1) * 66 + (y + 1)) * 66 + (x + 1);
                            vox[idx] = if (10..20).contains(&x)
                                && (10..20).contains(&y)
                                && (10..20).contains(&z)
                            {
                                100 + ((x + y + z) % 50) as u8
                            } else {
                                100
                            };
                        }
                    }
                }
                vox[0] = 250;
                let enc = encode_masked_brick_u8(&vox, &mask, 3).unwrap();
                (100u16, 149u16, enc)
            }
            IntensityType::U16 => {
                let mut vox = vec![0u16; BRICK_PAYLOAD_VOXELS];
                for z in 9..=20usize {
                    for y in 9..=20usize {
                        for x in 9..=20usize {
                            let idx = ((z + 1) * 66 + (y + 1)) * 66 + (x + 1);
                            vox[idx] = if (10..20).contains(&x)
                                && (10..20).contains(&y)
                                && (10..20).contains(&z)
                            {
                                5000 + ((x * 7 + y * 13 + z) % 1000) as u16
                            } else {
                                5000
                            };
                        }
                    }
                }
                vox[0] = 60000;
                let enc = encode_masked_brick_u16(&vox, &mask, 3).unwrap();
                (5000u16, 5999u16, enc)
            }
        };

        writer.write_encoded_brick(k_bnd, &encoded_bnd).unwrap();
        let mut hist = vec![0u64; itype.histogram_bins()];
        hist[100] = 1000;
        writer.finish(&[hist], false).unwrap();

        let reader = PackageReader::open(&dest).unwrap();
        let rec_v = reader.lookup_brick(k_void).unwrap();
        assert!(rec_v.is_void());
        assert!(!rec_v.is_constant());
        assert!(!rec_v.needs_atlas_slot());
        assert_eq!(rec_v.payload_len(), 0);
        assert_eq!(reader.read_brick(k_void).unwrap(), BrickData::Void);
        assert!(reader.read_brick_raw_bytes(k_void).unwrap().is_none());

        let rec_b = reader.lookup_brick(k_bnd).unwrap();
        assert!(rec_b.is_masked_boundary());
        assert!(!rec_b.is_void());
        assert!(!rec_b.is_constant());
        assert!(rec_b.needs_atlas_slot());
        assert!(rec_b.payload_len() > 0);
        assert_eq!(rec_b.min_val, expected_min);
        assert!(rec_b.max_val <= expected_max);
        assert!(
            rec_b.max_val
                < if itype == IntensityType::U8 {
                    250
                } else {
                    60000
                }
        );
        assert_eq!(
            reader.count_non_constant_bricks_in_range(0, 0, &[0], [0, 0, 0], [2, 1, 1]),
            1
        );

        let decoded = reader.read_brick(k_bnd).unwrap();
        assert!(!decoded.is_core_voxel_valid(0, 0, 0));
        assert!(decoded.is_core_voxel_valid(15, 15, 15));
        match decoded {
            BrickData::U8 { valid_mask, .. } | BrickData::U16 { valid_mask, .. } => {
                assert_eq!(valid_mask.as_deref(), Some(mask.as_slice()));
            }
            other => panic!("expected boundary brick, got {other:?}"),
        }

        let raw = reader.read_brick_raw_bytes(k_bnd).unwrap().unwrap();
        assert_eq!(raw.valid_mask.as_deref(), Some(mask.as_slice()));

        let shard_path = dest.join("shards").join("s000000.bin");
        let orig = std::fs::read(&shard_path).unwrap();
        let mut bad_end = orig.clone();
        let last = bad_end.len() - 1;
        bad_end[last] ^= 0x80;
        std::fs::write(&shard_path, bad_end).unwrap();
        assert!(matches!(
            reader.read_brick(k_bnd).unwrap_err(),
            FormatError::ChecksumMismatch(_)
        ));
        std::fs::write(&shard_path, orig).unwrap();
    }
}

#[test]
fn glass_reference_manifest_validation_and_rotation_oracle() {
    use glam::{DMat3, DVec3};
    use m4d_format::{GlassReference, ReferenceAxis};

    for axis in ReferenceAxis::ALL {
        for &angle_deg in &[-90.0, -31.8, 0.0, 31.8, 90.0] {
            for flip_z in [false, true] {
                let gr = GlassReference {
                    axis,
                    angle_deg,
                    flip_z,
                };
                assert!(gr.is_valid());
                let q = gr.to_rotation_quat();
                assert!((q.length() - 1.0).abs() < 1e-12);
                let ex = q * DVec3::X;
                let ey = q * DVec3::Y;
                let ez = q * DVec3::Z;
                assert!((ex.length() - 1.0).abs() < 1e-12);
                assert!((ey.length() - 1.0).abs() < 1e-12);
                assert!((ez.length() - 1.0).abs() < 1e-12);
                assert!(ex.dot(ey).abs() < 1e-12);
                assert!(ey.dot(ez).abs() < 1e-12);
                assert!(ez.dot(ex).abs() < 1e-12);
                let det = DMat3::from_cols(ex, ey, ez).determinant();
                assert!((det - 1.0).abs() < 1e-12);

                let rad = angle_deg.to_radians();
                let (ux, uy, uz) = match axis {
                    ReferenceAxis::X => (
                        DVec3::X,
                        DVec3::new(0.0, rad.cos(), rad.sin()),
                        DVec3::new(0.0, -rad.sin(), rad.cos()),
                    ),
                    ReferenceAxis::Y => (
                        DVec3::new(rad.cos(), 0.0, -rad.sin()),
                        DVec3::Y,
                        DVec3::new(rad.sin(), 0.0, rad.cos()),
                    ),
                    ReferenceAxis::Z => (
                        DVec3::new(rad.cos(), rad.sin(), 0.0),
                        DVec3::new(-rad.sin(), rad.cos(), 0.0),
                        DVec3::Z,
                    ),
                };
                let (exp_x, exp_y, exp_z) = if flip_z { (-ux, uy, -uz) } else { (ux, uy, uz) };
                assert!((ex - exp_x).length() < 1e-12);
                assert!((ey - exp_y).length() < 1e-12);
                assert!((ez - exp_z).length() < 1e-12);
            }
        }
    }

    let neg_zero = GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: -0.0,
        flip_z: false,
    }
    .normalized();
    assert_eq!(neg_zero.angle_deg.to_bits(), 0.0f64.to_bits());

    for bad_angle in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -90.01, 90.01] {
        let mut m = make_manifest([64, 64, 64], 1, IntensityType::U8, Uuid::new_v4());
        m.glass_reference = Some(GlassReference {
            axis: ReferenceAxis::Y,
            angle_deg: bad_angle,
            flip_z: false,
        });
        assert!(matches!(
            m.validate().unwrap_err(),
            FormatError::InvalidManifest(_)
        ));
    }

    let mut m_none = make_manifest([64, 64, 64], 1, IntensityType::U8, Uuid::new_v4());
    m_none.glass_reference = None;
    let json_none = serde_json::to_string(&m_none).unwrap();
    assert!(!json_none.contains("glass_reference"));

    let mut m_some = m_none.clone();
    m_some.glass_reference = Some(GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 31.8,
        flip_z: true,
    });
    m_some.validate().unwrap();
    let json_some = serde_json::to_string(&m_some).unwrap();
    let decoded: Manifest = serde_json::from_str(&json_some).unwrap();
    assert_eq!(decoded.glass_reference, m_some.glass_reference);
}
