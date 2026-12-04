mod background;
mod calibration;
mod error;
mod hierarchy;
mod mrc_source;
mod pipeline;
mod source;
mod tiff_source;

pub use background::{
    BackgroundReplacementConfig, ResolvedSeed, SparseBackgroundMask, resolve_background_seeds,
};
pub use calibration::ChannelCalibration;
pub use error::PackagingError;
pub use mrc_source::{MrcHeader, MrcMode, MrcSource, f16_bits_to_f32};
pub use pipeline::{
    ChannelSourceConfig, ChannelSourceKind, PackagingConfig, PackagingOutput, PackagingPhase,
    PackagingProgress, PackagingWarning, run_packaging,
};
pub use source::{InspectedChannel, SourceDataset, SourceFormat, SourceInspection, inspect_source};
pub use tiff_source::{TiffMetadata, TiffSampleType, TiffSource};
