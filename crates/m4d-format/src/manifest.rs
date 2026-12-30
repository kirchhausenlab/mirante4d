use crate::error::FormatError;
use crate::index::BRICK_RECORD_BYTES;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
use uuid::Uuid;

pub const FORMAT_VERSION: u32 = 1;
pub const BRICK_CORE_DIM: u32 = 64;
pub const BRICK_HALO: u32 = 1;
pub const BRICK_PAYLOAD_DIM: u32 = BRICK_CORE_DIM + 2 * BRICK_HALO;
pub const BRICK_PAYLOAD_VOXELS: usize =
    (BRICK_PAYLOAD_DIM as usize) * (BRICK_PAYLOAD_DIM as usize) * (BRICK_PAYLOAD_DIM as usize);
pub const BRICK_CORE_VOXELS: usize =
    (BRICK_CORE_DIM as usize) * (BRICK_CORE_DIM as usize) * (BRICK_CORE_DIM as usize);
pub const BRICK_MASK_WORDS: usize = BRICK_CORE_VOXELS / 32;
pub const BRICK_MASK_BYTES: usize = BRICK_MASK_WORDS * 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntensityType {
    U8,
    U16,
}

impl IntensityType {
    pub fn bytes_per_voxel(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
        }
    }

    pub fn max_value(self) -> u16 {
        match self {
            Self::U8 => u8::MAX as u16,
            Self::U16 => u16::MAX,
        }
    }

    pub fn histogram_bins(self) -> usize {
        usize::from(self.max_value()) + 1
    }

    pub fn payload_bytes(self) -> usize {
        BRICK_PAYLOAD_VOXELS * self.bytes_per_voxel()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhysicalUnit {
    #[serde(rename = "Å")]
    Angstrom,
    #[serde(rename = "nm")]
    Nanometer,
    #[serde(rename = "µm")]
    Micrometer,
    #[serde(rename = "mm")]
    Millimeter,
    #[serde(rename = "cm")]
    Centimeter,
}

impl PhysicalUnit {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Angstrom => "Å",
            Self::Nanometer => "nm",
            Self::Micrometer => "µm",
            Self::Millimeter => "mm",
            Self::Centimeter => "cm",
        }
    }

    pub fn micrometers_per_unit(self) -> f64 {
        match self {
            Self::Angstrom => 1e-4,
            Self::Nanometer => 1e-3,
            Self::Micrometer => 1.0,
            Self::Millimeter => 1e3,
            Self::Centimeter => 1e4,
        }
    }

    pub fn from_micrometers(self, micrometers: f64) -> f64 {
        micrometers / self.micrometers_per_unit()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelInfo {
    pub dimensions_xyz: [u32; 3],
    pub scale_xyz: [u32; 3],
}

impl LevelInfo {
    pub fn brick_grid_xyz(&self) -> [u32; 3] {
        [
            self.dimensions_xyz[0].div_ceil(BRICK_CORE_DIM),
            self.dimensions_xyz[1].div_ceil(BRICK_CORE_DIM),
            self.dimensions_xyz[2].div_ceil(BRICK_CORE_DIM),
        ]
    }

    pub fn checked_brick_count(&self) -> Option<u64> {
        let g = self.brick_grid_xyz();
        u64::from(g[0])
            .checked_mul(u64::from(g[1]))
            .and_then(|v| v.checked_mul(u64::from(g[2])))
    }

    pub fn brick_count(&self) -> u64 {
        let g = self.brick_grid_xyz();
        u64::from(g[0])
            .saturating_mul(u64::from(g[1]))
            .saturating_mul(u64::from(g[2]))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub label: String,
    pub source_type: String,
    pub package_range: [u16; 2],
    pub source_range: [f64; 2],
    pub valid_observed_range: [f64; 2],
}

impl ChannelInfo {
    pub fn package_to_source(&self, package_value: f64) -> f64 {
        let p0 = f64::from(self.package_range[0]);
        let p1 = f64::from(self.package_range[1]);
        let s0 = self.source_range[0];
        let s1 = self.source_range[1];
        if (p1 - p0).abs() <= f64::EPSILON {
            return s0;
        }
        let t = (package_value - p0) / (p1 - p0);
        s0 + t * (s1 - s0)
    }

    pub fn source_to_package(&self, source_value: f64) -> f64 {
        let p0 = f64::from(self.package_range[0]);
        let p1 = f64::from(self.package_range[1]);
        let s0 = self.source_range[0];
        let s1 = self.source_range[1];
        if (s1 - s0).abs() <= f64::EPSILON {
            return p0;
        }
        let t = (source_value - s0) / (s1 - s0);
        (p0 + t * (p1 - p0)).clamp(p0.min(p1), p0.max(p1))
    }

    pub fn observed_source_range(&self, hist: &[u64]) -> [f64; 2] {
        let [a, b] = self.valid_observed_range;
        if a.is_finite()
            && b.is_finite()
            && b > a
            && self.source_to_package(b) > self.source_to_package(a)
        {
            return [a, b];
        }
        if let (Some(first), Some(last)) = (
            hist.iter().position(|&c| c > 0),
            hist.iter().rposition(|&c| c > 0),
        ) && last > first
        {
            let sa = self.package_to_source(first as f64);
            let sb = self.package_to_source(last as f64);
            if sa.is_finite() && sb.is_finite() && sb > sa {
                return [sa, sb];
            }
        }
        let [s0, s1] = self.source_range;
        if s0.is_finite() && s1.is_finite() && s1 > s0 {
            [s0, s1]
        } else {
            let p0 = f64::from(self.package_range[0]);
            [p0, f64::from(self.package_range[1]).max(p0 + 1.0)]
        }
    }

    pub fn observed_package_range(&self, hist: &[u64]) -> [f64; 2] {
        let [sa, sb] = self.observed_source_range(hist);
        let pa = self.source_to_package(sa);
        let pb = self.source_to_package(sb);
        if pa.is_finite() && pb.is_finite() && pb > pa {
            [pa, pb]
        } else {
            let p0 = f64::from(self.package_range[0]);
            [p0, f64::from(self.package_range[1]).max(p0 + 1.0)]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagedSegmentationInfo {
    pub label: String,
    pub relative_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReferenceAxis {
    X,
    Y,
    Z,
}

impl ReferenceAxis {
    pub const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];

    pub fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GlassReference {
    pub axis: ReferenceAxis,
    pub angle_deg: f64,
    #[serde(default)]
    pub flip_z: bool,
}

impl GlassReference {
    pub fn is_valid(self) -> bool {
        self.angle_deg.is_finite() && (-90.0..=90.0).contains(&self.angle_deg)
    }

    pub fn normalized(self) -> Self {
        let angle_deg = if self.angle_deg.is_finite() {
            let clamped = self.angle_deg.clamp(-90.0, 90.0);
            if clamped == 0.0 { 0.0 } else { clamped }
        } else {
            self.angle_deg
        };
        Self {
            axis: self.axis,
            angle_deg,
            flip_z: self.flip_z,
        }
    }

    pub fn to_rotation_quat(self) -> glam::DQuat {
        let rad = self.angle_deg.to_radians();
        let tilt = match self.axis {
            ReferenceAxis::X => glam::DQuat::from_rotation_x(rad),
            ReferenceAxis::Y => glam::DQuat::from_rotation_y(rad),
            ReferenceAxis::Z => glam::DQuat::from_rotation_z(rad),
        };
        if self.flip_z {
            (tilt * glam::DQuat::from_rotation_y(std::f64::consts::PI)).normalize()
        } else {
            tilt.normalize()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format_version: u32,
    pub package_identifier: Uuid,
    pub dataset_name: String,
    pub dataset_description: String,
    pub dimensions_xyz: [u32; 3],
    pub timepoint_count: u32,
    pub voxel_spacing_micrometers: Option<[f64; 3]>,
    pub preferred_physical_unit: Option<PhysicalUnit>,
    pub time_step_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glass_reference: Option<GlassReference>,
    pub intensity_type: IntensityType,
    pub brick_core_dim: u32,
    pub brick_halo: u32,
    pub levels: Vec<LevelInfo>,
    pub channels: Vec<ChannelInfo>,
    #[serde(default)]
    pub packaged_segmentations: Vec<PackagedSegmentationInfo>,
    pub shard_count: u32,
}

pub fn validate_packaged_segmentation_path(relative_path: &str) -> Result<(), FormatError> {
    if relative_path.is_empty()
        || relative_path.contains('\0')
        || relative_path.contains('\\')
        || relative_path.starts_with('/')
        || relative_path.ends_with('/')
        || relative_path.contains("//")
    {
        return Err(FormatError::InvalidManifest(format!(
            "invalid packaged segmentation path '{relative_path}'"
        )));
    }
    let parts: Vec<&str> = relative_path.split('/').collect();
    if parts.len() < 2 || parts[0] != "labels" {
        return Err(FormatError::InvalidManifest(format!(
            "packaged segmentation path must reside under labels/ '{relative_path}'"
        )));
    }
    for seg in &parts {
        if seg.is_empty() || *seg == "." || *seg == ".." {
            return Err(FormatError::InvalidManifest(format!(
                "packaged segmentation path contains invalid segment '{relative_path}'"
            )));
        }
        if seg.contains(':') {
            return Err(FormatError::InvalidManifest(format!(
                "packaged segmentation path must not contain drive prefix '{relative_path}'"
            )));
        }
    }
    for comp in Path::new(relative_path).components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(FormatError::InvalidManifest(format!(
                "packaged segmentation path escapes package root '{relative_path}'"
            )));
        }
    }
    Ok(())
}

impl Manifest {
    pub fn validate(&self) -> Result<(), FormatError> {
        if self.format_version != FORMAT_VERSION {
            return Err(FormatError::InvalidManifest(format!(
                "unsupported format_version {} (expected {FORMAT_VERSION})",
                self.format_version
            )));
        }
        if self.dataset_name.trim().is_empty() {
            return Err(FormatError::InvalidManifest(
                "dataset_name must not be empty".to_string(),
            ));
        }
        if self.dimensions_xyz.contains(&0) {
            return Err(FormatError::InvalidManifest(
                "dimensions_xyz must be positive".to_string(),
            ));
        }
        if self.timepoint_count == 0 {
            return Err(FormatError::InvalidManifest(
                "timepoint_count must be positive".to_string(),
            ));
        }
        if self.brick_core_dim != BRICK_CORE_DIM || self.brick_halo != BRICK_HALO {
            return Err(FormatError::InvalidManifest(format!(
                "unsupported brick geometry core={} halo={}",
                self.brick_core_dim, self.brick_halo
            )));
        }
        if let Some(spacing) = self.voxel_spacing_micrometers
            && spacing.iter().any(|&s| !s.is_finite() || s <= 0.0)
        {
            return Err(FormatError::InvalidManifest(
                "voxel_spacing_micrometers must be finite and positive".to_string(),
            ));
        }
        if let Some(dt) = self.time_step_seconds
            && (!dt.is_finite() || dt <= 0.0)
        {
            return Err(FormatError::InvalidManifest(
                "time_step_seconds must be finite and positive".to_string(),
            ));
        }
        if let Some(gr) = self.glass_reference
            && !gr.is_valid()
        {
            return Err(FormatError::InvalidManifest(
                "glass_reference angle_deg must be finite and within -90..=90".to_string(),
            ));
        }
        if self.levels.is_empty() {
            return Err(FormatError::InvalidManifest(
                "levels must not be empty".to_string(),
            ));
        }
        if self.levels[0].dimensions_xyz != self.dimensions_xyz
            || self.levels[0].scale_xyz != [1, 1, 1]
        {
            return Err(FormatError::InvalidManifest(
                "level 0 must match base dimensions with scale [1, 1, 1]".to_string(),
            ));
        }
        for (idx, level) in self.levels.iter().enumerate() {
            if level.dimensions_xyz.contains(&0) || level.scale_xyz.contains(&0) {
                return Err(FormatError::InvalidManifest(format!(
                    "level {idx} has zero dimension or scale"
                )));
            }
            let Some(brick_count) = level.checked_brick_count() else {
                return Err(FormatError::InvalidManifest(format!(
                    "level {idx} brick count overflows u64"
                )));
            };
            if brick_count.checked_mul(BRICK_RECORD_BYTES as u64).is_none() {
                return Err(FormatError::InvalidManifest(format!(
                    "level {idx} index byte size overflows u64"
                )));
            }
            if idx > 0 {
                let prev = &self.levels[idx - 1];
                for axis in 0..3 {
                    if level.scale_xyz[axis] < prev.scale_xyz[axis] {
                        return Err(FormatError::InvalidManifest(format!(
                            "level {idx} scale decreased on axis {axis}"
                        )));
                    }
                }
            }
        }
        if self.channels.is_empty() {
            return Err(FormatError::InvalidManifest(
                "channels must not be empty".to_string(),
            ));
        }
        if u32::try_from(self.channels.len()).is_err()
            || usize::try_from(self.timepoint_count)
                .ok()
                .and_then(|t| t.checked_mul(self.channels.len()))
                .and_then(|tc| tc.checked_mul(self.levels.len()))
                .is_none()
        {
            return Err(FormatError::InvalidManifest(
                "manifest section count overflows".to_string(),
            ));
        }
        for (idx, ch) in self.channels.iter().enumerate() {
            if ch.label.trim().is_empty() {
                return Err(FormatError::InvalidManifest(format!(
                    "channel {idx} label must not be empty"
                )));
            }
            if ch.package_range[0] > ch.package_range[1]
                || ch.package_range[1] > self.intensity_type.max_value()
            {
                return Err(FormatError::InvalidManifest(format!(
                    "channel {idx} has invalid package_range {:?}",
                    ch.package_range
                )));
            }
            if ch.source_range.iter().any(|v| !v.is_finite())
                || ch.valid_observed_range.iter().any(|v| !v.is_finite())
            {
                return Err(FormatError::InvalidManifest(format!(
                    "channel {idx} has non-finite range"
                )));
            }
            if ch.source_range[0] > ch.source_range[1]
                || ch.valid_observed_range[0] > ch.valid_observed_range[1]
            {
                return Err(FormatError::InvalidManifest(format!(
                    "channel {idx} has inverted range"
                )));
            }
        }
        for (idx, pseg) in self.packaged_segmentations.iter().enumerate() {
            if pseg.label.trim().is_empty() {
                return Err(FormatError::InvalidManifest(format!(
                    "packaged segmentation {idx} label must not be empty"
                )));
            }
            validate_packaged_segmentation_path(&pseg.relative_path)?;
        }
        Ok(())
    }

    pub fn effective_spacing_micrometers(&self) -> [f64; 3] {
        self.voxel_spacing_micrometers.unwrap_or([1.0, 1.0, 1.0])
    }

    pub fn level_spacing_micrometers(&self, lod: usize) -> [f64; 3] {
        let base = self.effective_spacing_micrometers();
        let scale = self.levels[lod].scale_xyz;
        [
            base[0] * f64::from(scale[0]),
            base[1] * f64::from(scale[1]),
            base[2] * f64::from(scale[2]),
        ]
    }
}

pub fn compute_anisotropy_aware_levels(
    dimensions_xyz: [u32; 3],
    voxel_spacing_micrometers: Option<[f64; 3]>,
) -> Vec<LevelInfo> {
    let mut levels = vec![LevelInfo {
        dimensions_xyz,
        scale_xyz: [1, 1, 1],
    }];
    let base_spacing = voxel_spacing_micrometers.unwrap_or([1.0, 1.0, 1.0]);
    let mut dims = dimensions_xyz;
    let mut scale = [1u32; 3];

    while dims.iter().any(|&d| d > BRICK_CORE_DIM) {
        let cur_spacing = [
            base_spacing[0] * f64::from(scale[0]),
            base_spacing[1] * f64::from(scale[1]),
            base_spacing[2] * f64::from(scale[2]),
        ];
        let max_spacing = cur_spacing[0].max(cur_spacing[1]).max(cur_spacing[2]);
        let mut factor = [1u32; 3];
        let mut any_halved = false;
        for axis in 0..3 {
            if dims[axis] > 1 && cur_spacing[axis] <= max_spacing * 0.500_001 {
                factor[axis] = 2;
                any_halved = true;
            }
        }
        if !any_halved {
            for axis in 0..3 {
                if dims[axis] > 1 {
                    factor[axis] = 2;
                }
            }
        }
        let next_dims = [
            dims[0].div_ceil(factor[0]),
            dims[1].div_ceil(factor[1]),
            dims[2].div_ceil(factor[2]),
        ];
        let next_scale = [
            scale[0].saturating_mul(factor[0]),
            scale[1].saturating_mul(factor[1]),
            scale[2].saturating_mul(factor[2]),
        ];
        if next_dims == dims {
            break;
        }
        dims = next_dims;
        scale = next_scale;
        levels.push(LevelInfo {
            dimensions_xyz: dims,
            scale_xyz: scale,
        });
    }
    levels
}

pub fn auto_contrast_window(histogram: &[u64], clip_fraction: f64) -> [f64; 2] {
    if histogram.is_empty() {
        return [0.0, 1.0];
    }
    let total = histogram.iter().copied().fold(0u64, u64::saturating_add);
    if total == 0 {
        return [0.0, (histogram.len() - 1) as f64];
    }
    let frac = if clip_fraction.is_finite() {
        clip_fraction.clamp(0.0, 0.49)
    } else {
        0.0
    };
    let low_target = ((total as f64) * frac).floor() as u64;
    let high_target = ((total as f64) * (1.0 - frac)).ceil() as u64;
    let mut acc = 0u64;
    let mut low = 0usize;
    let mut high = histogram.len() - 1;
    let mut found_low = false;
    for (bin, &count) in histogram.iter().enumerate() {
        acc = acc.saturating_add(count);
        if !found_low && acc > low_target {
            low = bin;
            found_low = true;
        }
        if acc >= high_target {
            high = bin;
            break;
        }
    }
    if high <= low {
        let max_bin = histogram.len() - 1;
        if low < max_bin {
            high = low + 1;
        } else {
            low = low.saturating_sub(1);
        }
    }
    [low as f64, high as f64]
}
