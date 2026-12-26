use m4d_annotations::{LabelChunkKey, SegmentationStore};
use m4d_format::{BrickKey, IntensityType, PackageReader};
use m4d_packaging::{
    BackgroundMaskConfig, ChannelSourceConfig, ChannelSourceKind, PackagingConfig, SourceDataset,
    run_packaging,
};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::Gray16;
use tiff::tags::Tag;

fn push_ifd_entry(buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, val_bytes: [u8; 4]) {
    buf.extend_from_slice(&tag.to_le_bytes());
    buf.extend_from_slice(&field_type.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&val_bytes);
}

fn write_tiled_gray16_tiff(
    path: &Path,
    dims: [u32; 3],
    tile_dims: [u32; 2],
    sample_format: u16,
    pixel_fn: impl Fn(u32, u32, u32) -> u16,
) {
    let [width, height, depth] = dims;
    let [tile_w, tile_h] = tile_dims;
    let tiles_across = width.div_ceil(tile_w);
    let tiles_down = height.div_ceil(tile_h);
    let tile_count = tiles_across * tiles_down;
    let tile_pixels = (tile_w as usize) * (tile_h as usize);
    let tile_bytes = (tile_pixels * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());

    for z in 0..depth {
        let ifd_off = out.len() as u32;
        let entry_count: u16 = 11;
        let ifd_size = 2u32 + u32::from(entry_count) * 12 + 4;
        let offsets_off = ifd_off + ifd_size;
        let counts_off = offsets_off + tile_count * 4;
        let data_off = counts_off + tile_count * 4;
        let next_ifd_off = if z + 1 < depth {
            data_off + tile_count * tile_bytes
        } else {
            0
        };

        out.extend_from_slice(&entry_count.to_le_bytes());
        push_ifd_entry(&mut out, 256, 4, 1, width.to_le_bytes());
        push_ifd_entry(&mut out, 257, 4, 1, height.to_le_bytes());
        push_ifd_entry(&mut out, 258, 3, 1, [16, 0, 0, 0]);
        push_ifd_entry(&mut out, 259, 3, 1, [1, 0, 0, 0]);
        push_ifd_entry(&mut out, 262, 3, 1, [1, 0, 0, 0]);
        push_ifd_entry(&mut out, 277, 3, 1, [1, 0, 0, 0]);
        push_ifd_entry(&mut out, 322, 4, 1, tile_w.to_le_bytes());
        push_ifd_entry(&mut out, 323, 4, 1, tile_h.to_le_bytes());
        if tile_count == 1 {
            push_ifd_entry(&mut out, 324, 4, 1, data_off.to_le_bytes());
            push_ifd_entry(&mut out, 325, 4, 1, tile_bytes.to_le_bytes());
        } else {
            push_ifd_entry(&mut out, 324, 4, tile_count, offsets_off.to_le_bytes());
            push_ifd_entry(&mut out, 325, 4, tile_count, counts_off.to_le_bytes());
        }
        push_ifd_entry(&mut out, 339, 3, 1, [sample_format as u8, 0, 0, 0]);
        out.extend_from_slice(&next_ifd_off.to_le_bytes());

        for ti in 0..tile_count {
            let off = data_off + ti * tile_bytes;
            out.extend_from_slice(&off.to_le_bytes());
        }
        for _ in 0..tile_count {
            out.extend_from_slice(&tile_bytes.to_le_bytes());
        }
        for ty in 0..tiles_down {
            for tx in 0..tiles_across {
                for ly in 0..tile_h {
                    let y = ty * tile_h + ly;
                    for lx in 0..tile_w {
                        let x = tx * tile_w + lx;
                        let v = if x < width && y < height {
                            pixel_fn(x, y, z)
                        } else {
                            0
                        };
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
    }

    fs::write(path, out).unwrap();
}

fn assert_packages_identical(out_a: &Path, out_b: &Path) {
    let rdr_a = PackageReader::open(out_a).unwrap();
    let rdr_b = PackageReader::open(out_b).unwrap();
    assert_eq!(rdr_a.manifest().levels, rdr_b.manifest().levels);
    assert_eq!(rdr_a.histograms(), rdr_b.histograms());
    for lod in 0..rdr_a.manifest().levels.len() as u32 {
        let grid = rdr_a.manifest().levels[lod as usize].brick_grid_xyz();
        for t in 0..rdr_a.manifest().timepoint_count {
            for c in 0..rdr_a.manifest().channels.len() as u32 {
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
}

#[test]
fn multistrip_and_tiled_tiffs_read_partial_bands_and_match_modes() {
    let dir = tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let [nx, ny, nz] = [70u32, 70u32, 6u32];

    let strip_path = dir.path().join("multistrip.tif");
    {
        let file = File::create(&strip_path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        for z in 0..nz {
            let mut img = enc.new_image::<Gray16>(nx, ny).unwrap();
            img.rows_per_strip(16).unwrap();
            let mut plane = Vec::with_capacity((nx * ny) as usize);
            for y in 0..ny {
                for x in 0..nx {
                    plane.push(((z * 1000 + y * 13 + x * 7) % 65000) as u16);
                }
            }
            img.write_data(&plane).unwrap();
        }
    }

    let (strip_ds, _) = SourceDataset::open(&strip_path).unwrap();
    let full_plane = strip_ds.read_plane_f32(0, 0, 3).unwrap();
    for (y0, y1) in [(0, 1), (15, 18), (31, 65), (63, 70)] {
        let band = strip_ds.read_band_f32(0, 0, 3, y0, y1).unwrap();
        assert_eq!(
            band,
            full_plane[(y0 * nx) as usize..(y1 * nx) as usize],
            "strip band {y0}..{y1} mismatch"
        );
    }

    let strip_a = dir.path().join("strip_a.m4d");
    let strip_b = dir.path().join("strip_b.m4d");
    let mut cfg_a = PackagingConfig::default_for(strip_path.clone(), strip_a.clone());
    cfg_a.target_intensity = IntensityType::U16;
    let res_a = run_packaging(&cfg_a, &cancel, None).unwrap();
    assert!(!res_a.used_mode_b);
    let mut cfg_b = cfg_a.clone();
    cfg_b.destination_path = strip_b.clone();
    cfg_b.force_mode_b = true;
    let res_b = run_packaging(&cfg_b, &cancel, None).unwrap();
    assert!(res_b.used_mode_b);
    assert_packages_identical(&strip_a, &strip_b);

    let tiled_path = dir.path().join("tiled.tif");
    write_tiled_gray16_tiff(&tiled_path, [70, 70, 4], [32, 32], 1, |x, y, z| {
        ((z * 2000 + y * 19 + x * 11) % 65000) as u16
    });
    let (tile_ds, _) = SourceDataset::open(&tiled_path).unwrap();
    let tile_full = tile_ds.read_plane_f32(0, 0, 2).unwrap();
    for (y0, y1) in [(0, 5), (30, 35), (63, 70)] {
        let band = tile_ds.read_band_f32(0, 0, 2, y0, y1).unwrap();
        assert_eq!(
            band,
            tile_full[(y0 * 70) as usize..(y1 * 70) as usize],
            "tile band {y0}..{y1} mismatch"
        );
    }
    let tile_a = dir.path().join("tile_a.m4d");
    let tile_b = dir.path().join("tile_b.m4d");
    let mut tcfg_a = PackagingConfig::default_for(tiled_path.clone(), tile_a.clone());
    tcfg_a.target_intensity = IntensityType::U16;
    run_packaging(&tcfg_a, &cancel, None).unwrap();
    let mut tcfg_b = tcfg_a;
    tcfg_b.destination_path = tile_b.clone();
    tcfg_b.force_mode_b = true;
    run_packaging(&tcfg_b, &cancel, None).unwrap();
    assert_packages_identical(&tile_a, &tile_b);
}

#[test]
fn multislab_segmentation_preserves_coarse_lod_and_all_channels() {
    let dir = tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let intensity_path = dir.path().join("int_z70.tif");
    let seg_path = dir.path().join("seg_z70.tif");
    {
        let fi = File::create(&intensity_path).unwrap();
        let mut ei = TiffEncoder::new(BufWriter::new(fi)).unwrap();
        let fs_file = File::create(&seg_path).unwrap();
        let mut es = TiffEncoder::new(BufWriter::new(fs_file)).unwrap();
        for z in 0..70u32 {
            ei.write_image::<Gray16>(16, 16, &vec![(z + 1) as u16 * 100; 256])
                .unwrap();
            let mut splane = vec![0u16; 256];
            if z == 10 {
                splane[5 * 16 + 4] = 1;
            }
            if z == 67 {
                splane[8 * 16 + 7] = 2;
            }
            es.write_image::<Gray16>(16, 16, &splane).unwrap();
        }
    }
    let out_slab = dir.path().join("slab_seg.m4d");
    let mut cfg = PackagingConfig::default_for(intensity_path, out_slab.clone());
    cfg.channels = vec![
        ChannelSourceConfig {
            source_paths: vec![cfg.source_path.clone()],
            label: "Raw".into(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
        ChannelSourceConfig {
            source_paths: vec![seg_path],
            label: "Labels".into(),
            kind: ChannelSourceKind::Segmentation,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
    ];
    run_packaging(&cfg, &cancel, None).unwrap();
    let rdr = PackageReader::open(&out_slab).unwrap();
    let db = out_slab.join(&rdr.manifest().packaged_segmentations[0].relative_path);
    let mut store = SegmentationStore::open(
        &db,
        rdr.manifest().dimensions_xyz,
        rdr.manifest().levels.clone(),
    )
    .unwrap();
    let cid = store.list_channels().unwrap()[0].id;
    let ids: Vec<u16> = store
        .list_labels(cid)
        .unwrap()
        .iter()
        .map(|l| l.label_id)
        .collect();
    assert_eq!(ids, vec![1, 2]);
    let c0 = store
        .read_chunk(LabelChunkKey {
            channel: cid,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        })
        .unwrap();
    let c1 = store
        .read_chunk(LabelChunkKey {
            channel: cid,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 1,
        })
        .unwrap();
    assert_eq!(c0[(10 * 64 + 5) * 64 + 4], 1);
    assert_eq!(c1[(3 * 64 + 8) * 64 + 7], 2);
    if rdr.manifest().levels.len() > 1 {
        let lod1 = store
            .read_chunk(LabelChunkKey {
                channel: cid,
                t: 0,
                lod: 1,
                bx: 0,
                by: 0,
                bz: 0,
            })
            .unwrap();
        assert!(lod1.contains(&1));
        assert!(lod1.contains(&2));
    }

    let mc_int = dir.path().join("mc_int.tif");
    let mc_seg = dir.path().join("mc_seg.ome.tif");
    let ome_xml = r#"<OME><Image ID='Image:0'><Pixels DimensionOrder='XYZCT' SizeX='8' SizeY='8' SizeZ='2' SizeC='2' SizeT='1'><Channel ID='Channel:0' Name='Nuclei'/><Channel ID='Channel:1' Name='Cells'/></Pixels></Image></OME>"#;
    {
        let fi = File::create(&mc_int).unwrap();
        let mut ei = TiffEncoder::new(BufWriter::new(fi)).unwrap();
        let fs_file = File::create(&mc_seg).unwrap();
        let mut es = TiffEncoder::new(BufWriter::new(fs_file)).unwrap();
        for _z in 0..2 {
            ei.write_image::<Gray16>(8, 8, &[100u16; 64]).unwrap();
        }
        let mut first = true;
        for c in 0..2u16 {
            for z in 0..2u16 {
                let mut plane = vec![0u16; 64];
                if z == 0 {
                    plane[1] = if c == 0 { 11 } else { 22 };
                }
                let mut img = es.new_image::<Gray16>(8, 8).unwrap();
                if first {
                    img.encoder()
                        .write_tag(Tag::ImageDescription, ome_xml)
                        .unwrap();
                    first = false;
                }
                img.write_data(&plane).unwrap();
            }
        }
    }
    let out_mc = dir.path().join("mc_seg.m4d");
    let mut mc_cfg = PackagingConfig::default_for(mc_int.clone(), out_mc.clone());
    mc_cfg.channels = vec![
        ChannelSourceConfig {
            source_paths: vec![mc_int],
            label: "Raw".into(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
        ChannelSourceConfig {
            source_paths: vec![mc_seg],
            label: String::new(),
            kind: ChannelSourceKind::Segmentation,
            repeat_across_time: false,
            background: BackgroundMaskConfig::default(),
        },
    ];
    run_packaging(&mc_cfg, &cancel, None).unwrap();
    let mc_rdr = PackageReader::open(&out_mc).unwrap();
    assert_eq!(mc_rdr.manifest().packaged_segmentations.len(), 2);
    assert_eq!(mc_rdr.manifest().packaged_segmentations[0].label, "Nuclei");
    assert_eq!(mc_rdr.manifest().packaged_segmentations[1].label, "Cells");
    for (idx, expected) in [(0, 11u16), (1, 22u16)] {
        let db = out_mc.join(&mc_rdr.manifest().packaged_segmentations[idx].relative_path);
        let st = SegmentationStore::open(
            &db,
            mc_rdr.manifest().dimensions_xyz,
            mc_rdr.manifest().levels.clone(),
        )
        .unwrap();
        let ch_id = st.list_channels().unwrap()[0].id;
        let lbls = st.list_labels(ch_id).unwrap();
        assert_eq!(lbls.len(), 1);
        assert_eq!(lbls[0].label_id, expected);
    }
}
