use super::protocol::{
    ClientMessage, ControllerSample, EyePoseFrustum, IndicatorSphere, MSG_CONTROL_CMD,
    MSG_FRAME_ACK, MSG_MENU_TEXTURE, MSG_PAIR_REQUEST, MSG_PAIR_RESPONSE, MSG_POSE_INPUT,
    MSG_REQUEST_IDR, MSG_SCENE_OVERLAY, MSG_SESSION_EVENT, MSG_STEREO_FRAME, PROTOCOL_VERSION,
    PoseInputData, ProtocolError, SceneOverlayPacket, ServerMessage, StereoFramePacket,
};

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_bytes<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        if self.data.len().saturating_sub(self.pos) < N {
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
        if self.data.len().saturating_sub(self.pos) < len {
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
        MSG_POSE_INPUT => {
            let pose = PoseInputData {
                generation: r.read_u32()?,
                pose_seq: r.read_u32()?,
                timestamp_us: r.read_u64()?,
                mode_ar: r.read_u8()? != 0,
                head_pos: r.read_vec3()?,
                head_rot: r.read_vec4()?,
                eyes: [r.read_eye()?, r.read_eye()?],
                hands: [r.read_hand()?, r.read_hand()?],
                reference_reset_seq: r.read_u32()?,
            };
            if !pose.is_valid() {
                return Err(ProtocolError::InvalidPayload);
            }
            Ok(ClientMessage::PoseInput(Box::new(pose)))
        }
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
