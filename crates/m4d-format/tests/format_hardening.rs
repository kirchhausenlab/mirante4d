use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, BrickRecord, ChannelInfo,
    EncodedBrickPayload, FORMAT_VERSION, FormatError, IndexReader, IntensityType, Manifest,
    PackageReader, PackageWriter, PhysicalUnit, compute_anisotropy_aware_levels,
};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use tempfile::tempdir;
use uuid::Uuid;

fn make_manifest(name: &str, dims: [u32; 3], t_count: u32) -> Manifest {
    let levels = compute_anisotropy_aware_levels(dims, Some([0.25, 0.25, 0.5]));
    Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: name.to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: t_count,
        voxel_spacing_micrometers: Some([0.25, 0.25, 0.5]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels,
        channels: vec![ChannelInfo {
            label: "C0".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [0.0, 65535.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    }
}

#[test]
fn package_writer_rejects_overwrite_false_on_empty_dir_swaps_safely_and_validates_keys() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("pkg.m4d");
    fs::create_dir(&dest).unwrap();

    let writer = PackageWriter::create(&dest, make_manifest("NoClobber", [64, 64, 64], 1)).unwrap();
    let hist = vec![0u64; IntensityType::U16.histogram_bins()];
    let err = writer
        .finish(std::slice::from_ref(&hist), false)
        .unwrap_err();
    assert!(matches!(
        &err,
        FormatError::Io { source, .. } if source.kind() == std::io::ErrorKind::AlreadyExists
    ));
    assert!(dest.is_dir());

    let mut w1 = PackageWriter::create(&dest, make_manifest("V1", [64, 64, 64], 1)).unwrap();
    let bad_lod = BrickKey {
        t: 0,
        c: 0,
        lod: 99,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let bad_xyz = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 5,
        by: 0,
        bz: 0,
    };
    let bad_tc = BrickKey {
        t: 5,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let payload = EncodedBrickPayload {
        kind: m4d_format::EncodedBrickKind::AllValid,
        min_val: 1,
        max_val: 2,
        bytes: Some(vec![1, 2, 3, 4]),
    };
    assert!(matches!(
        w1.write_encoded_brick(bad_lod, &payload),
        Err(FormatError::InvalidKey(_))
    ));
    assert!(matches!(
        w1.write_encoded_brick(bad_xyz, &payload),
        Err(FormatError::InvalidKey(_))
    ));
    assert!(matches!(
        w1.write_encoded_brick(bad_tc, &payload),
        Err(FormatError::InvalidKey(_))
    ));
    let empty_payload = EncodedBrickPayload {
        kind: m4d_format::EncodedBrickKind::AllValid,
        min_val: 1,
        max_val: 2,
        bytes: Some(Vec::new()),
    };
    let k0 = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    assert!(matches!(
        w1.write_encoded_brick(k0, &empty_payload),
        Err(FormatError::Codec(_))
    ));
    assert!(matches!(
        w1.read_written_brick(bad_lod),
        Err(FormatError::InvalidKey(_))
    ));
    assert!(matches!(
        w1.read_written_brick(bad_xyz),
        Err(FormatError::InvalidKey(_))
    ));

    let varied: Vec<u16> = (0..BRICK_PAYLOAD_VOXELS)
        .map(|i| (i % 1024) as u16)
        .collect();
    w1.write_brick_u16(k0, &varied).unwrap();
    w1.finish(std::slice::from_ref(&hist), true).unwrap();
    let v1_reader = PackageReader::open(&dest).unwrap();
    assert_eq!(v1_reader.manifest().dataset_name, "V1");
    assert_eq!(v1_reader.lookup_brick(k0).unwrap().offset, 0);
    drop(v1_reader);

    let mut w2 = PackageWriter::create(&dest, make_manifest("V2", [64, 64, 64], 1)).unwrap();
    w2.write_brick_u16(k0, &varied).unwrap();
    w2.finish(std::slice::from_ref(&hist), true).unwrap();
    assert_eq!(
        PackageReader::open(&dest).unwrap().manifest().dataset_name,
        "V2"
    );

    #[cfg(unix)]
    {
        let dangling_dest = dir.path().join("dangling.m4d");
        std::os::unix::fs::symlink(dir.path().join("does-not-exist"), &dangling_dest).unwrap();
        let w_no =
            PackageWriter::create(&dangling_dest, make_manifest("D0", [64, 64, 64], 1)).unwrap();
        let err = w_no.finish(std::slice::from_ref(&hist), false).unwrap_err();
        assert!(matches!(
            &err,
            FormatError::Io { source, .. } if source.kind() == std::io::ErrorKind::AlreadyExists
        ));

        let mut w_yes =
            PackageWriter::create(&dangling_dest, make_manifest("D1", [64, 64, 64], 1)).unwrap();
        w_yes.write_brick_u16(k0, &varied).unwrap();
        w_yes.finish(std::slice::from_ref(&hist), true).unwrap();
        assert_eq!(
            PackageReader::open(&dangling_dest)
                .unwrap()
                .manifest()
                .dataset_name,
            "D1"
        );

        let dir_target = dir.path().join("real_target_dir");
        fs::create_dir(&dir_target).unwrap();
        let sym_dir_dest = dir.path().join("symdir.m4d");
        std::os::unix::fs::symlink(&dir_target, &sym_dir_dest).unwrap();
        let mut w_sym =
            PackageWriter::create(&sym_dir_dest, make_manifest("S1", [64, 64, 64], 1)).unwrap();
        w_sym.write_brick_u16(k0, &varied).unwrap();
        w_sym.finish(&[hist], true).unwrap();
        assert_eq!(
            PackageReader::open(&sym_dir_dest)
                .unwrap()
                .manifest()
                .dataset_name,
            "S1"
        );
        assert!(dir_target.is_dir());
    }

    let leftover_backups: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".m4d-backup-"))
        .collect();
    assert!(leftover_backups.is_empty());
}

struct RawSection {
    key: (u32, u32, u32),
    grid: [u32; 3],
    records: Vec<BrickRecord>,
}

fn write_raw_v1_index(path: &Path, sections: &[RawSection]) {
    let dir_bytes = sections.len() * 44;
    let body_start = (36 + dir_bytes + 4) as u64;

    let mut header = [0u8; 36];
    header[0..8].copy_from_slice(b"M4DIDX01");
    header[8..16].copy_from_slice(&(sections.len() as u64).to_le_bytes());
    header[16..20].copy_from_slice(&1u32.to_le_bytes());
    header[20..22].copy_from_slice(&(BRICK_CORE_DIM as u16).to_le_bytes());
    header[22..24].copy_from_slice(&(BRICK_HALO as u16).to_le_bytes());
    let hcrc = crc32c::crc32c(&header[0..32]);
    header[32..36].copy_from_slice(&hcrc.to_le_bytes());

    let mut dir = Vec::with_capacity(dir_bytes);
    let mut offset = body_start;
    let mut section_blobs = Vec::with_capacity(sections.len());
    for sec in sections {
        let (t, c, lod) = sec.key;
        let [gx, gy, gz] = sec.grid;
        let mut blob = Vec::with_capacity(sec.records.len() * 20);
        for rec in &sec.records {
            blob.extend_from_slice(&rec.to_bytes());
        }
        let scrc = crc32c::crc32c(&blob);
        dir.extend_from_slice(&t.to_le_bytes());
        dir.extend_from_slice(&c.to_le_bytes());
        dir.extend_from_slice(&lod.to_le_bytes());
        dir.extend_from_slice(&gx.to_le_bytes());
        dir.extend_from_slice(&gy.to_le_bytes());
        dir.extend_from_slice(&gz.to_le_bytes());
        dir.extend_from_slice(&offset.to_le_bytes());
        dir.extend_from_slice(&(sec.records.len() as u64).to_le_bytes());
        dir.extend_from_slice(&scrc.to_le_bytes());
        offset += blob.len() as u64;
        section_blobs.push(blob);
    }
    let dcrc = crc32c::crc32c(&dir);

    let mut out = BufWriter::new(File::create(path).unwrap());
    out.write_all(&header).unwrap();
    out.write_all(&dir).unwrap();
    out.write_all(&dcrc.to_le_bytes()).unwrap();
    for blob in section_blobs {
        out.write_all(&blob).unwrap();
    }
    out.flush().unwrap();
}

fn rewrite_dir_crc(raw: &mut [u8], section_count: usize) {
    let dir_start = 36usize;
    let dir_len = section_count * 44;
    let crc = crc32c::crc32c(&raw[dir_start..dir_start + dir_len]);
    raw[dir_start + dir_len..dir_start + dir_len + 4].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn index_reader_rejects_malformed_geometry_duplicate_sections_and_verifies_lazy_crc() {
    let dir = tempdir().unwrap();

    let mut overflow_hdr = [0u8; 40];
    overflow_hdr[0..8].copy_from_slice(b"M4DIDX01");
    overflow_hdr[8..16].copy_from_slice(&(u64::MAX / 44).to_le_bytes());
    overflow_hdr[16..20].copy_from_slice(&1u32.to_le_bytes());
    overflow_hdr[20..22].copy_from_slice(&(BRICK_CORE_DIM as u16).to_le_bytes());
    overflow_hdr[22..24].copy_from_slice(&(BRICK_HALO as u16).to_le_bytes());
    let overflow_hcrc = crc32c::crc32c(&overflow_hdr[0..32]);
    overflow_hdr[32..36].copy_from_slice(&overflow_hcrc.to_le_bytes());
    let overflow_path = dir.path().join("overflow_sections.bin");
    fs::write(&overflow_path, overflow_hdr).unwrap();
    assert!(matches!(
        IndexReader::open(&overflow_path),
        Err(FormatError::InvalidIndex(_))
    ));

    let base_idx = dir.path().join("base_index.bin");
    write_raw_v1_index(
        &base_idx,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord::constant(7)],
        }],
    );
    let base_bytes = fs::read(&base_idx).unwrap();

    let mut zero_dim = base_bytes.clone();
    zero_dim[36 + 12..36 + 16].copy_from_slice(&0u32.to_le_bytes());
    rewrite_dir_crc(&mut zero_dim, 1);
    let zero_path = dir.path().join("zero_dim.bin");
    fs::write(&zero_path, &zero_dim).unwrap();
    assert!(matches!(
        IndexReader::open(&zero_path),
        Err(FormatError::InvalidIndex(_))
    ));

    let mut mismatch = base_bytes.clone();
    mismatch[36 + 12..36 + 16].copy_from_slice(&4u32.to_le_bytes());
    rewrite_dir_crc(&mut mismatch, 1);
    let mismatch_path = dir.path().join("mismatch.bin");
    fs::write(&mismatch_path, &mismatch).unwrap();
    assert!(matches!(
        IndexReader::open(&mismatch_path),
        Err(FormatError::InvalidIndex(_))
    ));

    let dup_idx = dir.path().join("dup_index.bin");
    write_raw_v1_index(
        &dup_idx,
        &[
            RawSection {
                key: (0, 0, 0),
                grid: [1, 1, 1],
                records: vec![BrickRecord::constant(1)],
            },
            RawSection {
                key: (1, 0, 0),
                grid: [1, 1, 1],
                records: vec![BrickRecord::constant(2)],
            },
        ],
    );
    let mut dup_bytes = fs::read(&dup_idx).unwrap();
    dup_bytes[36 + 44..36 + 48].copy_from_slice(&0u32.to_le_bytes());
    rewrite_dir_crc(&mut dup_bytes, 2);
    fs::write(&dup_idx, &dup_bytes).unwrap();
    assert!(matches!(
        IndexReader::open(&dup_idx),
        Err(FormatError::InvalidIndex(_))
    ));

    let lazy_path = dir.path().join("lazy_index.bin");
    let gx = 340u32;
    let gy = 100u32;
    let gz = 100u32;
    let count = (gx as usize) * (gy as usize) * (gz as usize);
    let mut recs = vec![BrickRecord::constant(0); count];
    recs[count - 1] = BrickRecord {
        shard_id: 0,
        offset: 128,
        compressed_len: 64,
        min_val: 10,
        max_val: 20,
    };
    write_raw_v1_index(
        &lazy_path,
        &[RawSection {
            key: (0, 0, 0),
            grid: [gx, gy, gz],
            records: recs,
        }],
    );
    assert!(fs::metadata(&lazy_path).unwrap().len() > 64 * 1024 * 1024);

    let lazy_reader = IndexReader::open(&lazy_path).unwrap();
    let last_rec = lazy_reader
        .lookup(BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: gx - 1,
            by: gy - 1,
            bz: gz - 1,
        })
        .unwrap();
    assert_eq!(last_rec.offset, 128);
    assert_eq!(lazy_reader.count_non_constant_section(0, 0, 0).unwrap(), 1);
    drop(lazy_reader);

    let mut f = OpenOptions::new().write(true).open(&lazy_path).unwrap();
    f.seek(SeekFrom::Start(36 + 44 + 4 + 1024)).unwrap();
    f.write_all(&[0xFF]).unwrap();
    drop(f);
    assert!(matches!(
        IndexReader::open(&lazy_path),
        Err(FormatError::ChecksumMismatch(_))
    ));
}

#[test]
fn manifest_index_and_package_reader_reject_traversal_overflow_and_alloc_bombs() {
    let bad_paths = [
        "",
        "../escape.sqlite",
        "/abs/path.sqlite",
        "labels\\sub.sqlite",
        "labels/./a.sqlite",
        "labels/../a.sqlite",
        "other/a.sqlite",
        "C:labels/a.sqlite",
        "labels/",
        "labels//a.sqlite",
    ];
    for p in bad_paths {
        let mut m = make_manifest("BadPath", [64, 64, 64], 1);
        m.packaged_segmentations
            .push(m4d_format::PackagedSegmentationInfo {
                label: "Seg".into(),
                relative_path: p.into(),
            });
        assert!(m.validate().is_err(), "path {p:?} should be rejected");
    }
    let mut empty_label = make_manifest("EmptyLbl", [64, 64, 64], 1);
    empty_label
        .packaged_segmentations
        .push(m4d_format::PackagedSegmentationInfo {
            label: "   ".into(),
            relative_path: "labels/seg_0.sqlite".into(),
        });
    assert!(empty_label.validate().is_err());

    let mut inv_pkg = make_manifest("InvPkg", [64, 64, 64], 1);
    inv_pkg.channels[0].package_range = [200, 100];
    assert!(inv_pkg.validate().is_err());

    let mut oob_pkg = make_manifest("OobPkg", [64, 64, 64], 1);
    oob_pkg.intensity_type = IntensityType::U8;
    oob_pkg.channels[0].package_range = [0, 300];
    assert!(oob_pkg.validate().is_err());

    let mut ovf = make_manifest("Overflow", [u32::MAX, u32::MAX, u32::MAX], 1);
    ovf.levels[0].dimensions_xyz = [u32::MAX, u32::MAX, u32::MAX];
    assert!(ovf.validate().is_err());

    let win = m4d_format::auto_contrast_window(&[u64::MAX, u64::MAX], f64::NAN);
    assert!(win[0].is_finite() && win[1].is_finite() && win[0] < win[1]);

    let dir = tempdir().unwrap();
    let bad_geom = dir.path().join("bad_geom.bin");
    write_raw_v1_index(
        &bad_geom,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord::constant(0)],
        }],
    );
    let mut geom_bytes = fs::read(&bad_geom).unwrap();
    geom_bytes[20..22].copy_from_slice(&32u16.to_le_bytes());
    let hcrc = crc32c::crc32c(&geom_bytes[0..32]);
    geom_bytes[32..36].copy_from_slice(&hcrc.to_le_bytes());
    fs::write(&bad_geom, geom_bytes).unwrap();
    assert!(matches!(
        IndexReader::open(&bad_geom),
        Err(FormatError::InvalidIndex(_))
    ));

    let kind3 = dir.path().join("kind3.bin");
    write_raw_v1_index(
        &kind3,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord {
                shard_id: 0,
                offset: 0,
                compressed_len: 3u32 << 30,
                min_val: 0,
                max_val: 0,
            }],
        }],
    );
    assert!(matches!(
        IndexReader::open(&kind3),
        Err(FormatError::InvalidIndex(_))
    ));

    let bad_shard = dir.path().join("bad_shard.bin");
    write_raw_v1_index(
        &bad_shard,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord {
                shard_id: 2,
                offset: 0,
                compressed_len: 16,
                min_val: 0,
                max_val: 10,
            }],
        }],
    );
    assert!(matches!(
        IndexReader::open(&bad_shard),
        Err(FormatError::InvalidIndex(_))
    ));

    let pkg_dir = dir.path().join("bomb.m4d");
    let mut writer =
        PackageWriter::create(&pkg_dir, make_manifest("Bomb", [64, 64, 64], 1)).unwrap();
    let mut vox = vec![123u16; BRICK_PAYLOAD_VOXELS];
    vox[0] = 456;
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
            &vox,
        )
        .unwrap();
    let hist = vec![0u64; IntensityType::U16.histogram_bins()];
    writer.finish(std::slice::from_ref(&hist), true).unwrap();

    let bomb_idx = pkg_dir.join("index.bin");
    write_raw_v1_index(
        &bomb_idx,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord {
                shard_id: 0,
                offset: 0,
                compressed_len: 500_000_000,
                min_val: 0,
                max_val: 100,
            }],
        }],
    );
    let rdr = PackageReader::open(&pkg_dir).unwrap();
    let key0 = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    assert!(matches!(rdr.read_brick(key0), Err(FormatError::Codec(_))));
    assert!(matches!(
        rdr.read_brick_raw_bytes(key0),
        Err(FormatError::Codec(_))
    ));

    let oob_idx = pkg_dir.join("index.bin");
    write_raw_v1_index(
        &oob_idx,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord {
                shard_id: 0,
                offset: 1024,
                compressed_len: 128,
                min_val: 0,
                max_val: 100,
            }],
        }],
    );
    let rdr_oob = PackageReader::open(&pkg_dir).unwrap();
    assert!(matches!(
        rdr_oob.read_brick(key0),
        Err(FormatError::InvalidIndex(_))
    ));

    let mpath = pkg_dir.join("manifest.json");
    let mut m: Manifest = serde_json::from_slice(&fs::read(&mpath).unwrap()).unwrap();
    m.shard_count = 2;
    fs::write(&mpath, serde_json::to_vec(&m).unwrap()).unwrap();
    assert!(matches!(
        PackageReader::open(&pkg_dir),
        Err(FormatError::InvalidIndex(_))
    ));

    let zero_boundary = dir.path().join("zero_boundary.bin");
    write_raw_v1_index(
        &zero_boundary,
        &[RawSection {
            key: (0, 0, 0),
            grid: [1, 1, 1],
            records: vec![BrickRecord {
                shard_id: 0,
                offset: 0,
                compressed_len: 2u32 << 30,
                min_val: 0,
                max_val: 0,
            }],
        }],
    );
    assert!(matches!(
        IndexReader::open(&zero_boundary),
        Err(FormatError::InvalidIndex(_))
    ));

    let overlap_idx = dir.path().join("overlap.bin");
    write_raw_v1_index(
        &overlap_idx,
        &[
            RawSection {
                key: (0, 0, 0),
                grid: [1, 1, 1],
                records: vec![BrickRecord::constant(1)],
            },
            RawSection {
                key: (1, 0, 0),
                grid: [1, 1, 1],
                records: vec![BrickRecord::constant(2)],
            },
        ],
    );
    let mut ov_bytes = fs::read(&overlap_idx).unwrap();
    let first_off = ov_bytes[36 + 24..36 + 32].to_vec();
    ov_bytes[36 + 44 + 24..36 + 44 + 32].copy_from_slice(&first_off);
    rewrite_dir_crc(&mut ov_bytes, 2);
    fs::write(&overlap_idx, ov_bytes).unwrap();
    assert!(matches!(
        IndexReader::open(&overlap_idx),
        Err(FormatError::InvalidIndex(_))
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn package_writer_poisons_on_dirty_buffer_error_and_scratch_resolves_relative_paths() {
    const SENTINEL: &str = "M4D_TEST_SCRATCH_CHILD";
    const REL: &str = "m4d_rel_scratch_probe_nonexistent/sub";
    if std::env::var_os(SENTINEL).is_some() {
        let root = m4d_format::os::local_disk_scratch_root().unwrap();
        assert_ne!(root, Path::new(REL));
        assert!(!Path::new("/dev/shm/m4d_rel_scratch_probe_nonexistent").exists());
        return;
    }

    let dir = tempdir().unwrap();
    let dest = dir.path().join("poison.m4d");
    let mut writer =
        PackageWriter::create(&dest, make_manifest("Poison", [64, 64, 64], 1)).unwrap();
    let temp_dir = writer.temp_dir().to_path_buf();
    let shard0 = temp_dir.join("shards").join("s000000.bin");
    if Path::new("/dev/full").exists() {
        std::os::unix::fs::symlink("/dev/full", &shard0).unwrap();
        let small = EncodedBrickPayload {
            kind: m4d_format::EncodedBrickKind::AllValid,
            min_val: 0,
            max_val: 1,
            bytes: Some(vec![7u8; 4096]),
        };
        let big = EncodedBrickPayload {
            kind: m4d_format::EncodedBrickKind::AllValid,
            min_val: 0,
            max_val: 1,
            bytes: Some(vec![9u8; 300 * 1024]),
        };
        let k0 = BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        };
        writer.write_encoded_brick(k0, &small).unwrap();
        assert!(matches!(
            writer.write_encoded_brick(k0, &big),
            Err(FormatError::Io { .. })
        ));
        assert!(writer.write_encoded_brick(k0, &small).is_err());
        assert!(writer.flush_current_shard().is_err());
        assert!(writer.start_new_shard().is_err());
        let hist = vec![0u64; IntensityType::U16.histogram_bins()];
        assert!(writer.finish(&[hist], true).is_err());
        assert!(!temp_dir.exists());
    }

    if Path::new("/dev/shm").is_dir() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("package_writer_poisons_on_dirty_buffer_error_and_scratch_resolves_relative_paths")
            .current_dir("/dev/shm")
            .env(SENTINEL, "1")
            .env("MIRANTE4D_SCRATCH_DIR", REL)
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn temp_package_guard_locking_sweep_name_validation_and_atomic_relocate() {
    use m4d_format::{
        CopyOutcome, RenameOutcome, TempPackageGuard, copy_package_dir_atomic,
        sanitize_package_file_name, sweep_stale_temp_packages, try_rename_package_dir,
        validate_package_file_name,
    };
    use std::sync::atomic::AtomicBool;

    assert_eq!(validate_package_file_name("embryo").unwrap(), "embryo.m4d");
    assert_eq!(
        validate_package_file_name("embryo.m4d").unwrap(),
        "embryo.m4d"
    );
    for bad in [
        "",
        "   ",
        ".",
        "..",
        "../escape.m4d",
        "a/b.m4d",
        "a\\b.m4d",
        ".hidden.m4d",
        "CON.m4d",
        "nul",
        "COM1.m4d",
    ] {
        assert!(
            validate_package_file_name(bad).is_err(),
            "must reject invalid package name {bad:?}"
        );
    }
    assert_eq!(sanitize_package_file_name("CON"), "dataset.m4d");
    assert_eq!(sanitize_package_file_name("a/b:c"), "a_b_c.m4d");

    let scratch = tempdir().unwrap();
    let live_guard = TempPackageGuard::create(Some(scratch.path()), "live").unwrap();
    let live_manifest = make_manifest("LiveTemp", [8, 8, 8], 1);
    let live_pkg_id = live_manifest.package_identifier;
    {
        let bins = live_manifest.intensity_type.histogram_bins();
        let writer = PackageWriter::create(live_guard.package_dir(), live_manifest).unwrap();
        let hist = vec![0u64; bins];
        writer.finish(&[hist], false).unwrap();
    }
    assert!(live_guard.package_dir().is_dir());

    let stale_wrapper = scratch
        .path()
        .join("temp-packages")
        .join(Uuid::new_v4().to_string());
    fs::create_dir_all(&stale_wrapper).unwrap();
    let stale_lock_path = stale_wrapper.join("temp.lock");
    drop(m4d_format::os::open_exclusive_lock(&stale_lock_path).unwrap());
    let stale_manifest = make_manifest("StaleTemp", [8, 8, 8], 1);
    let stale_pkg_id = stale_manifest.package_identifier;
    {
        let bins = stale_manifest.intensity_type.histogram_bins();
        let writer =
            PackageWriter::create(stale_wrapper.join("stale.m4d"), stale_manifest).unwrap();
        let hist = vec![0u64; bins];
        writer.finish(&[hist], false).unwrap();
    }

    let swept = sweep_stale_temp_packages(Some(scratch.path()));
    assert_eq!(swept, vec![stale_pkg_id]);
    assert!(!stale_wrapper.exists());
    assert!(live_guard.package_dir().is_dir());
    assert!(!swept.contains(&live_pkg_id));

    assert!(
        try_rename_package_dir(live_guard.package_dir(), live_guard.wrapper_dir(), true).is_err()
    );
    assert!(
        try_rename_package_dir(
            live_guard.package_dir(),
            &live_guard.package_dir().join("nested.m4d"),
            true
        )
        .is_err()
    );

    let dst_root = tempdir().unwrap();
    let copied_dest = dst_root.path().join("copied.m4d");
    let cancel = AtomicBool::new(true);
    let cancelled = copy_package_dir_atomic(
        live_guard.package_dir(),
        &copied_dest,
        false,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(cancelled, CopyOutcome::Cancelled);
    assert!(!copied_dest.exists());

    let no_cancel = AtomicBool::new(false);
    let mut progress_seen = false;
    let copied = copy_package_dir_atomic(
        live_guard.package_dir(),
        &copied_dest,
        false,
        &no_cancel,
        |p| {
            assert!(p.copied_bytes <= p.total_bytes);
            progress_seen = true;
        },
    )
    .unwrap();
    assert_eq!(copied, CopyOutcome::Copied);
    assert!(progress_seen);
    assert!(copied_dest.join("shards").is_dir());
    let reader = PackageReader::open(&copied_dest).unwrap();
    assert_eq!(reader.manifest().package_identifier, live_pkg_id);
    drop(reader);

    assert!(
        copy_package_dir_atomic(
            live_guard.package_dir(),
            &copied_dest,
            false,
            &no_cancel,
            |_| {}
        )
        .is_err()
    );

    let renamed_dest = scratch.path().join("promoted_same_fs.m4d");
    fs::create_dir_all(&renamed_dest).unwrap();
    fs::write(renamed_dest.join("old.txt"), b"old").unwrap();
    assert!(try_rename_package_dir(live_guard.package_dir(), &renamed_dest, false).is_err());
    let rename_out = try_rename_package_dir(live_guard.package_dir(), &renamed_dest, true).unwrap();
    assert_eq!(rename_out, RenameOutcome::Renamed);
    assert!(!renamed_dest.join("old.txt").exists());
    assert_eq!(
        PackageReader::open(&renamed_dest)
            .unwrap()
            .manifest()
            .package_identifier,
        live_pkg_id
    );

    let live_wrapper = live_guard.wrapper_dir().to_path_buf();
    drop(live_guard);
    assert!(!live_wrapper.exists());
}
