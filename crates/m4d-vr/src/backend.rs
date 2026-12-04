use crate::lan::pipeline::CreditPipeline;
use crate::lan::protocol::{
    ClientMessage, ControllerSample, EyePoseFrustum, SceneOverlayPacket, ServerMessage,
    StereoFramePacket,
};
use crate::lan::server::{LanEvent, LanServer, PairingInfo, WakeupCallback};
use std::net::SocketAddr;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct VrClientCaps {
    pub supports_h264: bool,
    pub supports_hevc: bool,
    pub supports_ar: bool,
}

#[derive(Debug, Clone)]
pub struct VrPoseSnapshot {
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

#[derive(Debug, Clone)]
pub enum VrBackendEvent {
    Paired { generation: u32, caps: VrClientCaps },
    Disconnected { generation: u32 },
    Pose(Box<VrPoseSnapshot>),
    SessionEvent { generation: u32, kind: u8 },
    IdrRequested,
}

pub trait VrBackend {
    fn pairing_info(&self) -> Option<&PairingInfo>;
    fn active_generation(&self) -> u32;
    fn poll(&mut self, now: Instant) -> Vec<VrBackendEvent>;
    fn can_send_stereo(&mut self, now: Instant) -> bool;
    fn acquire_stereo_seq(&mut self, now: Instant) -> Option<u32>;
    fn release_stereo_seq(&mut self, seq: u32);
    fn request_idr(&mut self);
    fn take_pending_idr(&mut self) -> bool;
    fn send_stereo_frame(&mut self, packet: StereoFramePacket) -> bool;
    fn can_send_menu(&mut self, now: Instant) -> bool;
    fn acquire_menu_seq(&mut self, now: Instant) -> Option<u32>;
    fn send_menu_texture(
        &mut self,
        menu_seq: u32,
        width: u16,
        height: u16,
        zstd_rgba8: Vec<u8>,
    ) -> bool;
    fn send_overlay(&mut self, overlay: SceneOverlayPacket) -> bool;
    fn send_control(&mut self, kind: u8) -> bool;
    fn shown_timepoint(&self) -> Option<u32>;
    fn shown_placement_seq(&self) -> u32;
}

pub struct LanVrBackend {
    server: LanServer,
    pipeline: CreditPipeline,
}

impl LanVrBackend {
    pub fn bind(bind_addr: SocketAddr, wakeup: Option<WakeupCallback>) -> Result<Self, String> {
        let server = LanServer::bind(bind_addr, wakeup)?;
        Ok(Self {
            server,
            pipeline: CreditPipeline::new(0),
        })
    }
}

impl VrBackend for LanVrBackend {
    fn pairing_info(&self) -> Option<&PairingInfo> {
        Some(self.server.pairing())
    }

    fn active_generation(&self) -> u32 {
        self.server.active_generation()
    }

    fn poll(&mut self, now: Instant) -> Vec<VrBackendEvent> {
        let mut out = Vec::new();
        if self.pipeline.check_watchdog(now) {
            out.push(VrBackendEvent::IdrRequested);
        }
        for ev in self.server.drain_events() {
            match ev {
                LanEvent::ClientPaired {
                    generation,
                    supports_h264,
                    supports_hevc,
                    supports_ar,
                } => {
                    self.pipeline.reset_generation(generation);
                    out.push(VrBackendEvent::Paired {
                        generation,
                        caps: VrClientCaps {
                            supports_h264,
                            supports_hevc,
                            supports_ar,
                        },
                    });
                }
                LanEvent::ClientDisconnected { generation } => {
                    out.push(VrBackendEvent::Disconnected { generation });
                }
                LanEvent::Message(ClientMessage::PoseInput(p)) => {
                    out.push(VrBackendEvent::Pose(Box::new(VrPoseSnapshot {
                        generation: p.generation,
                        pose_seq: p.pose_seq,
                        timestamp_us: p.timestamp_us,
                        mode_ar: p.mode_ar,
                        head_pos: p.head_pos,
                        head_rot: p.head_rot,
                        eyes: p.eyes,
                        hands: p.hands,
                        reference_reset_seq: p.reference_reset_seq,
                    })));
                }
                LanEvent::Message(ClientMessage::FrameAck {
                    generation,
                    frame_seq,
                    shown_timepoint,
                    shown_placement_seq,
                    menu_seq,
                }) => {
                    self.pipeline.on_ack(
                        generation,
                        frame_seq,
                        shown_timepoint,
                        shown_placement_seq,
                        menu_seq,
                    );
                }
                LanEvent::Message(ClientMessage::RequestIdr { generation, .. }) => {
                    if generation == self.pipeline.generation() {
                        self.pipeline.request_idr();
                        out.push(VrBackendEvent::IdrRequested);
                    }
                }
                LanEvent::Message(ClientMessage::SessionEvent { generation, kind }) => {
                    out.push(VrBackendEvent::SessionEvent { generation, kind });
                }
                LanEvent::Message(ClientMessage::PairRequest { .. }) => {}
            }
        }
        out
    }

    fn can_send_stereo(&mut self, now: Instant) -> bool {
        self.pipeline.can_send_frame(now)
    }

    fn acquire_stereo_seq(&mut self, now: Instant) -> Option<u32> {
        self.pipeline.acquire_frame_seq(now)
    }

    fn release_stereo_seq(&mut self, seq: u32) {
        self.pipeline.release_frame_seq(seq);
    }

    fn request_idr(&mut self) {
        self.pipeline.request_idr();
    }

    fn take_pending_idr(&mut self) -> bool {
        self.pipeline.take_pending_idr()
    }

    fn send_stereo_frame(&mut self, packet: StereoFramePacket) -> bool {
        self.server.send(&ServerMessage::StereoFrame(packet))
    }

    fn can_send_menu(&mut self, now: Instant) -> bool {
        self.pipeline.can_send_menu(now)
    }

    fn acquire_menu_seq(&mut self, now: Instant) -> Option<u32> {
        self.pipeline.acquire_menu_seq(now)
    }

    fn send_menu_texture(
        &mut self,
        menu_seq: u32,
        width: u16,
        height: u16,
        zstd_rgba8: Vec<u8>,
    ) -> bool {
        self.server.send(&ServerMessage::MenuTexture {
            generation: self.pipeline.generation(),
            menu_seq,
            width,
            height,
            zstd_rgba8,
        })
    }

    fn send_overlay(&mut self, overlay: SceneOverlayPacket) -> bool {
        self.server.send(&ServerMessage::SceneOverlay(overlay))
    }

    fn send_control(&mut self, kind: u8) -> bool {
        self.server.send(&ServerMessage::ControlCommand {
            generation: self.pipeline.generation(),
            kind,
        })
    }

    fn shown_timepoint(&self) -> Option<u32> {
        self.pipeline.shown_timepoint()
    }

    fn shown_placement_seq(&self) -> u32 {
        self.pipeline.shown_placement_seq()
    }
}
