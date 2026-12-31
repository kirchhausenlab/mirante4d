pub use crate::camera_state::{OrbitCameraState, SliceGroupState};
use glam::DQuat;
use m4d_format::{
    GlassReference, Manifest, PhysicalUnit, auto_contrast_window, os::system_memory,
    telemetry::GpuMemoryInfo,
};
use m4d_render::{
    ChannelAppearance, ClipBounds, Colormap, Filtering, JitterMode, LightingParams, PickResult,
    RenderMode, VolumeRenderParams,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PanelKind {
    Xy = 0,
    Xz = 1,
    Yz = 2,
    Volume3D = 3,
}

impl PanelKind {
    pub const ALL: [PanelKind; 4] = [
        PanelKind::Xy,
        PanelKind::Xz,
        PanelKind::Yz,
        PanelKind::Volume3D,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn is_slice(self) -> bool {
        !matches!(self, PanelKind::Volume3D)
    }

    pub fn title(self) -> &'static str {
        match self {
            PanelKind::Xy => "XY",
            PanelKind::Xz => "XZ",
            PanelKind::Yz => "YZ",
            PanelKind::Volume3D => "3D",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutMode {
    FourPanelRight,
    FourPanelLeft,
    Xy,
    Xz,
    Yz,
    Volume3D,
    Xy3D,
    Xz3D,
    Yz3D,
}

impl LayoutMode {
    pub fn shows(self, panel: PanelKind) -> bool {
        match self {
            LayoutMode::FourPanelRight | LayoutMode::FourPanelLeft => true,
            LayoutMode::Xy => panel == PanelKind::Xy,
            LayoutMode::Xz => panel == PanelKind::Xz,
            LayoutMode::Yz => panel == PanelKind::Yz,
            LayoutMode::Volume3D => panel == PanelKind::Volume3D,
            LayoutMode::Xy3D => matches!(panel, PanelKind::Xy | PanelKind::Volume3D),
            LayoutMode::Xz3D => matches!(panel, PanelKind::Xz | PanelKind::Volume3D),
            LayoutMode::Yz3D => matches!(panel, PanelKind::Yz | PanelKind::Volume3D),
        }
    }

    pub fn is_single(self) -> bool {
        matches!(
            self,
            LayoutMode::Xy | LayoutMode::Xz | LayoutMode::Yz | LayoutMode::Volume3D
        )
    }

    pub fn is_four_panel(self) -> bool {
        matches!(self, LayoutMode::FourPanelRight | LayoutMode::FourPanelLeft)
    }

    pub fn single_for(panel: PanelKind) -> Self {
        match panel {
            PanelKind::Xy => LayoutMode::Xy,
            PanelKind::Xz => LayoutMode::Xz,
            PanelKind::Yz => LayoutMode::Yz,
            PanelKind::Volume3D => LayoutMode::Volume3D,
        }
    }

    pub fn paired_with_3d(panel: PanelKind) -> Self {
        match panel {
            PanelKind::Xy => LayoutMode::Xy3D,
            PanelKind::Xz => LayoutMode::Xz3D,
            PanelKind::Yz => LayoutMode::Yz3D,
            PanelKind::Volume3D => LayoutMode::FourPanelRight,
        }
    }

    pub fn first_visible_panel(self) -> PanelKind {
        for panel in [
            PanelKind::Volume3D,
            PanelKind::Xy,
            PanelKind::Xz,
            PanelKind::Yz,
        ] {
            if self.shows(panel) {
                return panel;
            }
        }
        PanelKind::Volume3D
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelSelection {
    Intensity(usize),
    Segmentation(u32),
    Tracks(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ReferenceMode {
    #[default]
    Stage,
    Glass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AxisSnap {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackgroundPreset {
    Black,
    DarkGrey,
    Grey,
    DarkBlue,
}

impl BackgroundPreset {
    pub const ALL: [BackgroundPreset; 4] = [
        BackgroundPreset::Black,
        BackgroundPreset::DarkGrey,
        BackgroundPreset::Grey,
        BackgroundPreset::DarkBlue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BackgroundPreset::Black => "Black",
            BackgroundPreset::DarkGrey => "Dark grey",
            BackgroundPreset::Grey => "Grey",
            BackgroundPreset::DarkBlue => "Dark blue",
        }
    }

    pub fn srgb(self) -> [f32; 3] {
        match self {
            BackgroundPreset::Black => [0.0, 0.0, 0.0],
            BackgroundPreset::DarkGrey => [0.10, 0.11, 0.13],
            BackgroundPreset::Grey => [0.35, 0.36, 0.39],
            BackgroundPreset::DarkBlue => [0.04, 0.07, 0.14],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SegToolKind {
    PaintBrush,
    PaintFill,
    ExpandShrink,
    EraseBrush,
    EraseFill,
    PickLabel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackToolKind {
    Place,
    Edit,
    Erase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RoiToolKind {
    Line,
    Box,
    Ellipsoid,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ActiveTool {
    #[default]
    Hand,
    Seg(SegToolKind),
    Track(TrackToolKind),
    Roi(RoiToolKind),
    FocusBox,
}

impl ActiveTool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hand => "Hand",
            Self::Seg(SegToolKind::PaintBrush) => "Brush",
            Self::Seg(SegToolKind::PaintFill) => "Fill",
            Self::Seg(SegToolKind::ExpandShrink) => "Expand/Shrink",
            Self::Seg(SegToolKind::EraseBrush) => "Erase",
            Self::Seg(SegToolKind::EraseFill) => "Erase Comp",
            Self::Seg(SegToolKind::PickLabel) => "Pick Label",
            Self::Track(TrackToolKind::Place) => "Place Track",
            Self::Track(TrackToolKind::Edit) => "Edit Track",
            Self::Track(TrackToolKind::Erase) => "Erase Track",
            Self::Roi(RoiToolKind::Line) => "Line",
            Self::Roi(RoiToolKind::Box) => "Box",
            Self::Roi(RoiToolKind::Ellipsoid) => "Ellipse",
            Self::FocusBox => "Focus Box",
        }
    }

    pub fn is_roi(self) -> bool {
        matches!(self, Self::Roi(_))
    }

    pub fn is_seg_writable(self) -> bool {
        matches!(
            self,
            Self::Seg(
                SegToolKind::PaintBrush
                    | SegToolKind::PaintFill
                    | SegToolKind::ExpandShrink
                    | SegToolKind::EraseBrush
                    | SegToolKind::EraseFill
            )
        )
    }

    pub fn is_label_targeting(self) -> bool {
        matches!(
            self,
            Self::Seg(
                SegToolKind::EraseBrush
                    | SegToolKind::EraseFill
                    | SegToolKind::PickLabel
                    | SegToolKind::ExpandShrink
            )
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FocusRoiState {
    pub bounds: ClipBounds,
    #[serde(skip)]
    pub draft_bounds: Option<ClipBounds>,
    pub has_box: bool,
    pub active: bool,
    pub show_box: bool,
}

impl FocusRoiState {
    pub fn display_bounds(&self) -> ClipBounds {
        self.draft_bounds.unwrap_or(self.bounds).clamped()
    }
}

impl Default for FocusRoiState {
    fn default() -> Self {
        Self {
            bounds: ClipBounds::default(),
            draft_bounds: None,
            has_box: false,
            active: false,
            show_box: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryBudgets {
    pub ram_bytes: u64,
    pub vram_bytes: u64,
}

impl MemoryBudgets {
    pub const MIN_RAM_BYTES: u64 = 256 * 1024 * 1024;
    pub const MIN_VRAM_BYTES: u64 = 128 * 1024 * 1024;
    pub const AUTO_VRAM_MIN_BYTES: u64 = 256 * 1024 * 1024;
    pub const AUTO_VRAM_MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;

    pub fn auto_detect() -> Self {
        Self::auto_detect_for_gpu(None)
    }

    pub fn auto_detect_for_gpu(vram: Option<GpuMemoryInfo>) -> Self {
        let avail_ram = system_memory().available_bytes;
        let ram_bytes = (avail_ram / 4).clamp(512 * 1024 * 1024, 16 * 1024 * 1024 * 1024);
        let vram_bytes = match vram {
            Some(info) if info.total_bytes > 0 => {
                let half_total = info.total_bytes / 2;
                let bounded = match info.used_bytes {
                    Some(used) => {
                        let avail = info.total_bytes.saturating_sub(used);
                        half_total.min((avail.saturating_mul(3)) / 4)
                    }
                    None => half_total,
                };
                bounded.clamp(Self::AUTO_VRAM_MIN_BYTES, Self::AUTO_VRAM_MAX_BYTES)
            }
            _ => (avail_ram / 4).clamp(Self::AUTO_VRAM_MIN_BYTES, 4 * 1024 * 1024 * 1024),
        };
        Self {
            ram_bytes,
            vram_bytes,
        }
    }
}

pub const DEFAULT_CHANNEL_COLORS: [[f32; 3]; 8] = [
    [0.15, 0.90, 0.40],
    [1.00, 0.28, 0.65],
    [0.20, 0.72, 1.00],
    [1.00, 0.85, 0.20],
    [1.00, 0.35, 0.20],
    [0.72, 0.45, 1.00],
    [0.20, 1.00, 0.90],
    [0.95, 0.95, 0.95],
];

pub const INTERACTIVE_RES_SCALE: f32 = 0.75;

#[derive(Debug, Clone)]
pub struct ViewerState {
    pub layout: LayoutMode,
    pub previous_multi_layout: LayoutMode,
    pub active_panel: PanelKind,
    pub timepoint: u32,
    pub timepoint_count: u32,
    pub channels: Vec<ChannelAppearance>,
    pub active_channel: usize,
    pub selection: ChannelSelection,
    pub volume_params: VolumeRenderParams,
    pub slice_filtering: Filtering,
    pub background: BackgroundPreset,
    pub camera: OrbitCameraState,
    pub slices: SliceGroupState,
    pub reference_mode: ReferenceMode,
    pub glass_reference: Option<GlassReference>,
    pub active_tool: ActiveTool,
    pub tool_epoch: u64,
    pub focus_roi: FocusRoiState,
    pub hover: Option<PickResult>,
    pub hover_panel: Option<PanelKind>,
    pub hover_dirty_3d: bool,
    pub view_epoch: u64,
    pub show_hover_aid: bool,
    pub hover_radius_voxels: f32,
    pub show_slice_planes_3d: bool,
    pub show_scale_bar: bool,
    pub resolution_scale: f32,
    pub interactive_res_scale: bool,
    pub movement_speed: f32,
    pub histogram_log_scale: bool,
    pub rescale_sliders: bool,
    pub physical_unit_override: Option<PhysicalUnit>,
    pub budgets: MemoryBudgets,
    pub dirty_panels: [bool; 4],
    pub channels_dirty: bool,
    pub is_interacting: bool,
}

pub(crate) const AUTO_CONTRAST_TAILS: [f64; 6] = [0.00175, 0.0035, 0.007, 0.014, 0.028, 0.05];

impl ViewerState {
    pub fn from_manifest(
        manifest: &Manifest,
        initial_histograms: &[Vec<u64>],
        budgets: MemoryBudgets,
    ) -> Self {
        let mut channels = Vec::with_capacity(manifest.channels.len());
        for (i, ch_info) in manifest.channels.iter().enumerate() {
            let color = if manifest.channels.len() == 1 {
                [1.0, 1.0, 1.0]
            } else {
                DEFAULT_CHANNEL_COLORS[i % DEFAULT_CHANNEL_COLORS.len()]
            };
            let hist = initial_histograms.get(i).map(Vec::as_slice).unwrap_or(&[]);
            let [obs_lo_f64, obs_hi_f64] = ch_info.observed_package_range(hist);
            let [win_lo_f64, win_hi_f64] = if !hist.is_empty() {
                auto_contrast_window(hist, AUTO_CONTRAST_TAILS[0])
            } else {
                [obs_lo_f64, obs_hi_f64]
            };
            let win_lo = win_lo_f64 as f32;
            let win_hi = (win_hi_f64 as f32).max(win_lo + 1.0);
            let obs_lo = obs_lo_f64 as f32;
            let obs_hi = (obs_hi_f64 as f32).max(obs_lo);
            let iso_low = (win_lo + (win_hi - win_lo) * 0.5).clamp(obs_lo, obs_hi);
            let iso_high = obs_hi.max(iso_low);
            channels.push(ChannelAppearance {
                visible: true,
                color,
                colormap: Colormap::Tint,
                window_low: win_lo,
                window_high: win_hi,
                gamma: 1.0,
                opacity: 1.0,
                invert: false,
                mode: RenderMode::Mip,
                dvr_density: 2.0,
                iso_low,
                iso_high,
            });
        }
        let background = BackgroundPreset::Black;
        let slices = SliceGroupState::for_manifest(manifest, DQuat::IDENTITY);
        let volume_params = VolumeRenderParams {
            background_srgb: background.srgb(),
            filtering: Filtering::Trilinear,
            clip: ClipBounds::default(),
            lighting: LightingParams::default(),
            jitter_mode: JitterMode::Off,
            jitter_strength: 0.75,
            show_bounding_box: false,
            show_clipping_box: false,
            show_axes: false,
            axes_origin_world: Some(slices.cursor_world),
            ..Default::default()
        };
        Self {
            layout: LayoutMode::FourPanelRight,
            previous_multi_layout: LayoutMode::FourPanelRight,
            active_panel: PanelKind::Volume3D,
            timepoint: 0,
            timepoint_count: manifest.timepoint_count.max(1),
            channels,
            active_channel: 0,
            selection: ChannelSelection::Intensity(0),
            volume_params,
            slice_filtering: Filtering::Nearest,
            background,
            camera: OrbitCameraState::for_manifest(manifest, DQuat::IDENTITY),
            slices,
            reference_mode: ReferenceMode::Stage,
            glass_reference: manifest.glass_reference,
            active_tool: ActiveTool::Hand,
            tool_epoch: 0,
            focus_roi: FocusRoiState::default(),
            hover: None,
            hover_panel: None,
            hover_dirty_3d: false,
            view_epoch: 1,
            show_hover_aid: true,
            hover_radius_voxels: 2.0,
            show_slice_planes_3d: false,
            show_scale_bar: true,
            resolution_scale: 1.0,
            interactive_res_scale: true,
            movement_speed: 1.0,
            histogram_log_scale: false,
            rescale_sliders: false,
            physical_unit_override: manifest.preferred_physical_unit,
            budgets,
            dirty_panels: [true; 4],
            channels_dirty: true,
            is_interacting: false,
        }
    }

    pub fn active_reference_rotation(&self) -> DQuat {
        match self.reference_mode {
            ReferenceMode::Stage => DQuat::IDENTITY,
            ReferenceMode::Glass => self
                .glass_reference
                .map_or(DQuat::IDENTITY, GlassReference::to_rotation_quat),
        }
    }

    pub fn has_rotation_drag_latch(&self) -> bool {
        self.camera.has_drag_latch() || self.slices.has_drag_latch()
    }

    pub fn is_glass_reference_overridden(&self, manifest: &Manifest) -> bool {
        self.glass_reference != manifest.glass_reference
    }

    pub fn effective_physical_unit(&self, manifest: &Manifest) -> Option<PhysicalUnit> {
        self.physical_unit_override
            .or(manifest.preferred_physical_unit)
            .or_else(|| {
                manifest
                    .voxel_spacing_micrometers
                    .map(|_| PhysicalUnit::Micrometer)
            })
    }

    pub fn active_focus_bounds(&self) -> Option<ClipBounds> {
        (self.focus_roi.active && self.focus_roi.has_box).then_some(self.focus_roi.bounds.clamped())
    }

    pub fn effective_3d_clip(&self) -> ClipBounds {
        if let Some(fb) = self.active_focus_bounds() {
            fb.intersect(self.volume_params.clip)
        } else {
            self.volume_params.clip.clamped()
        }
    }

    pub fn visible_focus_box(&self) -> Option<ClipBounds> {
        ((self.focus_roi.has_box || self.focus_roi.draft_bounds.is_some())
            && (self.focus_roi.show_box || self.active_tool == ActiveTool::FocusBox))
            .then_some(self.focus_roi.display_bounds())
    }

    pub fn bump_tool_epoch(&mut self) {
        self.tool_epoch = self.tool_epoch.wrapping_add(1);
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty_panels = [true; 4];
        self.view_epoch = self.view_epoch.wrapping_add(1);
    }

    pub fn mark_panel_dirty(&mut self, panel: PanelKind) {
        self.dirty_panels[panel.index()] = true;
        self.view_epoch = self.view_epoch.wrapping_add(1);
    }

    pub fn mark_slices_dirty(&mut self) {
        self.dirty_panels[PanelKind::Xy.index()] = true;
        self.dirty_panels[PanelKind::Xz.index()] = true;
        self.dirty_panels[PanelKind::Yz.index()] = true;
        if self.show_slice_planes_3d {
            self.dirty_panels[PanelKind::Volume3D.index()] = true;
        }
        self.view_epoch = self.view_epoch.wrapping_add(1);
    }
}
