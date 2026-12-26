use m4d_format::{IntensityType, PackageReader};
use m4d_packaging::{
    BackgroundMaskConfig, ChannelSourceConfig, ChannelSourceKind, MrcSource, PackagingConfig,
    PackagingError, SourceDataset, inspect_source, run_packaging,
};
use m4d_testkit::sources::{write_synthetic_mrc_f32, write_synthetic_ome_tiff};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::Gray16;
use tiff::tags::Tag;

fn write_u16_stack(path: &Path, nx: u32, ny: u32, pages: u32, desc: Option<&str>, base: u16) {
    let file = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
    for p in 0..pages {
        let mut img = enc.new_image::<Gray16>(nx, ny).unwrap();
        if p == 0
            && let Some(d) = desc
        {
            img.encoder().write_tag(Tag::ImageDescription, d).unwrap();
        }
        let mut plane: Vec<u16> = (0..(nx * ny) as usize)
            .map(|i| base + ((i as u16 + p as u16) % 1901))
            .collect();
        if let Some(last) = plane.last_mut() {
            *last = base + 1900;
        }
        img.write_data(&plane).unwrap();
    }
}

#[test]
fn packaging_rejects_mismatched_timepoints_in_both_row_orders_and_preserves_identity_source_range()
{
    let dir = tempdir().unwrap();
    let t1_path = dir.path().join("t1.ome.tif");
    let t3_path = dir.path().join("t3.ome.tif");
    write_synthetic_ome_tiff(&t1_path, 32, 32, 8, 1, 1);
    write_synthetic_ome_tiff(&t3_path, 32, 32, 8, 1, 3);
    let cancel = Arc::new(AtomicBool::new(false));

    let make_row = |path: std::path::PathBuf, label: &str| ChannelSourceConfig {
        source_paths: vec![path],
        label: label.into(),
        kind: ChannelSourceKind::Intensity,
        repeat_across_time: false,
        background: BackgroundMaskConfig::default(),
    };

    let mut cfg_1_then_3 =
        PackagingConfig::default_for(t1_path.clone(), dir.path().join("out_1_3.m4d"));
    cfg_1_then_3.channels = vec![
        make_row(t1_path.clone(), "A"),
        make_row(t3_path.clone(), "B"),
    ];
    assert!(matches!(
        run_packaging(&cfg_1_then_3, &cancel, None),
        Err(PackagingError::InvalidConfig(_))
    ));

    let mut cfg_3_then_1 =
        PackagingConfig::default_for(t3_path.clone(), dir.path().join("out_3_1.m4d"));
    cfg_3_then_1.channels = vec![
        make_row(t3_path.clone(), "A"),
        make_row(t1_path.clone(), "B"),
    ];
    assert!(matches!(
        run_packaging(&cfg_3_then_1, &cancel, None),
        Err(PackagingError::InvalidConfig(_))
    ));

    let repeat_dest = dir.path().join("seg_repeat_first.m4d");
    let mut cfg_seg_repeat = PackagingConfig::default_for(t1_path.clone(), repeat_dest.clone());
    cfg_seg_repeat.channels = vec![
        ChannelSourceConfig {
            source_paths: vec![t1_path],
            label: "Seg".into(),
            kind: ChannelSourceKind::Segmentation,
            repeat_across_time: true,
            background: BackgroundMaskConfig::default(),
        },
        make_row(t3_path, "Int"),
    ];
    run_packaging(&cfg_seg_repeat, &cancel, None).unwrap();
    let repeat_reader = PackageReader::open(&repeat_dest).unwrap();
    assert_eq!(repeat_reader.manifest().timepoint_count, 3);
    assert_eq!(repeat_reader.manifest().packaged_segmentations.len(), 1);

    let id_src = dir.path().join("identity_u16.tif");
    write_u16_stack(&id_src, 32, 32, 8, None, 100);
    let id_dest = dir.path().join("identity.m4d");
    let mut id_cfg = PackagingConfig::default_for(id_src, id_dest.clone());
    id_cfg.target_intensity = IntensityType::U16;
    run_packaging(&id_cfg, &cancel, None).unwrap();

    let reader = PackageReader::open(&id_dest).unwrap();
    let ch = &reader.manifest().channels[0];
    assert_eq!(ch.package_range, [0, 65535]);
    assert_eq!(ch.source_range, [0.0, 65535.0]);
    assert_eq!(ch.valid_observed_range, [100.0, 2000.0]);
    assert!((ch.package_to_source(2000.0) - 2000.0).abs() < 1e-9);
}

#[test]
fn tiff_imagej_zero_dims_multifile_oob_ifd_and_mrc_overflow_and_multifile_4d() {
    let dir = tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let ij_zero = dir.path().join("ij_zero.tif");
    write_u16_stack(
        &ij_zero,
        16,
        16,
        2,
        Some("ImageJ=1.53\nimages=2\nchannels=0\nslices=0\nframes=1\n"),
        50,
    );
    let ij_insp = inspect_source(&ij_zero).unwrap();
    assert_eq!(ij_insp.dimensions_xyz, [16, 16, 2]);
    assert_eq!(ij_insp.channels.len(), 1);
    let ij_out = dir.path().join("ij_zero.m4d");
    run_packaging(
        &PackagingConfig::default_for(ij_zero, ij_out),
        &cancel,
        None,
    )
    .unwrap();

    let seq_dir = dir.path().join("multipage_bad_c");
    fs::create_dir(&seq_dir).unwrap();
    for i in 0..2 {
        write_u16_stack(
            &seq_dir.join(format!("t{i:02}.tif")),
            16,
            16,
            2,
            Some("ImageJ=1.53\nchannels=4\nslices=1\n"),
            10 + i * 100,
        );
    }
    let (seq_ds, seq_insp) = SourceDataset::open(&seq_dir).unwrap();
    assert_eq!(seq_insp.channels.len(), 1);
    assert_eq!(seq_insp.dimensions_xyz, [16, 16, 2]);
    assert_eq!(seq_insp.timepoint_count, 2);
    for t in 0..2 {
        for z in 0..2 {
            assert_eq!(seq_ds.read_plane_f32(t, 0, z).unwrap().len(), 16 * 16);
        }
    }
    assert!(seq_ds.read_plane_f32(2, 0, 0).is_err());
    assert!(seq_ds.read_plane_f32(0, 1, 0).is_err());
    assert!(seq_ds.read_plane_f32(0, 0, 2).is_err());
    assert!(seq_ds.read_band_f32(0, 0, 0, 8, 4).is_err());
    assert!(seq_ds.read_band_f32(0, 0, 0, 0, 17).is_err());
    assert_eq!(seq_ds.read_band_f32(0, 0, 0, 4, 8).unwrap().len(), 4 * 16);

    let mismatched_ifd = dir.path().join("mismatched_ifd.tif");
    {
        let file = File::create(&mismatched_ifd).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let img0 = enc.new_image::<Gray16>(16, 16).unwrap();
        img0.write_data(&[10u16; 16 * 16]).unwrap();
        let img1 = enc.new_image::<Gray16>(8, 8).unwrap();
        img1.write_data(&[20u16; 8 * 8]).unwrap();
    }
    let (mis_ds, _) = SourceDataset::open(&mismatched_ifd).unwrap();
    assert_eq!(mis_ds.read_plane_f32(0, 0, 0).unwrap().len(), 16 * 16);
    assert!(matches!(
        mis_ds.read_plane_f32(0, 0, 1),
        Err(PackagingError::Tiff { .. })
    ));

    let overflow_mrc = dir.path().join("overflow.mrc");
    {
        let mut hdr = [0u8; 1024];
        hdr[0..4].copy_from_slice(&2_000_000i32.to_le_bytes());
        hdr[4..8].copy_from_slice(&2_000_000i32.to_le_bytes());
        hdr[8..12].copy_from_slice(&2_000_000i32.to_le_bytes());
        hdr[12..16].copy_from_slice(&2i32.to_le_bytes());
        hdr[212] = 0x44;
        let mut f = File::create(&overflow_mrc).unwrap();
        f.write_all(&hdr).unwrap();
    }
    assert!(matches!(
        inspect_source(&overflow_mrc),
        Err(PackagingError::Mrc { .. })
    ));

    let mrc_dir = dir.path().join("multi4d_mrc");
    fs::create_dir(&mrc_dir).unwrap();
    let m0 = mrc_dir.join("part0.mrc");
    let m1 = mrc_dir.join("part1.mrc");
    write_synthetic_mrc_f32(&m0, 16, 16, 4, 2);
    write_synthetic_mrc_f32(&m1, 16, 16, 4, 2);
    let mrc_src = MrcSource::open(vec![m0, m1]).unwrap();
    assert_eq!(mrc_src.timepoint_count(), 4);
    assert_eq!(mrc_src.dimensions_xyz(), [16, 16, 4]);
    let t0_band = mrc_src.read_band_f32(0, 0, 0, 1).unwrap();
    let t1_band = mrc_src.read_band_f32(1, 0, 0, 1).unwrap();
    let t2_band = mrc_src.read_band_f32(2, 0, 0, 1).unwrap();
    let t3_band = mrc_src.read_band_f32(3, 0, 0, 1).unwrap();
    assert_eq!(t0_band, t2_band);
    assert_eq!(t1_band, t3_band);
    assert_ne!(t0_band, t1_band);
    assert!(mrc_src.read_band_f32(4, 0, 0, 1).is_err());
}
