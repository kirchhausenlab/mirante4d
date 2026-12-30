use crate::background::BackgroundMaskConfig;
use m4d_format::{GlassReference, IntensityType, Manifest, PhysicalUnit, os::system_memory};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelSourceKind {
    Intensity,
    Segmentation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelSourceConfig {
    pub source_paths: Vec<PathBuf>,
    pub label: String,
    pub kind: ChannelSourceKind,
    pub repeat_across_time: bool,
    pub background: BackgroundMaskConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackagingWarning {
    DiscardedLabels { channel: String, voxels: u64 },
    PoorQuantization { channel: String },
    NonfiniteReplacements { channel: String, count: u64 },
}

impl std::fmt::Display for PackagingWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DiscardedLabels { channel, voxels } => write!(
                f,
                "{channel}: Discarded {voxels} voxels beyond the 65,535-label limit"
            ),
            Self::PoorQuantization { channel } => write!(
                f,
                "{channel}: Quantization step exceeds one source-intensity unit"
            ),
            Self::NonfiniteReplacements { channel, count } => {
                write!(f, "{channel}: Replaced {count} nonfinite source values")
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackagingConfig {
    pub source_path: PathBuf,
    pub channels: Vec<ChannelSourceConfig>,
    pub destination_path: PathBuf,
    pub dataset_name: String,
    pub dataset_description: String,
    pub target_intensity: IntensityType,
    pub voxel_spacing_micrometers: Option<[f64; 3]>,
    pub preferred_physical_unit: Option<PhysicalUnit>,
    pub time_step_seconds: Option<f64>,
    pub glass_reference: Option<GlassReference>,
    pub channel_labels: Vec<String>,
    pub background: BackgroundMaskConfig,
    pub overwrite: bool,
    pub zstd_level: i32,
    pub ram_budget_bytes: u64,
    pub force_mode_b: bool,
}

impl PackagingConfig {
    pub fn default_for(source_path: PathBuf, destination_path: PathBuf) -> Self {
        let name = source_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Dataset".to_string());
        let avail = system_memory().available_bytes;
        Self {
            source_path,
            channels: Vec::new(),
            destination_path,
            dataset_name: name,
            dataset_description: String::new(),
            target_intensity: IntensityType::U16,
            voxel_spacing_micrometers: None,
            preferred_physical_unit: None,
            time_step_seconds: None,
            glass_reference: None,
            channel_labels: Vec::new(),
            background: BackgroundMaskConfig::default(),
            overwrite: false,
            zstd_level: 3,
            ram_budget_bytes: (avail / 2).clamp(256 * 1024 * 1024, 16 * 1024 * 1024 * 1024),
            force_mode_b: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackagingPhase {
    Inspecting,
    Calibrating,
    Building,
    Finalizing,
    Done,
}

#[derive(Debug, Clone)]
pub struct PackagingProgress {
    pub phase: PackagingPhase,
    pub fraction: f32,
    pub completed: u64,
    pub total: u64,
    pub elapsed_secs: f64,
    pub eta_secs: Option<f64>,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct PackagingOutput {
    pub destination_path: PathBuf,
    pub manifest: Manifest,
    pub used_mode_b: bool,
    pub warnings: Vec<PackagingWarning>,
}
