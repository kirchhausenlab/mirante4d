mod annotations;
mod annotations_edit;
mod annotations_gpu;
mod brick_cache;
mod camera_state;
mod commands;
mod compile;
mod playback;
mod residency;
mod residency_gpu;
mod seg_stroke;
mod session;
mod state;
mod stereo_session;
mod track_geom;

pub use annotations::{AnnotationBridge, SegTool, TrackTool};
pub use annotations_edit::FillSeedRequest;
pub use camera_state::{OrbitCameraState, SliceGroupState, orientation_from_angles};
pub use commands::{CommandEffects, ViewerCommand, apply_command};
pub use compile::{
    FrameBrickPlan, FramePlanOptions, PanelViewports, PlanBrickCache, SliceLodOptions,
    VolumeLodOptions, choose_coarse_base_lod, choose_slice_lod, choose_volume_lod,
    collect_slice_bricks, compile_frame_plan, compile_frame_plan_cached,
};
pub use playback::{PlaybackController, PlaybackDirection, PlaybackPhase, PlaybackPreference};
pub use residency::{
    PublishedPresentation, ResidencyManager, ResidencyPublishReport, ResidencyStats, StageOptions,
};
pub use session::{FrameReport, ViewerSession};
pub use state::{
    AxisSnap, BackgroundPreset, ChannelSelection, DEFAULT_CHANNEL_COLORS, INTERACTIVE_RES_SCALE,
    LayoutMode, MeasurementState, MemoryBudgets, PanelKind, ViewerState,
};
pub use stereo_session::{
    StereoFramePlanOptions, StereoResidencyInput, StereoResidencyReport, compile_stereo_frame_plan,
    compile_stereo_frame_plan_cached,
};
pub use track_geom::{TrackOverlay2D, project_world_to_slice};
