mod annotations;
mod annotations_channels;
mod annotations_edit;
mod annotations_gpu;
mod annotations_jobs;
mod annotations_park;
mod annotations_rois;
mod brick_cache;
mod camera_state;
mod commands;
mod commands_params;
mod compile;
mod compile_lod;
mod focus;
mod playback;
mod residency;
mod residency_gpu;
mod residency_present;
mod roi_geom;
mod roi_geom_edit;
mod roi_geom_transform;
mod roi_jobs;
mod roi_results;
mod roi_slice_geom;
mod seg_stroke;
mod session;
mod session_lifecycle;
mod session_render;
mod session_roi;
mod state;
mod stereo_session;
mod track_geom;

pub use annotations::{AnnotationBridge, SegJobStatus};
pub use annotations_edit::FillSeedRequest;
pub use annotations_park::ParkedAnnotations;
pub use camera_state::{OrbitCameraState, SliceGroupState, orientation_from_angles};
pub use commands::{CommandEffects, ViewerCommand, apply_command};
pub use compile::{
    FrameBrickPlan, FramePlanOptions, PanelViewports, PlanBrickCache, collect_slice_bricks,
    compile_frame_plan, compile_frame_plan_cached,
};
pub use compile_lod::compute_ideal_2d_lod;
pub use focus::{
    FocusRoiEstimate, default_focus_half_extent_norm, estimate_focus_roi,
    level_brick_range_for_bounds,
};
pub use playback::{
    ParkedPlayback, PlaybackController, PlaybackDirection, PlaybackPhase, PlaybackPreference,
};
pub use residency::{
    PublishedPresentation, ResidencyManager, ResidencyPublishReport, ResidencyStats, StageOptions,
};
pub use roi_geom::{
    DEFAULT_ACTIVE_ROI_COLOR, build_roi_overlay_lines_3d, closest_param_on_ray_to_axis,
    intersect_ray_with_plane, is_roi_visible_at_t, line_radial_dir_3d, line_thickness_arrow_m,
    line_thickness_arrow_px, point_to_segment_dist_2d, point_to_segment_dist_3d,
    push_shape_lines_3d, roi_intersects_slice_plane, roi_to_focus_bounds,
    slice_axis_aligned_normal, slice_voxel_index,
};
pub use roi_geom_edit::{
    RoiDrawKind, RoiPlaneBasis, build_roi_shape_from_points, clamp_roi_translation,
    clamp_roi_translation_in_plane, drag_roi_box_corner, enforce_obb_face_drag,
    is_aabb_inside_extent, ray_slab_interval, rotate_roi_around_axis, snap_center_to_extent,
    snap_flat_coord,
};
pub use roi_jobs::{LiveProfileRequest, MeasureJobKind, RoiJobPool};
pub use roi_results::{
    MeasureConfig, MeasureResultsTable, MeasureRow, MeasureSourceRef, PlotChannelSeries, PlotData,
    PlotMetric,
};
pub use roi_slice_geom::{SliceRoiPolyline, intersect_roi_with_plane};
pub use session::{FrameReport, ViewerSession};
pub use session_lifecycle::{ParkedSession, RelocateError};
pub use state::{
    ActiveTool, AxisSnap, BackgroundPreset, ChannelSelection, DEFAULT_CHANNEL_COLORS,
    FocusRoiState, INTERACTIVE_RES_SCALE, LayoutMode, MemoryBudgets, PanelKind, ReferenceMode,
    RoiToolKind, SegToolKind, TrackToolKind, ViewerState,
};
pub use stereo_session::{
    StereoFramePlanOptions, StereoResidencyInput, StereoResidencyReport, compile_stereo_frame_plan,
    compile_stereo_frame_plan_cached,
};
pub use track_geom::{TrackOverlay2D, project_world_to_slice};
