mod authoring_hardening;
mod morphology_hardening;
mod rois_and_measure;
mod segmentation;
mod session;
mod store_integrity;
mod tracks;
mod validation_hardening;

use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub fn create_test_m4d(dir: &Path) -> PathBuf {
    let dest = dir.join("ann_src.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "AnnSrc".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 2,
        voxel_spacing_micrometers: Some([0.5, 0.5, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![
            LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [32, 32, 64],
                scale_xyz: [2, 2, 1],
            },
        ],
        channels: vec![ChannelInfo {
            label: "Signal".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [0.0, 65535.0],
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let mut brick = vec![100u16; BRICK_PAYLOAD_VOXELS];
    for z in 10..20 {
        for y in 10..20 {
            for x in 10..20 {
                brick[((z + 1) * 66 + (y + 1)) * 66 + (x + 1)] = 2000;
            }
        }
    }
    for t in 0..2 {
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
                &brick,
            )
            .unwrap();
        writer
            .write_brick_u16(
                BrickKey {
                    t,
                    c: 0,
                    lod: 1,
                    bx: 0,
                    by: 0,
                    bz: 0,
                },
                &vec![100u16; BRICK_PAYLOAD_VOXELS],
            )
            .unwrap();
    }
    let mut hist = vec![0u64; 65536];
    hist[100] = 64 * 64 * 64 * 2 - 2000;
    hist[2000] = 2000;
    writer.finish(&[hist], true).unwrap();
    dest
}
