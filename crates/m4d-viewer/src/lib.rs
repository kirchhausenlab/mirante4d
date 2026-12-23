mod annotations;
mod annotations_channels;
mod annotations_edit;
mod annotations_gpu;
mod annotations_jobs;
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
mod seg_stroke;
mod session;
mod session_lifecycle;
mod session_render;
mod state;
mod stereo_session;
mod track_geom;

pub use annotations::{AnnotationBridge, ParkedAnnotations, SegJobStatus, SegTool, TrackTool};
pub use annotations_edit::FillSeedRequest;
pub use camera_state::{OrbitCameraState, SliceGroupState, orientation_from_angles};
pub use commands::{CommandEffects, ViewerCommand, apply_command};
pub use compile::{
    FrameBrickPlan, FramePlanOptions, PanelViewports, PlanBrickCache, collect_slice_bricks,
    compile_frame_plan, compile_frame_plan_cached,
};
pub use compile_lod::{
    SliceLodOptions, VolumeLodOptions, choose_coarse_base_lod, choose_slice_lod, choose_volume_lod,
    compute_ideal_2d_lod,
};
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
pub use session::{FrameReport, ViewerSession};
pub use session_lifecycle::ParkedSession;
pub use state::{
    AxisSnap, BackgroundPreset, ChannelSelection, DEFAULT_CHANNEL_COLORS, FocusRoiState,
    INTERACTIVE_RES_SCALE, LayoutMode, MeasurementState, MemoryBudgets, PanelKind, ViewerState,
};
pub use stereo_session::{
    StereoFramePlanOptions, StereoResidencyInput, StereoResidencyReport, compile_stereo_frame_plan,
    compile_stereo_frame_plan_cached,
};
pub use track_geom::{TrackOverlay2D, project_world_to_slice};
