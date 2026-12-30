mod background;
mod background_dilate;
mod background_flood;
mod calibration;
mod error;
mod glass_detect;
mod glass_detect_line;
mod hierarchy;
mod hierarchy_coarse;
mod mrc_source;
mod pipeline;
mod pipeline_seg;
mod pipeline_types;
mod source;
mod tiff_band;
mod tiff_meta;
mod tiff_source;

pub use background::{
    BackgroundMaskConfig, BrickBackgroundMask, DetectedPaddingCandidate, MaskBrickKind,
    ResolvedSeed, detect_border_padding, resolve_background_seeds,
};
pub use calibration::ChannelCalibration;
pub use error::PackagingError;
pub use glass_detect::detect_glass_reference;
pub use mrc_source::{MrcHeader, MrcMode, MrcSource, f16_bits_to_f32};
pub use pipeline::{
    ChannelSourceConfig, ChannelSourceKind, PackagingConfig, PackagingOutput, PackagingPhase,
    PackagingProgress, PackagingWarning, run_packaging,
};
pub use source::{
    InspectedChannel, SourceDataset, SourceFormat, SourceInspection, inspect_source,
    inspect_sources, natural_path_cmp,
};
pub use tiff_source::{TiffMetadata, TiffSampleType, TiffSource};
