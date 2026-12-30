use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PackagedSegmentationInfo, PhysicalUnit,
};
use m4d_viewer::{MemoryBudgets, ViewerSession};
use std::fs;
use std::path::Path;
use tempfile::tempdir;
use uuid::Uuid;

fn build_pkg_with_seg(pkg_dir: &Path, seg_rel: &str) {
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "PackagedSeg".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.5, 0.5, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "C0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        packaged_segmentations: vec![PackagedSegmentationInfo {
            label: "PkgSeg".to_string(),
            relative_path: seg_rel.to_string(),
        }],
        shard_count: 1,
    };
    let mut writer = PackageWriter::create(pkg_dir, manifest).unwrap();
    writer
        .write_brick_u8(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &vec![10u8; BRICK_PAYLOAD_VOXELS],
        )
        .unwrap();
    let hist = vec![0u64; IntensityType::U8.histogram_bins()];
    writer.finish(std::slice::from_ref(&hist), true).unwrap();
}

#[test]
fn packaged_segmentation_rejects_symlink_escape_and_surfaces_corrupt_error() {
    let dir = tempdir().unwrap();

    #[cfg(unix)]
    {
        use m4d_annotations::SegmentationStore;
        let outside_db = dir.path().join("outside.sqlite");
        let mut outside = SegmentationStore::open(
            &outside_db,
            [64, 64, 64],
            vec![LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [1, 1, 1],
            }],
        )
        .unwrap();
        outside.create_channel("Secret").unwrap();
        outside.finalize_for_distribution().unwrap();

        let escape_pkg = dir.path().join("escape.m4d");
        build_pkg_with_seg(&escape_pkg, "labels/seg_0.sqlite");
        fs::create_dir_all(escape_pkg.join("labels")).unwrap();
        std::os::unix::fs::symlink(&outside_db, escape_pkg.join("labels/seg_0.sqlite")).unwrap();

        let mut session = ViewerSession::open(&escape_pkg, MemoryBudgets::auto_detect()).unwrap();
        let err = session
            .annotations()
            .init_error()
            .expect("symlink escape must surface init_error");
        assert!(err.contains("escapes"), "unexpected error: {err}");
        let seg = session.annotations().seg().unwrap();
        assert!(seg.list_channels().unwrap().is_empty());
        session.close_clean();
    }

    let corrupt_pkg = dir.path().join("corrupt.m4d");
    build_pkg_with_seg(&corrupt_pkg, "labels/seg_0.sqlite");
    fs::create_dir_all(corrupt_pkg.join("labels")).unwrap();
    fs::write(corrupt_pkg.join("labels/seg_0.sqlite"), b"not a sqlite db").unwrap();

    let mut session = ViewerSession::open(&corrupt_pkg, MemoryBudgets::auto_detect()).unwrap();
    let err = session
        .annotations()
        .init_error()
        .expect("corrupt packaged seg must surface init_error");
    assert!(err.contains("PkgSeg"), "unexpected error: {err}");
    session.close_clean();
}
