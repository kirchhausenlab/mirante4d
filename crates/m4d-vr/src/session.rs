use crate::lan::server::PairingInfo;
use m4d_video_enc::EncoderBackendKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VrCompression {
    AutoHardware,
    H264,
    Hevc,
    LosslessZstd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FoveationMode {
    Off,
    Strong,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VrPreferences {
    pub compression: VrCompression,
    pub foveation: FoveationMode,
    pub eye_size: u32,
    pub passthrough: bool,
    pub interactive_scale: bool,
    pub bitrate_mbps: u32,
}

impl Default for VrPreferences {
    fn default() -> Self {
        Self {
            compression: VrCompression::AutoHardware,
            foveation: FoveationMode::Strong,
            eye_size: 1024,
            passthrough: false,
            interactive_scale: true,
            bitrate_mbps: 35,
        }
    }
}

impl VrPreferences {
    pub fn aligned_eye_size(&self) -> u32 {
        let clamped = self.eye_size.clamp(512, 2048);
        (clamped / 16) * 16
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VrSessionState {
    Inactive,
    Pairing,
    Connecting,
    Active,
    Suspended,
    Fault(String),
}

impl VrSessionState {
    pub fn is_engaged(&self) -> bool {
        !matches!(self, Self::Inactive)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Inactive => "Inactive",
            Self::Pairing => "Waiting for headset",
            Self::Connecting => "Headset paired",
            Self::Active => "VR Active",
            Self::Suspended => "VR Suspended",
            Self::Fault(_) => "VR Error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct VrStatus {
    pub state: VrSessionState,
    pub pairing: Option<PairingInfo>,
    pub encoder_backend: EncoderBackendKind,
    pub supports_ar: bool,
    pub passthrough_active: bool,
    pub fps: f32,
    pub eye_size: [u32; 2],
    pub frame_count: u64,
}

impl Default for VrStatus {
    fn default() -> Self {
        Self {
            state: VrSessionState::Inactive,
            pairing: None,
            encoder_backend: EncoderBackendKind::LosslessZstd,
            supports_ar: false,
            passthrough_active: false,
            fps: 0.0,
            eye_size: [1024, 1024],
            frame_count: 0,
        }
    }
}
