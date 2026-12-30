mod codec;
mod error;
mod geometry;
mod index;
mod manifest;
pub mod os;
mod package;
mod package_writer;
pub mod telemetry;
mod temp_package;

pub use codec::{
    EncodedBrickKind, EncodedBrickPayload, decode_boundary_brick_bytes, decode_brick_bytes,
    encode_brick_u8, encode_brick_u16, encode_masked_brick_u8, encode_masked_brick_u16,
};
pub use error::FormatError;
pub use geometry::{
    BrickKey, brick_physical_bounds, dataset_physical_center, dataset_physical_extent,
    physical_to_voxel, voxel_to_physical,
};
pub use index::{BrickRecord, IndexReader, LevelSection};
pub use manifest::{
    BRICK_CORE_DIM, BRICK_CORE_VOXELS, BRICK_HALO, BRICK_MASK_BYTES, BRICK_MASK_WORDS,
    BRICK_PAYLOAD_DIM, BRICK_PAYLOAD_VOXELS, ChannelInfo, FORMAT_VERSION, GlassReference,
    IntensityType, LevelInfo, Manifest, PackagedSegmentationInfo, PhysicalUnit, ReferenceAxis,
    auto_contrast_window, compute_anisotropy_aware_levels, validate_packaged_segmentation_path,
};
pub use package::{BrickData, DecodedBrickRaw, PackageReader};
pub use package_writer::PackageWriter;
pub use temp_package::{
    CopyOutcome, CopyProgress, RenameOutcome, TempPackageGuard, copy_package_dir_atomic,
    sanitize_package_file_name, sweep_stale_temp_packages, try_rename_package_dir,
    validate_package_file_name,
};
