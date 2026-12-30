use glam::DVec3;
use m4d_format::os::open_exclusive_lock;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::Gray16;
use tiff::tags::Tag;
use uuid::Uuid;

pub struct SyntheticBenchSuite {
    pub dense_256_2ch: PathBuf,
    pub series_4d_128: PathBuf,
    pub source_ome_tif: PathBuf,
}

impl SyntheticBenchSuite {
    pub fn ensure_cached(rebuild: bool) -> Self {
        let root = std::env::temp_dir().join("m4d-bench-suite-v1");
        std::fs::create_dir_all(&root).unwrap();
        let lock_path = root.join(".build.lock");
        let _lock = loop {
            match open_exclusive_lock(&lock_path) {
                Ok(l) => break l,
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };

        let dense_256_2ch = root.join("dense_256_2ch.m4d");
        let series_4d_128 = root.join("series_4d_128.m4d");
        let source_ome_tif = root.join("source_128x128x24.ome.tif");

        if rebuild {
            let _ = std::fs::remove_dir_all(&dense_256_2ch);
            let _ = std::fs::remove_dir_all(&series_4d_128);
            let _ = std::fs::remove_file(&source_ome_tif);
        }

        if !dense_256_2ch.join("index.bin").exists() {
            build_dense_256_2ch(&dense_256_2ch);
        }
        if !series_4d_128.join("index.bin").exists() {
            build_series_4d_128(&series_4d_128);
        }
        if !source_ome_tif.exists() {
            let tmp_tif = root.join(format!(".source_128x128x24.{}.tmp.tif", std::process::id()));
            write_bench_ome_tiff(&tmp_tif, 128, 128, 24, 2, 2);
            std::fs::rename(&tmp_tif, &source_ome_tif).unwrap();
        }
        Self {
            dense_256_2ch,
            series_4d_128,
            source_ome_tif,
        }
    }
}

fn build_dense_256_2ch(dest: &Path) {
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::parse_str("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee").unwrap(),
        dataset_name: "BenchDense256".to_string(),
        dataset_description: "Deterministic 256x256x128 2ch 2LOD benchmark dataset".to_string(),
        dimensions_xyz: [256, 256, 128],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.25, 0.25, 0.5]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [256, 256, 128],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [128, 128, 64],
                scale_xyz: [2, 2, 2],
            },
        ],
        channels: vec![
            ChannelInfo {
                label: "488".to_string(),
                source_type: "u16".to_string(),
                package_range: [0, 65535],
                source_range: [0.0, 65535.0],
                valid_observed_range: [0.0, 60000.0],
            },
            ChannelInfo {
                label: "560".to_string(),
                source_type: "u16".to_string(),
                package_range: [0, 65535],
                source_range: [0.0, 65535.0],
                valid_observed_range: [0.0, 60000.0],
            },
        ],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };

    let sample = |c: u32, x: f64, y: f64, z: f64| -> u16 {
        let p = DVec3::new(x, y, z);
        if c == 0 {
            let d1 = (p - DVec3::new(96.0, 112.0, 64.0)).length();
            let d2 = (p - DVec3::new(168.0, 148.0, 64.0)).length();
            let v1 = ((1.0 - d1 / 52.0).clamp(0.0, 1.0) * 58000.0) as u16;
            let v2 = ((1.0 - d2 / 40.0).clamp(0.0, 1.0) * 48000.0) as u16;
            v1.max(v2)
        } else {
            let d = (p - DVec3::new(128.0, 128.0, 64.0)).length();
            if (38.0..=58.0).contains(&d) { 46000 } else { 0 }
        }
    };

    let mut writer = PackageWriter::create(dest, manifest.clone()).unwrap();
    let mut hists = vec![vec![0u64; 65536]; 2];

    for (lod, lvl) in manifest.levels.iter().enumerate() {
        let grid = lvl.brick_grid_xyz();
        let sc = lvl.scale_xyz;
        for c in 0..2u32 {
            for bz in 0..grid[2] {
                for by in 0..grid[1] {
                    for bx in 0..grid[0] {
                        let mut payload = vec![0u16; BRICK_PAYLOAD_VOXELS];
                        for lz in 0..66usize {
                            let gz = ((bz as i32) * 64 + lz as i32 - 1) * (sc[2] as i32);
                            for ly in 0..66usize {
                                let gy = ((by as i32) * 64 + ly as i32 - 1) * (sc[1] as i32);
                                for lx in 0..66usize {
                                    let gx = ((bx as i32) * 64 + lx as i32 - 1) * (sc[0] as i32);
                                    let v = sample(c, f64::from(gx), f64::from(gy), f64::from(gz));
                                    payload[(lz * 66 + ly) * 66 + lx] = v;
                                    if lod == 0
                                        && (1..65).contains(&lx)
                                        && (1..65).contains(&ly)
                                        && (1..65).contains(&lz)
                                    {
                                        hists[c as usize][usize::from(v)] += 1;
                                    }
                                }
                            }
                        }
                        writer
                            .write_brick_u16(
                                BrickKey {
                                    t: 0,
                                    c,
                                    lod: lod as u32,
                                    bx,
                                    by,
                                    bz,
                                },
                                &payload,
                            )
                            .unwrap();
                    }
                }
            }
        }
    }
    writer.finish(&hists, true).unwrap();
}

fn build_series_4d_128(dest: &Path) {
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::parse_str("bbbbbbbb-cccc-4ddd-8eee-ffffffffffff").unwrap(),
        dataset_name: "BenchSeries4D".to_string(),
        dataset_description: "Deterministic 128x128x64 8T 2ch U8 playback dataset".to_string(),
        dimensions_xyz: [128, 128, 64],
        timepoint_count: 8,
        voxel_spacing_micrometers: Some([0.5, 0.5, 0.5]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: Some(0.1),
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [128, 128, 64],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [64, 64, 32],
                scale_xyz: [2, 2, 2],
            },
        ],
        channels: vec![
            ChannelInfo {
                label: "GFP".to_string(),
                source_type: "u8".to_string(),
                package_range: [0, 255],
                source_range: [0.0, 255.0],
                valid_observed_range: [0.0, 240.0],
            },
            ChannelInfo {
                label: "RFP".to_string(),
                source_type: "u8".to_string(),
                package_range: [0, 255],
                source_range: [0.0, 255.0],
                valid_observed_range: [0.0, 240.0],
            },
        ],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };

    let mut writer = PackageWriter::create(dest, manifest.clone()).unwrap();
    let mut hists = vec![vec![0u64; 256]; 2];
    for t in 0..8u32 {
        let shift = (t as f64) * 6.0;
        let center0 = DVec3::new(40.0 + shift, 64.0, 32.0);
        let center1 = DVec3::new(88.0 - shift, 64.0, 32.0);
        for (lod, lvl) in manifest.levels.iter().enumerate() {
            let grid = lvl.brick_grid_xyz();
            let sc = lvl.scale_xyz;
            for c in 0..2u32 {
                let ctr = if c == 0 { center0 } else { center1 };
                for bz in 0..grid[2] {
                    for by in 0..grid[1] {
                        for bx in 0..grid[0] {
                            let mut payload = vec![0u8; BRICK_PAYLOAD_VOXELS];
                            for lz in 0..66usize {
                                let gz = ((bz as i32) * 64 + lz as i32 - 1) * (sc[2] as i32);
                                for ly in 0..66usize {
                                    let gy = ((by as i32) * 64 + ly as i32 - 1) * (sc[1] as i32);
                                    for lx in 0..66usize {
                                        let gx =
                                            ((bx as i32) * 64 + lx as i32 - 1) * (sc[0] as i32);
                                        let d = (DVec3::new(
                                            f64::from(gx),
                                            f64::from(gy),
                                            f64::from(gz),
                                        ) - ctr)
                                            .length();
                                        let v = ((1.0 - d / 24.0).clamp(0.0, 1.0) * 235.0) as u8;
                                        payload[(lz * 66 + ly) * 66 + lx] = v;
                                        if lod == 0
                                            && (1..65).contains(&lx)
                                            && (1..65).contains(&ly)
                                            && (1..65).contains(&lz)
                                        {
                                            hists[c as usize][usize::from(v)] += 1;
                                        }
                                    }
                                }
                            }
                            writer
                                .write_brick_u8(
                                    BrickKey {
                                        t,
                                        c,
                                        lod: lod as u32,
                                        bx,
                                        by,
                                        bz,
                                    },
                                    &payload,
                                )
                                .unwrap();
                        }
                    }
                }
            }
        }
    }
    writer.finish(&hists, true).unwrap();
}

fn write_bench_ome_tiff(path: &Path, nx: u32, ny: u32, nz: u32, nc: u32, nt: u32) {
    let file = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
    let ome_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><OME xmlns="http://www.openmicroscopy.org/Schemas/OME/2016-06"><Image ID="Image:0"><Pixels DimensionOrder="XYZCT" SizeX="{nx}" SizeY="{ny}" SizeZ="{nz}" SizeC="{nc}" SizeT="{nt}" PhysicalSizeX="0.25" PhysicalSizeY="0.25" PhysicalSizeZ="0.5" PhysicalSizeXUnit="um" TimeIncrement="0.5"><Channel ID="Channel:0" Name="GFP"/><Channel ID="Channel:1" Name="RFP"/></Pixels></Image></OME>"#
    );
    let mut first = true;
    for t in 0..nt {
        for c in 0..nc {
            for z in 0..nz {
                let mut plane = vec![0u16; (nx * ny) as usize];
                for y in 0..ny {
                    for x in 0..nx {
                        plane[(y * nx + x) as usize] =
                            (((t + 1) * 8000 + (c + 1) * 4000 + x * 60 + y * 30 + z * 120) % 65535)
                                as u16;
                    }
                }
                let mut img = enc.new_image::<Gray16>(nx, ny).unwrap();
                if first {
                    img.encoder()
                        .write_tag(Tag::ImageDescription, ome_xml.as_str())
                        .unwrap();
                    first = false;
                }
                img.write_data(&plane).unwrap();
            }
        }
    }
}
