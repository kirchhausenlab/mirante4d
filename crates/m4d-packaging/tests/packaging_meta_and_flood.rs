use m4d_format::{BrickKey, IntensityType, PackageReader, PhysicalUnit};
use m4d_packaging::{
    BackgroundMaskConfig, BrickBackgroundMask, PackagingConfig, PackagingError, PackagingWarning,
    SourceDataset, inspect_source, run_packaging,
};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::{Gray16, Gray32Float};
use tiff::tags::Tag;

fn push_ifd_entry(buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, val_bytes: [u8; 4]) {
    buf.extend_from_slice(&tag.to_le_bytes());
    buf.extend_from_slice(&field_type.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&val_bytes);
}

fn write_gray16_tiff_with_utf8_desc(path: &Path, width: u32, height: u32, desc: &str) {
    let mut desc_bytes = desc.as_bytes().to_vec();
    desc_bytes.push(0);
    let data_bytes = width * height * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    let entry_count: u16 = 10;
    let ifd_size = 2u32 + u32::from(entry_count) * 12 + 4;
    let desc_off = 8u32 + ifd_size;
    let data_off = desc_off + desc_bytes.len() as u32;
    out.extend_from_slice(&entry_count.to_le_bytes());
    push_ifd_entry(&mut out, 256, 4, 1, width.to_le_bytes());
    push_ifd_entry(&mut out, 257, 4, 1, height.to_le_bytes());
    push_ifd_entry(&mut out, 258, 3, 1, [16, 0, 0, 0]);
    push_ifd_entry(&mut out, 259, 3, 1, [1, 0, 0, 0]);
    push_ifd_entry(&mut out, 262, 3, 1, [1, 0, 0, 0]);
    push_ifd_entry(
        &mut out,
        270,
        2,
        desc_bytes.len() as u32,
        desc_off.to_le_bytes(),
    );
    push_ifd_entry(&mut out, 273, 4, 1, data_off.to_le_bytes());
    push_ifd_entry(&mut out, 277, 3, 1, [1, 0, 0, 0]);
    push_ifd_entry(&mut out, 278, 4, 1, height.to_le_bytes());
    push_ifd_entry(&mut out, 279, 4, 1, data_bytes.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&desc_bytes);
    for _ in 0..(width * height) {
        out.extend_from_slice(&1u16.to_le_bytes());
    }
    fs::write(path, out).unwrap();
}

fn write_f16_strip_tiff(
    path: &Path,
    width: u32,
    height: u32,
    depth: u32,
    pixel_fn: impl Fn(u32, u32, u32) -> u16,
) {
    let data_bytes = width * height * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    for z in 0..depth {
        let ifd_off = out.len() as u32;
        let entry_count: u16 = 10;
        let data_off = ifd_off + 2 + u32::from(entry_count) * 12 + 4;
        let next_ifd_off = if z + 1 < depth {
            data_off + data_bytes
        } else {
            0
        };
        out.extend_from_slice(&entry_count.to_le_bytes());
        push_ifd_entry(&mut out, 256, 4, 1, width.to_le_bytes());
        push_ifd_entry(&mut out, 257, 4, 1, height.to_le_bytes());
        push_ifd_entry(&mut out, 258, 3, 1, [16, 0, 0, 0]);
        push_ifd_entry(&mut out, 259, 3, 1, [1, 0, 0, 0]);
        push_ifd_entry(&mut out, 262, 3, 1, [1, 0, 0, 0]);
        push_ifd_entry(&mut out, 273, 4, 1, data_off.to_le_bytes());
        push_ifd_entry(&mut out, 277, 3, 1, [1, 0, 0, 0]);
        push_ifd_entry(&mut out, 278, 4, 1, height.to_le_bytes());
        push_ifd_entry(&mut out, 279, 4, 1, data_bytes.to_le_bytes());
        push_ifd_entry(&mut out, 339, 3, 1, [3, 0, 0, 0]);
        out.extend_from_slice(&next_ifd_off.to_le_bytes());
        for y in 0..height {
            for x in 0..width {
                out.extend_from_slice(&pixel_fn(x, y, z).to_le_bytes());
            }
        }
    }
    fs::write(path, out).unwrap();
}

fn write_mrc_i8(path: &Path, nx: u32, ny: u32, nz: u32, values: &[i8]) {
    assert_eq!(values.len(), (nx * ny * nz) as usize);
    let mut hdr = [0u8; 1024];
    hdr[0..4].copy_from_slice(&(nx as i32).to_le_bytes());
    hdr[4..8].copy_from_slice(&(ny as i32).to_le_bytes());
    hdr[8..12].copy_from_slice(&(nz as i32).to_le_bytes());
    hdr[12..16].copy_from_slice(&0i32.to_le_bytes());
    hdr[28..32].copy_from_slice(&(nx as i32).to_le_bytes());
    hdr[32..36].copy_from_slice(&(ny as i32).to_le_bytes());
    hdr[36..40].copy_from_slice(&(nz as i32).to_le_bytes());
    hdr[40..44].copy_from_slice(&((nx as f32) * 100.0).to_le_bytes());
    hdr[44..48].copy_from_slice(&((ny as f32) * 100.0).to_le_bytes());
    hdr[48..52].copy_from_slice(&((nz as f32) * 100.0).to_le_bytes());
    hdr[212] = 0x44;
    let mut f = File::create(path).unwrap();
    f.write_all(&hdr).unwrap();
    let bytes: Vec<u8> = values.iter().map(|&v| v as u8).collect();
    f.write_all(&bytes).unwrap();
}

#[test]
fn imagej_resolution_provenance_ome_units_dimension_order_and_mrc_i8() {
    let dir = tempdir().unwrap();

    let write_ij = |name: &str, res_unit: u16, px_per_unit: u32, desc: &str| {
        let path = dir.path().join(name);
        let file = File::create(&path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let mut img = enc.new_image::<Gray16>(8, 8).unwrap();
        img.encoder()
            .write_tag(Tag::ImageDescription, desc)
            .unwrap();
        img.encoder()
            .write_tag(
                Tag::XResolution,
                tiff::encoder::Rational {
                    n: px_per_unit,
                    d: 1,
                },
            )
            .unwrap();
        img.encoder()
            .write_tag(
                Tag::YResolution,
                tiff::encoder::Rational {
                    n: px_per_unit,
                    d: 1,
                },
            )
            .unwrap();
        img.encoder()
            .write_tag(Tag::ResolutionUnit, res_unit)
            .unwrap();
        img.write_data(&[10u16; 64]).unwrap();
        path
    };

    let ij_none = write_ij(
        "ij_none.tif",
        1,
        2,
        "ImageJ=1.54\nunit=nm\nspacing=5.0\nfinterval=1.5\n",
    );
    let insp_none = inspect_source(&ij_none).unwrap();
    let sp_none = insp_none.voxel_spacing_micrometers.unwrap();
    assert!((sp_none[0] - 0.0005).abs() < 1e-12);
    assert!((sp_none[1] - 0.0005).abs() < 1e-12);
    assert!((sp_none[2] - 0.005).abs() < 1e-12);
    assert_eq!(
        insp_none.preferred_physical_unit,
        Some(PhysicalUnit::Nanometer)
    );

    let ij_inch = write_ij(
        "ij_inch.tif",
        2,
        100,
        "ImageJ=1.54\nunit=mm\nspacing=0.5\nfinterval=inf\n",
    );
    let insp_inch = inspect_source(&ij_inch).unwrap();
    let sp_inch = insp_inch.voxel_spacing_micrometers.unwrap();
    assert!((sp_inch[0] - 254.0).abs() < 1e-9);
    assert!((sp_inch[1] - 254.0).abs() < 1e-9);
    assert!((sp_inch[2] - 500.0).abs() < 1e-9);
    assert_eq!(insp_inch.time_step_seconds, None);

    let ij_cm = write_ij("ij_cm.tif", 3, 100, "ImageJ=1.54\nunit=mm\nspacing=0.2\n");
    let sp_cm = inspect_source(&ij_cm)
        .unwrap()
        .voxel_spacing_micrometers
        .unwrap();
    assert!((sp_cm[0] - 100.0).abs() < 1e-9);
    assert!((sp_cm[2] - 200.0).abs() < 1e-9);

    let ome_units = dir.path().join("ome_units.ome.tif");
    let xml = r#"<OME><Image ID='Image:0' Name='fake SizeC="9" PhysicalSizeX="999"'><Pixels DimensionOrder='XYZCT' SizeX='4' SizeY='4' SizeZ='1' SizeC='1' SizeT='1' PhysicalSizeX='2' PhysicalSizeXUnit='nm' PhysicalSizeY='5' PhysicalSizeYUnit='Å' PhysicalSizeZ='0.1' PhysicalSizeZUnit='cm' TimeIncrement='250' TimeIncrementUnit='ms'/></Image></OME>"#;
    write_gray16_tiff_with_utf8_desc(&ome_units, 4, 4, xml);
    let insp_ome = inspect_source(&ome_units).unwrap();
    assert_eq!(insp_ome.channels.len(), 1);
    let sp_ome = insp_ome.voxel_spacing_micrometers.unwrap();
    assert!((sp_ome[0] - 0.002).abs() < 1e-12);
    assert!((sp_ome[1] - 0.0005).abs() < 1e-12);
    assert!((sp_ome[2] - 1000.0).abs() < 1e-9);
    assert!((insp_ome.time_step_seconds.unwrap() - 0.25).abs() < 1e-12);

    let ome_pixel = dir.path().join("ome_pixel.ome.tif");
    let xml_px = r#"<OME><Image><Pixels DimensionOrder="XYZCT" SizeX="4" SizeY="4" SizeZ="1" SizeC="1" SizeT="1" PhysicalSizeX="2" PhysicalSizeXUnit="pixel" PhysicalSizeY="2" PhysicalSizeYUnit="pixel" PhysicalSizeZ="2" PhysicalSizeZUnit="pixel"/></Image></OME>"#;
    write_gray16_tiff_with_utf8_desc(&ome_pixel, 4, 4, xml_px);
    let insp_px = inspect_source(&ome_pixel).unwrap();
    assert_eq!(insp_px.voxel_spacing_micrometers, None);
    assert_eq!(insp_px.preferred_physical_unit, None);

    let ome_meter = dir.path().join("ome_meter.ome.tif");
    let xml_m = r#"<OME><Image><Pixels DimensionOrder="XYZCT" SizeX="4" SizeY="4" SizeZ="1" SizeC="1" SizeT="1" PhysicalSizeX="1" PhysicalSizeXUnit="m" PhysicalSizeY="1" PhysicalSizeYUnit="m" PhysicalSizeZ="1" PhysicalSizeZUnit="m" TimeIncrement="2" TimeIncrementUnit="min"/></Image></OME>"#;
    write_gray16_tiff_with_utf8_desc(&ome_meter, 4, 4, xml_m);
    let insp_meter = inspect_source(&ome_meter).unwrap();
    assert_eq!(insp_meter.voxel_spacing_micrometers, Some([1e6, 1e6, 1e6]));
    assert_eq!(insp_meter.time_step_seconds, Some(120.0));

    let seq_dir = dir.path().join("ome_seq_xyzct");
    fs::create_dir(&seq_dir).unwrap();
    let xml_seq = r#"<OME><Image><Pixels DimensionOrder="XYZCT" SizeX="4" SizeY="4" SizeZ="2" SizeC="2" SizeT="2"/></Image></OME>"#;
    for t in 0..2u16 {
        let path = seq_dir.join(format!("t{t}.ome.tif"));
        let file = File::create(&path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let mut first = true;
        for c in 0..2u16 {
            for z in 0..2u16 {
                let mut img = enc.new_image::<Gray16>(4, 4).unwrap();
                if first && t == 0 {
                    img.encoder()
                        .write_tag(Tag::ImageDescription, xml_seq)
                        .unwrap();
                    first = false;
                }
                let val = 1000 * t + 100 * c + 10 * z + 1;
                img.write_data(&[val; 16]).unwrap();
            }
        }
    }
    let (seq_ds, _) = SourceDataset::open(&seq_dir).unwrap();
    assert_eq!(seq_ds.read_plane_f32(0, 0, 1).unwrap()[0], 11.0);
    assert_eq!(seq_ds.read_plane_f32(0, 1, 0).unwrap()[0], 101.0);
    assert_eq!(seq_ds.read_plane_f32(1, 1, 1).unwrap()[0], 1111.0);

    let mrc_path = dir.path().join("signed_i8.mrc");
    let vals = vec![-120i8, -1, 0, 127, -64, 32, -10, 10];
    write_mrc_i8(&mrc_path, 4, 2, 1, &vals);
    let (mrc_ds, mrc_insp) = SourceDataset::open(&mrc_path).unwrap();
    assert_eq!(mrc_insp.channels[0].source_type, "i8");
    let decoded = mrc_ds.read_band_f32(0, 0, 0, 0, 1).unwrap();
    assert_eq!(decoded, vec![-120.0, -1.0, 0.0, 127.0]);
    let mrc_out = dir.path().join("signed_i8.m4d");
    let mut mrc_cfg = PackagingConfig::default_for(mrc_path, mrc_out.clone());
    mrc_cfg.target_intensity = IntensityType::U8;
    run_packaging(&mrc_cfg, &Arc::new(AtomicBool::new(false)), None).unwrap();
    let mrc_rdr = PackageReader::open(&mrc_out).unwrap();
    assert_eq!(
        mrc_rdr.manifest().channels[0].valid_observed_range,
        [-120.0, 127.0]
    );
}

#[test]
fn corrupt_ifd_f16_multiband_warning_and_flood_fill_edge_cases() {
    let dir = tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let corrupt = dir.path().join("corrupt.tif");
    {
        let file = File::create(&corrupt).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        enc.write_image::<Gray16>(4, 4, &[1u16; 16]).unwrap();
        enc.write_image::<Gray16>(4, 4, &[2u16; 16]).unwrap();
    }
    let mut bytes = fs::read(&corrupt).unwrap();
    let ifd0 = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let count0 = u16::from_le_bytes(bytes[ifd0..ifd0 + 2].try_into().unwrap()) as usize;
    let ifd1 = u32::from_le_bytes(
        bytes[ifd0 + 2 + count0 * 12..ifd0 + 6 + count0 * 12]
            .try_into()
            .unwrap(),
    ) as usize;
    let count1 = u16::from_le_bytes(bytes[ifd1..ifd1 + 2].try_into().unwrap()) as usize;
    let bad_next = (bytes.len() as u32) + 1024;
    bytes[ifd1 + 2 + count1 * 12..ifd1 + 6 + count1 * 12].copy_from_slice(&bad_next.to_le_bytes());
    fs::write(&corrupt, &bytes).unwrap();
    assert!(matches!(
        SourceDataset::open(&corrupt),
        Err(PackagingError::Tiff { .. })
    ));

    let f16_path = dir.path().join("half_multiband.tif");
    write_f16_strip_tiff(&f16_path, 70, 70, 2, |x, y, z| match (x, y, z) {
        (0, 63, 0) => 0x7E00,
        (0, 64, 0) => 0x7C00,
        (1, 0, 1) => 0xC100,
        (2, 0, 1) => 0x4400,
        _ => 0x3C00,
    });
    let (f16_ds, f16_insp) = SourceDataset::open(&f16_path).unwrap();
    assert_eq!(f16_insp.channels[0].source_type, "f16");
    assert_eq!(f16_ds.read_plane_f32(0, 0, 1).unwrap()[1], -2.5);
    assert_eq!(f16_ds.read_plane_f32(0, 0, 1).unwrap()[2], 4.0);
    let f16_a = dir.path().join("f16_a.m4d");
    let f16_b = dir.path().join("f16_b.m4d");
    let out_a = run_packaging(
        &PackagingConfig::default_for(f16_path.clone(), f16_a.clone()),
        &cancel,
        None,
    )
    .unwrap();
    let mut cfg_b = PackagingConfig::default_for(f16_path, f16_b.clone());
    cfg_b.force_mode_b = true;
    let out_b = run_packaging(&cfg_b, &cancel, None).unwrap();
    assert_eq!(
        out_a.warnings,
        vec![PackagingWarning::NonfiniteReplacements {
            channel: "Channel 1".into(),
            count: 2,
        }]
    );
    assert_eq!(out_a.warnings, out_b.warnings);
    let rdr_a = PackageReader::open(&f16_a).unwrap();
    let rdr_b = PackageReader::open(&f16_b).unwrap();
    assert_eq!(rdr_a.histograms(), rdr_b.histograms());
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
            assert_eq!(
                rdr_a.read_brick(key).unwrap(),
                rdr_b.read_brick(key).unwrap()
            );
        }
    }

    let small_path = dir.path().join("small_f32.tif");
    {
        let file = File::create(&small_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let mut plane = vec![0.0f32; 8 * 8];
        plane[4 * 8 + 4] = 1e-5;
        enc.write_image::<Gray32Float>(8, 8, &plane).unwrap();
    }
    let (small_ds, _) = SourceDataset::open(&small_path).unwrap();
    let small_mask = BrickBackgroundMask::build_for_volume(
        &small_ds,
        0,
        0,
        &BackgroundMaskConfig {
            values: vec![0.0],
            seeds: Vec::new(),
            remove_nonfinite: false,
            dilation_radius: 0,
            share_with_other_channels: false,
        },
        &cancel,
    )
    .unwrap();
    assert!(small_mask.is_masked(0, 0, 0));
    assert!(!small_mask.is_masked(4, 4, 0));

    let large_path = dir.path().join("large_f32.tif");
    {
        let file = File::create(&large_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        let mut plane = vec![1e7f32; 8 * 8];
        plane[4 * 8 + 4] = 1e7 + 100.0;
        enc.write_image::<Gray32Float>(8, 8, &plane).unwrap();
    }
    let (large_ds, _) = SourceDataset::open(&large_path).unwrap();
    let large_mask = BrickBackgroundMask::build_for_volume(
        &large_ds,
        0,
        0,
        &BackgroundMaskConfig {
            values: vec![1e7],
            seeds: Vec::new(),
            remove_nonfinite: false,
            dilation_radius: 0,
            share_with_other_channels: false,
        },
        &cancel,
    )
    .unwrap();
    assert!(large_mask.is_masked(0, 0, 0));
    assert!(!large_mask.is_masked(4, 4, 0));

    let nf_path = dir.path().join("seed_nf.tif");
    {
        let file = File::create(&nf_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        for z in 0..5u32 {
            let mut plane = vec![50.0f32; 9 * 9];
            if z == 0 || z == 4 {
                plane.fill(0.0);
            } else {
                for y in 0..9u32 {
                    plane[(y * 9) as usize] = 0.0;
                    plane[(y * 9 + 8) as usize] = 0.0;
                }
                for x in 0..9u32 {
                    plane[x as usize] = 0.0;
                    plane[(8 * 9 + x) as usize] = 0.0;
                }
                if z == 2 {
                    plane[4 * 9 + 4] = 0.0;
                    plane[2 * 9 + 2] = f32::NAN;
                }
            }
            enc.write_image::<Gray32Float>(9, 9, &plane).unwrap();
        }
    }
    let (nf_ds, _) = SourceDataset::open(&nf_path).unwrap();
    let nf_mask = BrickBackgroundMask::build_for_volume(
        &nf_ds,
        0,
        0,
        &BackgroundMaskConfig {
            values: vec![f64::NAN],
            seeds: vec![[4, 4, 2]],
            remove_nonfinite: true,
            dilation_radius: 1,
            share_with_other_channels: false,
        },
        &cancel,
    )
    .unwrap();
    assert!(!nf_mask.is_masked(0, 0, 0));
    assert!(nf_mask.is_masked(4, 4, 2));
    assert!(nf_mask.is_masked(5, 4, 2));
    assert!(nf_mask.is_masked(2, 2, 2));
    assert!(nf_mask.is_masked(3, 2, 2));
    assert!(nf_mask.is_masked(2, 2, 3));

    let max_rad = BrickBackgroundMask::build_for_volume(
        &nf_ds,
        0,
        0,
        &BackgroundMaskConfig {
            values: vec![0.0],
            seeds: Vec::new(),
            remove_nonfinite: true,
            dilation_radius: u32::MAX,
            share_with_other_channels: false,
        },
        &cancel,
    )
    .unwrap();
    assert!(max_rad.is_masked(4, 4, 2));
}
