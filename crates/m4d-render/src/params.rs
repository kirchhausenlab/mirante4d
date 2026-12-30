use crate::camera::SlicePlane;
use crate::lut::Colormap;
use bytemuck::{Pod, Zeroable};
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

fn default_identity_quat() -> DQuat {
    DQuat::IDENTITY
}

pub const MAX_VOLUME_CHANNELS: usize = 16;

pub(crate) fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RenderMode {
    Mip,
    Dvr,
    Iso,
}

impl RenderMode {
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Mip => 0,
            Self::Dvr => 1,
            Self::Iso => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Filtering {
    Nearest,
    Trilinear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JitterMode {
    Off,
    RayOffset,
    PerSample,
}

impl JitterMode {
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::RayOffset => 1,
            Self::PerSample => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChannelAppearance {
    pub visible: bool,
    pub mode: RenderMode,
    pub colormap: Colormap,
    pub color: [f32; 3],
    pub window_low: f32,
    pub window_high: f32,
    pub gamma: f32,
    pub opacity: f32,
    pub dvr_density: f32,
    pub iso_low: f32,
    pub iso_high: f32,
    pub invert: bool,
}

impl ChannelAppearance {
    pub fn default_for_channel(index: usize, window_low: f32, window_high: f32) -> Self {
        let mid = (window_low + window_high) * 0.5;
        Self {
            visible: true,
            mode: RenderMode::Mip,
            colormap: Colormap::Tint,
            color: crate::lut::default_channel_color(index),
            window_low,
            window_high: window_high.max(window_low + 1.0),
            gamma: 1.0,
            opacity: 1.0,
            dvr_density: 0.1,
            iso_low: mid,
            iso_high: window_high.max(mid + 1.0),
            invert: false,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ChannelGpu {
    pub color_rgb: [f32; 3],
    pub opacity: f32,
    pub window_low: f32,
    pub window_high: f32,
    pub inv_gamma: f32,
    pub dvr_density: f32,
    pub iso_low: f32,
    pub iso_high: f32,
    pub mode: u32,
    pub lut_index: u32,
    pub flags: u32,
    pub channel_index: u32,
    pub dir_slot: u32,
    pub _pad1: u32,
}

impl ChannelGpu {
    pub fn from_appearance(channel_index: u32, app: &ChannelAppearance, max_value: f32) -> Self {
        Self::from_appearance_with_slot(channel_index, channel_index, app, max_value)
    }

    pub fn from_appearance_with_slot(
        channel_index: u32,
        dir_slot: u32,
        app: &ChannelAppearance,
        max_value: f32,
    ) -> Self {
        let mut flags = 0u32;
        if app.visible {
            flags |= 1;
        }
        if app.invert {
            flags |= 2;
        }
        let valid_max = if max_value.is_finite() && max_value > 1e-12 {
            max_value
        } else {
            1.0
        };
        let inv_max = 1.0 / valid_max;
        let win_lo = finite_or(app.window_low, 0.0) * inv_max;
        let win_hi = (finite_or(app.window_high, valid_max) * inv_max).max(win_lo);
        let iso_lo = finite_or(app.iso_low, 0.0);
        let iso_hi = finite_or(app.iso_high, iso_lo).max(iso_lo);
        Self {
            color_rgb: [
                crate::lut::srgb_to_linear(app.color[0]),
                crate::lut::srgb_to_linear(app.color[1]),
                crate::lut::srgb_to_linear(app.color[2]),
            ],
            opacity: finite_or(app.opacity, 0.0).clamp(0.0, 1.0),
            window_low: win_lo,
            window_high: win_hi,
            inv_gamma: 1.0 / finite_or(app.gamma, 1.0).clamp(0.05, 20.0),
            dvr_density: finite_or(app.dvr_density, 0.0).max(0.0),
            iso_low: iso_lo * inv_max,
            iso_high: iso_hi * inv_max,
            mode: app.mode.as_u32(),
            lut_index: app.colormap.index(),
            flags,
            channel_index,
            dir_slot,
            _pad1: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipBounds {
    pub min_norm: [f64; 3],
    pub max_norm: [f64; 3],
}

impl Default for ClipBounds {
    fn default() -> Self {
        Self {
            min_norm: [0.0, 0.0, 0.0],
            max_norm: [1.0, 1.0, 1.0],
        }
    }
}

impl ClipBounds {
    pub fn clamped(self) -> Self {
        let mut min_norm = [0.0; 3];
        let mut max_norm = [1.0; 3];
        for i in 0..3 {
            let lo = if self.min_norm[i].is_finite() {
                self.min_norm[i].clamp(0.0, 1.0)
            } else {
                0.0
            };
            let hi = if self.max_norm[i].is_finite() {
                self.max_norm[i].clamp(lo, 1.0)
            } else {
                1.0
            };
            min_norm[i] = lo;
            max_norm[i] = hi;
        }
        Self { min_norm, max_norm }
    }

    pub fn intersect(self, other: Self) -> Self {
        let a = self.clamped();
        let b = other.clamped();
        let mut min_norm = [0.0; 3];
        let mut max_norm = [1.0; 3];
        for i in 0..3 {
            let lo = a.min_norm[i].max(b.min_norm[i]);
            let hi = a.max_norm[i].min(b.max_norm[i]).max(lo);
            min_norm[i] = lo;
            max_norm[i] = hi;
        }
        Self { min_norm, max_norm }
    }

    pub fn is_full(self) -> bool {
        self.min_norm[0] <= 1e-6
            && self.min_norm[1] <= 1e-6
            && self.min_norm[2] <= 1e-6
            && self.max_norm[0] >= 1.0 - 1e-6
            && self.max_norm[1] >= 1.0 - 1e-6
            && self.max_norm[2] >= 1.0 - 1e-6
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LightingParams {
    pub direction_view: [f32; 3],
    pub ambient: f32,
    pub diffuse: f32,
    pub specular: f32,
    pub tied_to_camera: bool,
    #[serde(default)]
    pub world_direction_override: Option<[f32; 3]>,
}

impl Default for LightingParams {
    fn default() -> Self {
        Self {
            direction_view: [0.35, 0.55, 0.76],
            ambient: 0.0,
            diffuse: 0.75,
            specular: 0.25,
            tied_to_camera: true,
            world_direction_override: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FoveationParams {
    pub strength: f32,
    pub center_ndc: [f32; 2],
}

impl Default for FoveationParams {
    fn default() -> Self {
        Self {
            strength: 0.0,
            center_ndc: [0.0, 0.0],
        }
    }
}

impl FoveationParams {
    pub fn is_enabled(&self) -> bool {
        self.strength > 0.001
    }

    pub fn forward_warp_ndc(&self, ndc: [f32; 2]) -> [f32; 2] {
        if !self.is_enabled() {
            return ndc;
        }
        let k = self.strength;
        let log_k = (1.0 + k).ln();
        let mut out = [0.0f32; 2];
        for i in 0..2 {
            let d = ndc[i] - self.center_ndc[i];
            let s = if d > 0.0 {
                1.0
            } else if d < 0.0 {
                -1.0
            } else {
                0.0
            };
            let max_d = (1.0 - s * self.center_ndc[i]).max(0.05);
            let t = (d.abs() / max_d).clamp(0.0, 1.0);
            let warped = (1.0 + k * t).ln() / log_k;
            out[i] = self.center_ndc[i] + s * warped * max_d;
        }
        out
    }

    pub fn inverse_warp_ndc(&self, warped_ndc: [f32; 2]) -> [f32; 2] {
        if !self.is_enabled() {
            return warped_ndc;
        }
        let k = self.strength;
        let log_k = (1.0 + k).ln();
        let mut out = [0.0f32; 2];
        for i in 0..2 {
            let d = warped_ndc[i] - self.center_ndc[i];
            let s = if d > 0.0 {
                1.0
            } else if d < 0.0 {
                -1.0
            } else {
                0.0
            };
            let max_d = (1.0 - s * self.center_ndc[i]).max(0.05);
            let u = (d.abs() / max_d).clamp(0.0, 1.0);
            let t = ((u * log_k).exp() - 1.0) / k;
            out[i] = self.center_ndc[i] + s * t * max_d;
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VolumeRenderParams {
    pub background_srgb: [f32; 3],
    pub filtering: Filtering,
    pub samples_per_voxel: f32,
    pub jitter_mode: JitterMode,
    pub jitter_strength: f32,
    pub max_steps: u32,
    pub clip: ClipBounds,
    pub lighting: LightingParams,
    pub show_bounding_box: bool,
    pub show_clipping_box: bool,
    pub show_axes: bool,
    pub axes_origin_world: Option<DVec3>,
    #[serde(default = "default_identity_quat")]
    pub axes_rotation: DQuat,
    #[serde(default)]
    pub foveation: FoveationParams,
    #[serde(default)]
    pub clip_plane: Option<[f64; 4]>,
    #[serde(default)]
    pub passthrough_alpha: bool,
    #[serde(default)]
    pub focus_box: Option<ClipBounds>,
}

impl Default for VolumeRenderParams {
    fn default() -> Self {
        Self {
            background_srgb: [0.0, 0.0, 0.0],
            filtering: Filtering::Trilinear,
            samples_per_voxel: 1.0,
            jitter_mode: JitterMode::Off,
            jitter_strength: 1.0,
            max_steps: 2048,
            clip: ClipBounds::default(),
            lighting: LightingParams::default(),
            show_bounding_box: true,
            show_clipping_box: false,
            show_axes: true,
            axes_origin_world: None,
            axes_rotation: DQuat::IDENTITY,
            foveation: FoveationParams::default(),
            clip_plane: None,
            passthrough_alpha: false,
            focus_box: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OverlayLine {
    pub start_world: DVec3,
    pub end_world: DVec3,
    pub color_srgb: [f32; 3],
}

pub struct SlicePlane3d<'a> {
    pub plane: SlicePlane,
    pub texture_view: &'a wgpu::TextureView,
    pub texture_id: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct HoverAid {
    pub world_pos: DVec3,
    pub radius_world: f64,
    pub color_srgb: [f32; 3],
    pub tangent_normal: Option<DVec3>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickResult {
    pub hit: bool,
    pub world_pos: DVec3,
    pub voxel_pos: DVec3,
    pub winning_channel: u32,
    pub raw_value: f32,
    pub surface_normal: Option<DVec3>,
    pub channel_values: Vec<f32>,
}
