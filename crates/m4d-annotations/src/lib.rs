mod brush;
mod error;
mod export_tiff;
mod fill;
mod fill_erase;
mod fill_seed;
mod label_chunks;
mod label_io;
mod labels;
mod morphology;
mod morphology_edt;
mod roi_measure;
mod roi_measure_oblique;
mod roi_measure_rotated;
mod roi_profile;
mod roi_shape;
mod roi_stats;
mod rois;
mod rois_fiji;
mod rois_fiji_io;
mod rois_fiji_poly;
mod rois_io;
mod rois_undo;
mod seg_measure;
mod seg_to_tracks;
mod session;
mod sqlite_util;
mod tracks;
mod tracks_csv;
mod tracks_io;
mod tracks_undo;
mod undo;

pub use brush::{BrushParams, BrushShape, apply_brush_stroke, stamp_brush_into_chunks};
pub use error::AnnotationError;
pub use export_tiff::{TiffExportLayout, export_labels_tiff_16bit, export_labels_tiff_range};
pub use fill::{
    ConnectedFillParams, ConnectedRegion, FillCriterion, FillLabelBarrier, FillResult, FillScope,
    find_connected_region,
};
pub use fill_erase::{apply_connected_region, connected_fill, erase_connected_component};
pub use labels::{
    LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey, LabelInfo, MAX_LABEL_ID,
    SegmentationChannel, SegmentationStore, deterministic_label_color,
};
pub use morphology::{
    MorphOp, MorphologyApplyResult, MorphologyDelta, MorphologyParams, MorphologySnapshot,
    apply_morphology, apply_morphology_result, compute_morphology, expand_or_shrink_label,
};
pub use roi_measure::measure_discrete_roi;
pub use roi_profile::{
    LineProfileSeries, LineSampleMode, ProfileBrickCache, compute_continuous_stats,
    compute_continuous_stats_f32, line_disk_offsets, line_voxel_basis, sample_line_profile,
};
pub use roi_shape::{
    ALIGNED_AXIS_DOT_MIN, MAX_LINE_THICKNESS_VOXELS, MIN_LINE_THICKNESS_VOXELS, RoiShape,
    canonical_quat, effective_spacing_along, intersect_obb_with_plane_world,
    intersect_oriented_ellipsoid_with_plane_world, is_local_axis_singleton,
};
pub use roi_stats::{
    DiscreteAccumulator, IntensityStats, RoiMeasurement, ShapeMetrics, compute_roi_shape_metrics,
    sphericity,
};
pub use rois::{ActiveRoi, RoiImportSpec, RoiRecord, RoiStore};
pub use rois_fiji::{
    FijiDatasetContext, FijiExportResult, FijiImportItem, FijiImportResult, decode_fiji_roi,
    encode_fiji_roi_xy, export_fiji_path, import_fiji_path, sanitize_entry_stem,
};
pub use rois_io::{export_table_csv, format_table_tsv, write_table_tsv};
pub use seg_measure::{SegLabelMeasurement, measure_seg_labels_readonly};
pub use seg_to_tracks::{SegToTracksResult, convert_segmentation_to_tracks};
pub use session::{
    AnnotationSessionDir, RecoverableSession, SessionMetadata, remove_orphan_sessions_for_package,
};
pub use tracks::{TrackChannel, TrackPoint, TrackRecord, TracksStore};
pub use tracks_csv::{export_tracks_csv, import_tracks_csv};
pub use undo::{
    ChunkDelta, DEFAULT_MAX_UNDO_BYTES, DEFAULT_MAX_UNDO_STEPS, SegUndoHistory, SegUndoStep,
    UndoClock,
};
