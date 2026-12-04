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
        Quat::from_xyzw(self.rot[0], self.rot[1], self.rot[2], self.rot[3]).normalize()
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
        if q.length_squared() > 1e-8 {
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
        if q.length_squared() > 1e-8 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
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

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_bytes<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        if self.pos + N > self.data.len() {
            return Err(ProtocolError::Truncated);
        }
        let mut out = [0u8; N];
        out.copy_from_slice(&self.data[self.pos..self.pos + N]);
        self.pos += N;
        Ok(out)
    }

    fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.read_bytes::<1>()?[0])
    }

    fn read_u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(u16::from_le_bytes(self.read_bytes::<2>()?))
    }

    fn read_u32(&mut self) -> Result<u32, ProtocolError> {
        Ok(u32::from_le_bytes(self.read_bytes::<4>()?))
    }

    fn read_u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_le_bytes(self.read_bytes::<8>()?))
    }

    fn read_f32(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from_le_bytes(self.read_bytes::<4>()?))
    }

    fn read_vec3(&mut self) -> Result<[f32; 3], ProtocolError> {
        Ok([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    fn read_vec4(&mut self) -> Result<[f32; 4], ProtocolError> {
        Ok([
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ])
    }

    fn read_slice(&mut self, len: usize) -> Result<Vec<u8>, ProtocolError> {
        if self.pos + len > self.data.len() {
            return Err(ProtocolError::Truncated);
        }
        let out = self.data[self.pos..self.pos + len].to_vec();
        self.pos += len;
        Ok(out)
    }

    fn read_eye(&mut self) -> Result<EyePoseFrustum, ProtocolError> {
        Ok(EyePoseFrustum {
            pos: self.read_vec3()?,
            rot: self.read_vec4()?,
            tan_left: self.read_f32()?,
            tan_right: self.read_f32()?,
            tan_bottom: self.read_f32()?,
            tan_top: self.read_f32()?,
        })
    }

    fn read_hand(&mut self) -> Result<ControllerSample, ProtocolError> {
        Ok(ControllerSample {
            connected: self.read_u8()? != 0,
            grip_pos: self.read_vec3()?,
            grip_rot: self.read_vec4()?,
            aim_pos: self.read_vec3()?,
            aim_rot: self.read_vec4()?,
            trigger: self.read_f32()?,
            grip: self.read_f32()?,
            thumbstick: [self.read_f32()?, self.read_f32()?],
            buttons: self.read_u16()?,
        })
    }

    fn read_indicator(&mut self) -> Result<IndicatorSphere, ProtocolError> {
        Ok(IndicatorSphere {
            visible: self.read_u8()? != 0,
            pos: self.read_vec3()?,
            radius_m: self.read_f32()?,
            color_rgba: self.read_vec4()?,
        })
    }
}

fn push_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_vec3(out: &mut Vec<u8>, v: [f32; 3]) {
    for c in v {
        push_f32(out, c);
    }
}

fn push_vec4(out: &mut Vec<u8>, v: [f32; 4]) {
    for c in v {
        push_f32(out, c);
    }
}

fn push_eye(out: &mut Vec<u8>, e: &EyePoseFrustum) {
    push_vec3(out, e.pos);
    push_vec4(out, e.rot);
    push_f32(out, e.tan_left);
    push_f32(out, e.tan_right);
    push_f32(out, e.tan_bottom);
    push_f32(out, e.tan_top);
}

fn push_hand(out: &mut Vec<u8>, h: &ControllerSample) {
    out.push(u8::from(h.connected));
    push_vec3(out, h.grip_pos);
    push_vec4(out, h.grip_rot);
    push_vec3(out, h.aim_pos);
    push_vec4(out, h.aim_rot);
    push_f32(out, h.trigger);
    push_f32(out, h.grip);
    push_f32(out, h.thumbstick[0]);
    push_f32(out, h.thumbstick[1]);
    out.extend_from_slice(&h.buttons.to_le_bytes());
}

fn push_indicator(out: &mut Vec<u8>, s: &IndicatorSphere) {
    out.push(u8::from(s.visible));
    push_vec3(out, s.pos);
    push_f32(out, s.radius_m);
    push_vec4(out, s.color_rgba);
}

pub fn encode_client_message(msg: &ClientMessage) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    out.push(PROTOCOL_VERSION);
    match msg {
        ClientMessage::PairRequest {
            pin,
            supports_h264,
            supports_hevc,
            supports_ar,
        } => {
            out.push(MSG_PAIR_REQUEST);
            out.extend_from_slice(pin);
            let caps = u8::from(*supports_h264)
                | (u8::from(*supports_hevc) << 1)
                | (u8::from(*supports_ar) << 2);
            out.push(caps);
        }
        ClientMessage::PoseInput(p) => {
            out.push(MSG_POSE_INPUT);
            out.extend_from_slice(&p.generation.to_le_bytes());
            out.extend_from_slice(&p.pose_seq.to_le_bytes());
            out.extend_from_slice(&p.timestamp_us.to_le_bytes());
            out.push(u8::from(p.mode_ar));
            push_vec3(&mut out, p.head_pos);
            push_vec4(&mut out, p.head_rot);
            push_eye(&mut out, &p.eyes[0]);
            push_eye(&mut out, &p.eyes[1]);
            push_hand(&mut out, &p.hands[0]);
            push_hand(&mut out, &p.hands[1]);
            out.extend_from_slice(&p.reference_reset_seq.to_le_bytes());
        }
        ClientMessage::FrameAck {
            generation,
            frame_seq,
            shown_timepoint,
            shown_placement_seq,
            menu_seq,
        } => {
            out.push(MSG_FRAME_ACK);
            out.extend_from_slice(&generation.to_le_bytes());
            out.extend_from_slice(&frame_seq.to_le_bytes());
            out.extend_from_slice(&shown_timepoint.to_le_bytes());
            out.extend_from_slice(&shown_placement_seq.to_le_bytes());
            out.extend_from_slice(&menu_seq.to_le_bytes());
        }
        ClientMessage::RequestIdr { generation, reason } => {
            out.push(MSG_REQUEST_IDR);
            out.extend_from_slice(&generation.to_le_bytes());
            out.push(*reason);
        }
        ClientMessage::SessionEvent { generation, kind } => {
            out.push(MSG_SESSION_EVENT);
            out.extend_from_slice(&generation.to_le_bytes());
            out.push(*kind);
        }
    }
    out
}

pub fn decode_client_message(data: &[u8]) -> Result<ClientMessage, ProtocolError> {
    let mut r = Reader::new(data);
    let ver = r.read_u8()?;
    if ver != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(ver));
    }
    let tag = r.read_u8()?;
    match tag {
        MSG_PAIR_REQUEST => {
            let pin = r.read_bytes::<6>()?;
            let caps = r.read_u8()?;
            Ok(ClientMessage::PairRequest {
                pin,
                supports_h264: (caps & 1) != 0,
                supports_hevc: (caps & 2) != 0,
                supports_ar: (caps & 4) != 0,
            })
        }
        MSG_POSE_INPUT => Ok(ClientMessage::PoseInput(Box::new(PoseInputData {
            generation: r.read_u32()?,
            pose_seq: r.read_u32()?,
            timestamp_us: r.read_u64()?,
            mode_ar: r.read_u8()? != 0,
            head_pos: r.read_vec3()?,
            head_rot: r.read_vec4()?,
            eyes: [r.read_eye()?, r.read_eye()?],
            hands: [r.read_hand()?, r.read_hand()?],
            reference_reset_seq: r.read_u32()?,
        }))),
        MSG_FRAME_ACK => Ok(ClientMessage::FrameAck {
            generation: r.read_u32()?,
            frame_seq: r.read_u32()?,
            shown_timepoint: r.read_u32()?,
            shown_placement_seq: r.read_u32()?,
            menu_seq: r.read_u32()?,
        }),
        MSG_REQUEST_IDR => Ok(ClientMessage::RequestIdr {
            generation: r.read_u32()?,
            reason: r.read_u8()?,
        }),
        MSG_SESSION_EVENT => Ok(ClientMessage::SessionEvent {
            generation: r.read_u32()?,
            kind: r.read_u8()?,
        }),
        other => Err(ProtocolError::UnknownTag(other)),
    }
}

pub fn encode_server_message(msg: &ServerMessage) -> Vec<u8> {
    match msg {
        ServerMessage::PairResponse {
            accepted,
            generation,
            config_json,
        } => {
            let mut out = Vec::with_capacity(16 + config_json.len());
            out.push(PROTOCOL_VERSION);
            out.push(MSG_PAIR_RESPONSE);
            out.push(u8::from(*accepted));
            out.extend_from_slice(&generation.to_le_bytes());
            let bytes = config_json.as_bytes();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
            out
        }
        ServerMessage::StereoFrame(f) => {
            let mut out = Vec::with_capacity(160 + f.video_payload.len() + f.alpha_payload.len());
            out.push(PROTOCOL_VERSION);
            out.push(MSG_STEREO_FRAME);
            out.extend_from_slice(&f.generation.to_le_bytes());
            out.extend_from_slice(&f.frame_seq.to_le_bytes());
            out.extend_from_slice(&f.timepoint.to_le_bytes());
            out.extend_from_slice(&f.placement_seq.to_le_bytes());
            out.push(f.codec);
            out.push(f.flags);
            out.extend_from_slice(&f.eye_width.to_le_bytes());
            out.extend_from_slice(&f.eye_height.to_le_bytes());
            push_f32(&mut out, f.foveation_strength);
            push_f32(&mut out, f.foveation_overscan);
            push_f32(&mut out, f.foveation_centers[0][0]);
            push_f32(&mut out, f.foveation_centers[0][1]);
            push_f32(&mut out, f.foveation_centers[1][0]);
            push_f32(&mut out, f.foveation_centers[1][1]);
            push_eye(&mut out, &f.source_eyes[0]);
            push_eye(&mut out, &f.source_eyes[1]);
            out.extend_from_slice(&(f.video_payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(f.alpha_payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&f.video_payload);
            out.extend_from_slice(&f.alpha_payload);
            out
        }
        ServerMessage::MenuTexture {
            generation,
            menu_seq,
            width,
            height,
            zstd_rgba8,
        } => {
            let mut out = Vec::with_capacity(20 + zstd_rgba8.len());
            out.push(PROTOCOL_VERSION);
            out.push(MSG_MENU_TEXTURE);
            out.extend_from_slice(&generation.to_le_bytes());
            out.extend_from_slice(&menu_seq.to_le_bytes());
            out.extend_from_slice(&width.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.extend_from_slice(&(zstd_rgba8.len() as u32).to_le_bytes());
            out.extend_from_slice(zstd_rgba8);
            out
        }
        ServerMessage::SceneOverlay(o) => {
            let mut out = Vec::with_capacity(224);
            out.push(PROTOCOL_VERSION);
            out.push(MSG_SCENE_OVERLAY);
            out.extend_from_slice(&o.generation.to_le_bytes());
            out.push(u8::from(o.menu_visible));
            push_vec3(&mut out, o.menu_pose_pos);
            push_vec4(&mut out, o.menu_pose_rot);
            push_f32(&mut out, o.menu_size_m[0]);
            push_f32(&mut out, o.menu_size_m[1]);
            out.push(u8::from(o.laser_active));
            push_vec3(&mut out, o.laser_origin);
            push_vec3(&mut out, o.laser_hit);
            out.push(u8::from(o.laser_hit_valid));
            push_indicator(&mut out, &o.left_indicator);
            push_indicator(&mut out, &o.right_indicator);
            push_indicator(&mut out, &o.label_indicator);
            push_indicator(&mut out, &o.ceiling_light);
            out
        }
        ServerMessage::ControlCommand { generation, kind } => {
            let mut out = Vec::with_capacity(8);
            out.push(PROTOCOL_VERSION);
            out.push(MSG_CONTROL_CMD);
            out.extend_from_slice(&generation.to_le_bytes());
            out.push(*kind);
            out
        }
    }
}

pub fn decode_server_message(data: &[u8]) -> Result<ServerMessage, ProtocolError> {
    let mut r = Reader::new(data);
    let ver = r.read_u8()?;
    if ver != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(ver));
    }
    let tag = r.read_u8()?;
    match tag {
        MSG_PAIR_RESPONSE => {
            let accepted = r.read_u8()? != 0;
            let generation = r.read_u32()?;
            let len = r.read_u32()? as usize;
            let bytes = r.read_slice(len)?;
            let config_json = String::from_utf8(bytes).map_err(|_| ProtocolError::InvalidUtf8)?;
            Ok(ServerMessage::PairResponse {
                accepted,
                generation,
                config_json,
            })
        }
        MSG_STEREO_FRAME => {
            let generation = r.read_u32()?;
            let frame_seq = r.read_u32()?;
            let timepoint = r.read_u32()?;
            let placement_seq = r.read_u32()?;
            let codec = r.read_u8()?;
            let flags = r.read_u8()?;
            let eye_width = r.read_u16()?;
            let eye_height = r.read_u16()?;
            let foveation_strength = r.read_f32()?;
            let foveation_overscan = r.read_f32()?;
            let foveation_centers = [
                [r.read_f32()?, r.read_f32()?],
                [r.read_f32()?, r.read_f32()?],
            ];
            let source_eyes = [r.read_eye()?, r.read_eye()?];
            let video_len = r.read_u32()? as usize;
            let alpha_len = r.read_u32()? as usize;
            let video_payload = r.read_slice(video_len)?;
            let alpha_payload = r.read_slice(alpha_len)?;
            Ok(ServerMessage::StereoFrame(StereoFramePacket {
                generation,
                frame_seq,
                timepoint,
                placement_seq,
                codec,
                flags,
                eye_width,
                eye_height,
                foveation_strength,
                foveation_overscan,
                foveation_centers,
                source_eyes,
                video_payload,
                alpha_payload,
            }))
        }
        MSG_MENU_TEXTURE => {
            let generation = r.read_u32()?;
            let menu_seq = r.read_u32()?;
            let width = r.read_u16()?;
            let height = r.read_u16()?;
            let len = r.read_u32()? as usize;
            let zstd_rgba8 = r.read_slice(len)?;
            Ok(ServerMessage::MenuTexture {
                generation,
                menu_seq,
                width,
                height,
                zstd_rgba8,
            })
        }
        MSG_SCENE_OVERLAY => Ok(ServerMessage::SceneOverlay(SceneOverlayPacket {
            generation: r.read_u32()?,
            menu_visible: r.read_u8()? != 0,
            menu_pose_pos: r.read_vec3()?,
            menu_pose_rot: r.read_vec4()?,
            menu_size_m: [r.read_f32()?, r.read_f32()?],
            laser_active: r.read_u8()? != 0,
            laser_origin: r.read_vec3()?,
            laser_hit: r.read_vec3()?,
            laser_hit_valid: r.read_u8()? != 0,
            left_indicator: r.read_indicator()?,
            right_indicator: r.read_indicator()?,
            label_indicator: r.read_indicator()?,
            ceiling_light: r.read_indicator()?,
        })),
        MSG_CONTROL_CMD => Ok(ServerMessage::ControlCommand {
            generation: r.read_u32()?,
            kind: r.read_u8()?,
        }),
        other => Err(ProtocolError::UnknownTag(other)),
    }
}
