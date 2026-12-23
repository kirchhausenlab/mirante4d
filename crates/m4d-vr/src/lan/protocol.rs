pub use super::protocol_codec::{
    decode_client_message, decode_server_message, encode_client_message, encode_server_message,
};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const PROTOCOL_VERSION: u8 = 1;

pub const MSG_PAIR_REQUEST: u8 = 0x01;
pub const MSG_POSE_INPUT: u8 = 0x02;
pub const MSG_FRAME_ACK: u8 = 0x03;
pub const MSG_REQUEST_IDR: u8 = 0x04;
pub const MSG_SESSION_EVENT: u8 = 0x05;

pub const MSG_PAIR_RESPONSE: u8 = 0x81;
pub const MSG_STEREO_FRAME: u8 = 0x82;
pub const MSG_MENU_TEXTURE: u8 = 0x83;
pub const MSG_SCENE_OVERLAY: u8 = 0x84;
pub const MSG_CONTROL_CMD: u8 = 0x85;

pub const CODEC_ZSTD_RGBA8: u8 = 0;
pub const CODEC_H264: u8 = 1;
pub const CODEC_HEVC: u8 = 2;

pub const FRAME_FLAG_KEYFRAME: u8 = 1 << 0;
pub const FRAME_FLAG_PASSTHROUGH: u8 = 1 << 1;
pub const FRAME_FLAG_FOVEATED: u8 = 1 << 2;

pub const BTN_TRIGGER: u16 = 1 << 0;
pub const BTN_GRIP: u16 = 1 << 1;
pub const BTN_PRIMARY: u16 = 1 << 2;
pub const BTN_SECONDARY: u16 = 1 << 3;
pub const BTN_THUMBSTICK: u16 = 1 << 4;
pub const BTN_MENU: u16 = 1 << 5;

pub const CTRL_SWITCH_AR: u8 = 1;
pub const CTRL_SWITCH_VR: u8 = 2;
pub const CTRL_DISCONNECT: u8 = 3;

pub const IDR_REASON_DECODE_ERROR: u8 = 1;
pub const IDR_REASON_WATCHDOG: u8 = 2;
pub const IDR_REASON_AWAITING_KEY: u8 = 3;
pub const IDR_REASON_CODEC_FALLBACK: u8 = 4;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("truncated binary message")]
    Truncated,
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown message tag 0x{0:02x}")]
    UnknownTag(u8),
    #[error("invalid utf-8 payload")]
    InvalidUtf8,
    #[error("invalid message payload")]
    InvalidPayload,
}

fn quat_norm_valid(r: [f32; 4]) -> bool {
    if !r.iter().all(|v| v.is_finite()) {
        return false;
    }
    let len_sq = Quat::from_xyzw(r[0], r[1], r[2], r[3]).length_squared();
    len_sq.is_finite() && len_sq > 1e-8
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EyePoseFrustum {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub tan_left: f32,
    pub tan_right: f32,
    pub tan_bottom: f32,
    pub tan_top: f32,
}

impl Default for EyePoseFrustum {
    fn default() -> Self {
        Self {
            pos: [0.0, 1.6, 0.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            tan_left: -1.0,
            tan_right: 1.0,
            tan_bottom: -1.0,
            tan_top: 1.0,
        }
    }
}

impl EyePoseFrustum {
    pub fn position(&self) -> Vec3 {
        Vec3::from_array(self.pos)
    }

    pub fn rotation(&self) -> Quat {
        let q = Quat::from_xyzw(self.rot[0], self.rot[1], self.rot[2], self.rot[3]);
        let len_sq = q.length_squared();
        if q.is_finite() && len_sq.is_finite() && len_sq > 1e-8 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
    }

    pub fn is_valid(&self) -> bool {
        self.pos.iter().all(|v| v.is_finite())
            && quat_norm_valid(self.rot)
            && self.tan_left.is_finite()
            && self.tan_right.is_finite()
            && self.tan_bottom.is_finite()
            && self.tan_top.is_finite()
            && self.tan_left < self.tan_right
            && self.tan_bottom < self.tan_top
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ControllerSample {
    pub connected: bool,
    pub grip_pos: [f32; 3],
    pub grip_rot: [f32; 4],
    pub aim_pos: [f32; 3],
    pub aim_rot: [f32; 4],
    pub trigger: f32,
    pub grip: f32,
    pub thumbstick: [f32; 2],
    pub buttons: u16,
}

impl ControllerSample {
    pub fn button(&self, mask: u16) -> bool {
        (self.buttons & mask) != 0
    }

    pub fn grip_position(&self) -> Vec3 {
        Vec3::from_array(self.grip_pos)
    }

    pub fn grip_rotation(&self) -> Quat {
        let q = Quat::from_xyzw(
            self.grip_rot[0],
            self.grip_rot[1],
            self.grip_rot[2],
            self.grip_rot[3],
        );
        let len_sq = q.length_squared();
        if q.is_finite() && len_sq.is_finite() && len_sq > 1e-8 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
    }

    pub fn aim_position(&self) -> Vec3 {
        Vec3::from_array(self.aim_pos)
    }

    pub fn aim_rotation(&self) -> Quat {
        let q = Quat::from_xyzw(
            self.aim_rot[0],
            self.aim_rot[1],
            self.aim_rot[2],
            self.aim_rot[3],
        );
        let len_sq = q.length_squared();
        if q.is_finite() && len_sq.is_finite() && len_sq > 1e-8 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
    }

    pub fn is_valid(&self) -> bool {
        self.grip_pos.iter().all(|v| v.is_finite())
            && self.grip_rot.iter().all(|v| v.is_finite())
            && self.aim_pos.iter().all(|v| v.is_finite())
            && self.aim_rot.iter().all(|v| v.is_finite())
            && self.trigger.is_finite()
            && (-0.01..=1.01).contains(&self.trigger)
            && self.grip.is_finite()
            && (-0.01..=1.01).contains(&self.grip)
            && self
                .thumbstick
                .iter()
                .all(|v| v.is_finite() && (-1.01..=1.01).contains(v))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct IndicatorSphere {
    pub visible: bool,
    pub pos: [f32; 3],
    pub radius_m: f32,
    pub color_rgba: [f32; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoseInputData {
    pub generation: u32,
    pub pose_seq: u32,
    pub timestamp_us: u64,
    pub mode_ar: bool,
    pub head_pos: [f32; 3],
    pub head_rot: [f32; 4],
    pub eyes: [EyePoseFrustum; 2],
    pub hands: [ControllerSample; 2],
    pub reference_reset_seq: u32,
}

impl PoseInputData {
    pub fn is_valid(&self) -> bool {
        self.head_pos.iter().all(|v| v.is_finite())
            && quat_norm_valid(self.head_rot)
            && self.eyes.iter().all(EyePoseFrustum::is_valid)
            && self.hands.iter().all(ControllerSample::is_valid)
    }
}

pub(crate) fn is_pose_snapshot_valid(
    head_pos: [f32; 3],
    head_rot: [f32; 4],
    eyes: &[EyePoseFrustum; 2],
    hands: &[ControllerSample; 2],
) -> bool {
    head_pos.iter().all(|v| v.is_finite())
        && quat_norm_valid(head_rot)
        && eyes.iter().all(EyePoseFrustum::is_valid)
        && hands.iter().all(ControllerSample::is_valid)
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    PairRequest {
        pin: [u8; 6],
        supports_h264: bool,
        supports_hevc: bool,
        supports_ar: bool,
    },
    PoseInput(Box<PoseInputData>),
    FrameAck {
        generation: u32,
        frame_seq: u32,
        shown_timepoint: u32,
        shown_placement_seq: u32,
        menu_seq: u32,
    },
    RequestIdr {
        generation: u32,
        reason: u8,
    },
    SessionEvent {
        generation: u32,
        kind: u8,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct StereoFramePacket {
    pub generation: u32,
    pub frame_seq: u32,
    pub timepoint: u32,
    pub placement_seq: u32,
    pub codec: u8,
    pub flags: u8,
    pub eye_width: u16,
    pub eye_height: u16,
    pub foveation_strength: f32,
    pub foveation_overscan: f32,
    pub foveation_centers: [[f32; 2]; 2],
    pub source_eyes: [EyePoseFrustum; 2],
    pub video_payload: Vec<u8>,
    pub alpha_payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneOverlayPacket {
    pub generation: u32,
    pub menu_visible: bool,
    pub menu_pose_pos: [f32; 3],
    pub menu_pose_rot: [f32; 4],
    pub menu_size_m: [f32; 2],
    pub laser_active: bool,
    pub laser_origin: [f32; 3],
    pub laser_hit: [f32; 3],
    pub laser_hit_valid: bool,
    pub left_indicator: IndicatorSphere,
    pub right_indicator: IndicatorSphere,
    pub label_indicator: IndicatorSphere,
    pub ceiling_light: IndicatorSphere,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    PairResponse {
        accepted: bool,
        generation: u32,
        config_json: String,
    },
    StereoFrame(StereoFramePacket),
    MenuTexture {
        generation: u32,
        menu_seq: u32,
        width: u16,
        height: u16,
        zstd_rgba8: Vec<u8>,
    },
    SceneOverlay(SceneOverlayPacket),
    ControlCommand {
        generation: u32,
        kind: u8,
    },
}
