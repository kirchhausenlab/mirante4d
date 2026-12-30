use glam::DVec3;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub fn build_multi_channel_2lod_pkg(dir: &Path) -> PathBuf {
    let dest = dir.join("multi_2lod.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Multi2Lod".to_string(),
        dataset_description: "2-channel 2-LOD anisotropic test volume".to_string(),
        dimensions_xyz: [128, 128, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.25, 0.25, 0.5]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: Some(1.0),
        glass_reference: None,
        intensity_type: IntensityType::U16,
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
                label: "488".to_string(),
                source_type: "f32".to_string(),
                package_range: [0, 65535],
                source_range: [100.0, 1100.0],
                valid_observed_range: [100.0, 900.0],
            },
            ChannelInfo {
                label: "560".to_string(),
                source_type: "u16".to_string(),
                package_range: [0, 65535],
                source_range: [0.0, 65535.0],
                valid_observed_range: [1000.0, 50000.0],
            },
        ],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };

    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut hist0 = vec![0u64; 65536];
    let mut hist1 = vec![0u64; 65536];

    for c in 0..2u32 {
        for by in 0..2u32 {
            for bx in 0..2u32 {
                let val: u16 = quadrant_val(c, bx, by);
                let mut payload = vec![0u16; BRICK_PAYLOAD_VOXELS];
                for z in 1..65 {
                    for y in 1..65 {
                        for x in 1..65 {
                            payload[(z * 66 + y) * 66 + x] = val;
                        }
                    }
                }
                if c == 0 {
                    hist0[usize::from(val)] += 64 * 64 * 64;
                } else {
                    hist1[usize::from(val)] += 64 * 64 * 64;
                }
                writer
                    .write_brick_u16(
                        BrickKey {
                            t: 0,
                            c,
                            lod: 0,
                            bx,
                            by,
                            bz: 0,
                        },
                        &payload,
                    )
                    .unwrap();
            }
        }

        let mut l1 = vec![0u16; BRICK_PAYLOAD_VOXELS];
        for z in 1..33 {
            for y in 1..65 {
                for x in 1..65 {
                    let qx = u32::from(x > 32);
                    let qy = u32::from(y > 32);
                    l1[(z * 66 + y) * 66 + x] = quadrant_val(c, qx, qy);
                }
            }
        }
        writer
            .write_brick_u16(
                BrickKey {
                    t: 0,
                    c,
                    lod: 1,
                    bx: 0,
                    by: 0,
                    bz: 0,
                },
                &l1,
            )
            .unwrap();
    }

    writer.finish(&[hist0, hist1], true).unwrap();
    dest
}

fn quadrant_val(c: u32, qx: u32, qy: u32) -> u16 {
    if c == 0 {
        match (qx, qy) {
            (0, 0) => 6000,
            (1, 0) => 45000,
            (0, 1) => 22000,
            _ => 52000,
        }
    } else {
        match (qx, qy) {
            (0, 0) => 40000,
            (1, 0) => 4000,
            (0, 1) => 30000,
            _ => 12000,
        }
    }
}

pub fn build_4d_series_pkg(dir: &Path, timepoints: u32) -> PathBuf {
    let dest = dir.join(format!("series_4d_{timepoints}.m4d"));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Series4D".to_string(),
        dataset_description: "4D playback test".to_string(),
        dimensions_xyz: [64, 64, 32],
        timepoint_count: timepoints,
        voxel_spacing_micrometers: Some([0.5, 0.5, 0.5]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: Some(0.25),
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 32],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "GFP".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [10.0, 250.0],
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut hist = vec![0u64; 256];
    for t in 0..timepoints {
        let base_val = (40 + t * 40).min(240) as u8;
        let mut payload = vec![0u8; BRICK_PAYLOAD_VOXELS];
        for z in 1..33 {
            for y in 1..65 {
                for x in 1..65 {
                    payload[(z * 66 + y) * 66 + x] = base_val;
                }
            }
        }
        hist[usize::from(base_val)] += 64 * 64 * 32;
        writer
            .write_brick_u8(
                BrickKey {
                    t,
                    c: 0,
                    lod: 0,
                    bx: 0,
                    by: 0,
                    bz: 0,
                },
                &payload,
            )
            .unwrap();
    }
    writer.finish(&[hist], true).unwrap();
    dest
}

pub fn build_4d_2lod_multibrick_pkg(dir: &Path) -> PathBuf {
    let dest = dir.join("atomic_4d_2lod.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Atomic4D2Lod".to_string(),
        dataset_description: "4T 2ch 2LOD 64-brick".to_string(),
        dimensions_xyz: [256, 256, 128],
        timepoint_count: 4,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: Some(0.1),
        glass_reference: None,
        intensity_type: IntensityType::U8,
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
                label: "Ch0".to_string(),
                source_type: "u8".to_string(),
                package_range: [0, 255],
                source_range: [0.0, 255.0],
                valid_observed_range: [0.0, 255.0],
            },
            ChannelInfo {
                label: "Ch1".to_string(),
                source_type: "u8".to_string(),
                package_range: [0, 255],
                source_range: [0.0, 255.0],
                valid_observed_range: [0.0, 255.0],
            },
        ],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let bases = [25u8, 80u8, 145u8, 220u8];
    let mut hists = vec![vec![0u64; 256]; 2];
    for (t, &base) in bases.iter().enumerate() {
        let mut brick = vec![base; BRICK_PAYLOAD_VOXELS];
        brick[0] = base.saturating_sub(10);
        brick[BRICK_PAYLOAD_VOXELS - 1] = base.saturating_add(10);
        for c in 0..2u32 {
            for bz in 0..2 {
                for by in 0..4 {
                    for bx in 0..4 {
                        writer
                            .write_brick_u8(
                                BrickKey {
                                    t: t as u32,
                                    c,
                                    lod: 0,
                                    bx,
                                    by,
                                    bz,
                                },
                                &brick,
                            )
                            .unwrap();
                    }
                }
            }
            for by in 0..2 {
                for bx in 0..2 {
                    writer
                        .write_brick_u8(
                            BrickKey {
                                t: t as u32,
                                c,
                                lod: 1,
                                bx,
                                by,
                                bz: 0,
                            },
                            &brick,
                        )
                        .unwrap();
                }
            }
            hists[c as usize][usize::from(base)] += 256 * 256 * 128;
        }
    }
    writer.finish(&hists, true).unwrap();
    dest
}

pub fn build_float_range_pkg(
    dir: &Path,
    name: &str,
    src_range: [f64; 2],
    obs_range: [f64; 2],
) -> PathBuf {
    let dest = dir.join(format!("{name}.m4d"));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: name.to_string(),
        dataset_description: "Float range test".to_string(),
        dimensions_xyz: [64, 64, 32],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.2, 0.2, 0.4]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 32],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "F32".to_string(),
            source_type: "f32".to_string(),
            package_range: [0, 65535],
            source_range: src_range,
            valid_observed_range: obs_range,
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let ch = manifest.channels[0].clone();
    let p_lo = ch.source_to_package(obs_range[0]).round() as u16;
    let p_hi = ch.source_to_package(obs_range[1]).round() as u16;
    let p_mid = ((u32::from(p_lo) + u32::from(p_hi)) / 2) as u16;
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut payload = vec![0u16; BRICK_PAYLOAD_VOXELS];
    let mut hist = vec![0u64; 65536];
    for z in 1..33 {
        for y in 1..65 {
            for x in 1..65 {
                let v = if x < 22 {
                    p_lo
                } else if x < 44 {
                    p_mid
                } else {
                    p_hi
                };
                payload[(z * 66 + y) * 66 + x] = v;
                hist[usize::from(v)] += 1;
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
            &payload,
        )
        .unwrap();
    writer.finish(&[hist], true).unwrap();
    dest
}

pub fn build_sphere_pkg(
    dir: &Path,
    name: &str,
    center: DVec3,
    radius: f64,
    peak_u16: u16,
    smooth_falloff: bool,
) -> (PathBuf, Vec<u16>) {
    let dest = dir.join(format!("{name}.m4d"));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: name.to_string(),
        dataset_description: "Analytical sphere test".to_string(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Sphere".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [0.0, 65535.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut data = vec![0u16; BRICK_PAYLOAD_VOXELS];
    for lz in 0..66usize {
        for ly in 0..66usize {
            for lx in 0..66usize {
                let p = DVec3::new(lx as f64 - 0.5, ly as f64 - 0.5, lz as f64 - 0.5);
                let d = (p - center).length();
                let val = if smooth_falloff {
                    ((1.0 - (d / (radius * 1.4))).clamp(0.0, 1.0) * f64::from(peak_u16)) as u16
                } else if d <= radius {
                    peak_u16
                } else {
                    0
                };
                data[(lz * 66 + ly) * 66 + lx] = val;
            }
        }
    }
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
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
            &data,
        )
        .unwrap();
    let hist = vec![1u64; IntensityType::U16.histogram_bins()];
    let path = writer.finish(&[hist], true).unwrap();
    (path, data)
}

pub fn build_vr_2t_pkg(dir: &Path) -> PathBuf {
    let dest = dir.join("vr_2t.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "VrTest2T".to_string(),
        dataset_description: "2T VR authoring & streaming test".to_string(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 2,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 4095],
            source_range: [0.0, 4095.0],
            valid_observed_range: [0.0, 4095.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut t0 = vec![20u16; BRICK_PAYLOAD_VOXELS];
    let mut t1 = vec![20u16; BRICK_PAYLOAD_VOXELS];
    for lz in 18..48usize {
        for ly in 18..48usize {
            for lx in 18..48usize {
                let idx = (lz * 66 + ly) * 66 + lx;
                t0[idx] = 2400;
                t1[idx] = 1800;
            }
        }
    }
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    for (t, brick) in [(0u32, &t0), (1u32, &t1)] {
        writer
            .write_brick_u16(
                BrickKey {
                    t,
                    c: 0,
                    lod: 0,
                    bx: 0,
                    by: 0,
                    bz: 0,
                },
                brick,
            )
            .unwrap();
    }
    let hist = vec![1u64; IntensityType::U16.histogram_bins()];
    writer.finish(&[hist], true).unwrap()
}

pub fn build_brick_seam_ramp_pkg(dir: &Path) -> PathBuf {
    let dest = dir.join("brick_seam_ramp.m4d");
    let dims = [128u32, 64, 64];
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "BrickSeamRamp".to_string(),
        dataset_description: "Linear X-ramp across x=63/64 brick seam".to_string(),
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
            label: "Ramp".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [0.0, 65535.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let ramp_u16 = |x: i32| -> u16 {
        let cx = x.clamp(0, 127) as u32;
        ((cx * 65535) / 127) as u16
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    for bx in 0..2u32 {
        let mut payload = vec![0u16; BRICK_PAYLOAD_VOXELS];
        let x_base = (bx * 64) as i32;
        for lz in 0..66usize {
            for ly in 0..66usize {
                for lx in 0..66usize {
                    let gx = x_base + lx as i32 - 1;
                    payload[(lz * 66 + ly) * 66 + lx] = ramp_u16(gx);
                }
            }
        }
        writer
            .write_brick_u16(
                BrickKey {
                    t: 0,
                    c: 0,
                    lod: 0,
                    bx,
                    by: 0,
                    bz: 0,
                },
                &payload,
            )
            .unwrap();
    }
    let hist = vec![1u64; IntensityType::U16.histogram_bins()];
    writer.finish(&[hist], true).unwrap()
}
