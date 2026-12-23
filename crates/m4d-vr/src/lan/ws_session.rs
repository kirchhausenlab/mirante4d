use crate::lan::protocol::{
    ClientMessage, ServerMessage, decode_client_message, encode_server_message,
};
use crate::lan::security::UnauthGuard;
use crate::lan::server::{ActiveSession, ServerShared};
use crossbeam_channel::bounded;
use rustls::{ServerConnection, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;
use tungstenite::protocol::WebSocketConfig;

const PAIR_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_WS_MESSAGE_BYTES: usize = 4096;

struct PrefixedStream<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: Read> Read for PrefixedStream<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.prefix.len() {
            let n = (self.prefix.len() - self.pos).min(buf.len());
            buf[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.inner.read(buf)
    }
}

impl<S: Write> Write for PrefixedStream<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn reject_pair_and_close(
    ws: &mut tungstenite::WebSocket<PrefixedStream<StreamOwned<ServerConnection, TcpStream>>>,
) {
    let resp = ServerMessage::PairResponse {
        accepted: false,
        generation: 0,
        config_json: "{}".to_string(),
    };
    let _ = ws.send(Message::Binary(encode_server_message(&resp).into()));
}

fn client_message_generation(msg: &ClientMessage) -> Option<u32> {
    match msg {
        ClientMessage::PoseInput(p) => Some(p.generation),
        ClientMessage::FrameAck { generation, .. }
        | ClientMessage::RequestIdr { generation, .. }
        | ClientMessage::SessionEvent { generation, .. } => Some(*generation),
        ClientMessage::PairRequest { .. } => None,
    }
}

pub(crate) fn run_ws_session(
    tls: StreamOwned<ServerConnection, TcpStream>,
    head: Vec<u8>,
    peer_ip: IpAddr,
    unauth_guard: UnauthGuard,
    pre_auth_guard: UnauthGuard,
    shared: Arc<ServerShared>,
) {
    let prefixed = PrefixedStream {
        prefix: head,
        pos: 0,
        inner: tls,
    };
    let ws_cfg = WebSocketConfig::default()
        .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WS_MESSAGE_BYTES))
        .read_buffer_size(MAX_WS_MESSAGE_BYTES);
    let Ok(mut ws) = tungstenite::accept_with_config(prefixed, Some(ws_cfg)) else {
        return;
    };
    let _ = ws
        .get_mut()
        .inner
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(2)));

    let session_stop = Arc::new(AtomicBool::new(false));
    let connected_at = Instant::now();
    let mut paired_gen: Option<u32> = None;
    let mut unauth_guard = Some(unauth_guard);
    let mut pre_auth_guard = Some(pre_auth_guard);
    let mut ws_broken = false;
    let (out_tx, out_rx) = bounded::<Vec<u8>>(8);
    let (ctrl_tx, ctrl_rx) = bounded::<Vec<u8>>(16);
    let overlay_slot: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));

    while !shared.shutdown.load(Ordering::Acquire) && !session_stop.load(Ordering::Acquire) {
        if paired_gen.is_none() && connected_at.elapsed() >= PAIR_TIMEOUT {
            break;
        }
        if let Ok(payload) = ctrl_rx.try_recv()
            && ws.send(Message::Binary(payload.into())).is_err()
        {
            ws_broken = true;
            session_stop.store(true, Ordering::Release);
            break;
        }
        if let Some(overlay_bytes) = overlay_slot.lock().ok().and_then(|mut slot| slot.take())
            && ws.send(Message::Binary(overlay_bytes.into())).is_err()
        {
            ws_broken = true;
            session_stop.store(true, Ordering::Release);
            break;
        }
        if let Ok(payload) = out_rx.try_recv()
            && ws.send(Message::Binary(payload.into())).is_err()
        {
            ws_broken = true;
            session_stop.store(true, Ordering::Release);
            break;
        }
        if ws_broken
            || shared.shutdown.load(Ordering::Acquire)
            || session_stop.load(Ordering::Acquire)
        {
            break;
        }
        match ws.read() {
            Ok(Message::Binary(data)) => match decode_client_message(&data) {
                Ok(ClientMessage::PairRequest {
                    pin,
                    supports_h264,
                    supports_hevc,
                    supports_ar,
                }) => {
                    if paired_gen.is_none()
                        && !shared.pin_throttle.check_allowed(peer_ip, Instant::now())
                    {
                        reject_pair_and_close(&mut ws);
                        break;
                    }
                    let accepted = constant_time_eq(pin.as_slice(), shared.expected_pin.as_bytes());
                    if !accepted {
                        shared.pin_throttle.record_failure(peer_ip, Instant::now());
                        reject_pair_and_close(&mut ws);
                        break;
                    }
                    shared.pin_throttle.record_success(peer_ip);
                    drop(unauth_guard.take());
                    drop(pre_auth_guard.take());
                    if let Some(existing_gen) = paired_gen {
                        if shared.shutdown.load(Ordering::Acquire)
                            || session_stop.load(Ordering::Acquire)
                        {
                            break;
                        }
                        let resp = ServerMessage::PairResponse {
                            accepted: true,
                            generation: existing_gen,
                            config_json: "{}".to_string(),
                        };
                        if ws
                            .send(Message::Binary(encode_server_message(&resp).into()))
                            .is_err()
                        {
                            ws_broken = true;
                            break;
                        }
                        continue;
                    }
                    let gen_id = {
                        let Ok(mut slot) = shared.session_slot.lock() else {
                            break;
                        };
                        if shared.shutdown.load(Ordering::Acquire)
                            || session_stop.load(Ordering::Acquire)
                        {
                            break;
                        }
                        slot.next_gen = slot.next_gen.wrapping_add(1).max(1);
                        let gen_id = slot.next_gen;
                        if let Some(prev) = slot.current.replace(ActiveSession {
                            generation: gen_id,
                            stop: Arc::clone(&session_stop),
                            out_tx: out_tx.clone(),
                            ctrl_tx: ctrl_tx.clone(),
                            overlay_slot: Arc::clone(&overlay_slot),
                        }) {
                            prev.stop.store(true, Ordering::Release);
                        }
                        shared.active_gen.store(gen_id, Ordering::Release);
                        shared.inbound.push_paired(
                            gen_id,
                            supports_h264,
                            supports_hevc,
                            supports_ar,
                        );
                        gen_id
                    };
                    paired_gen = Some(gen_id);
                    if let Some(ref w) = shared.wakeup {
                        w();
                    }
                    let resp = ServerMessage::PairResponse {
                        accepted: true,
                        generation: gen_id,
                        config_json: "{}".to_string(),
                    };
                    if ws
                        .send(Message::Binary(encode_server_message(&resp).into()))
                        .is_err()
                    {
                        ws_broken = true;
                        break;
                    }
                }
                Ok(other) => {
                    if let Some(gen_id) = paired_gen
                        && client_message_generation(&other) == Some(gen_id)
                    {
                        match other {
                            ClientMessage::PoseInput(p) => {
                                shared.inbound.push_pose(p);
                            }
                            ClientMessage::FrameAck {
                                generation,
                                frame_seq,
                                shown_timepoint,
                                shown_placement_seq,
                                menu_seq,
                            } => {
                                shared.inbound.push_ack(
                                    generation,
                                    frame_seq,
                                    shown_timepoint,
                                    shown_placement_seq,
                                    menu_seq,
                                );
                            }
                            ClientMessage::RequestIdr { generation, reason } => {
                                shared.inbound.push_idr(generation, reason);
                            }
                            ClientMessage::SessionEvent { generation, kind } => {
                                if !shared.inbound.push_session_event(generation, kind) {
                                    ws_broken = true;
                                    break;
                                }
                            }
                            ClientMessage::PairRequest { .. } => {}
                        }
                        if let Some(ref w) = shared.wakeup {
                            w();
                        }
                    }
                }
                Err(_) => {
                    if paired_gen.is_none() {
                        ws_broken = true;
                        break;
                    }
                }
            },
            Ok(Message::Close(_)) => {
                ws_broken = true;
                break;
            }
            Ok(Message::Ping(p)) => {
                if ws.send(Message::Pong(p)).is_err() {
                    ws_broken = true;
                    break;
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
            }
            Err(_) => {
                ws_broken = true;
                break;
            }
        }
    }

    if !ws_broken {
        if shared.shutdown.load(Ordering::Acquire) {
            while let Ok(payload) = ctrl_rx.try_recv() {
                if ws.send(Message::Binary(payload.into())).is_err() {
                    break;
                }
            }
        }
        let _ = ws.close(None);
        let _ = ws.flush();
    }

    if let Some(gen_id) = paired_gen {
        if let Ok(mut slot) = shared.session_slot.lock() {
            if slot
                .current
                .as_ref()
                .is_some_and(|active| active.generation == gen_id)
            {
                slot.current = None;
                shared.active_gen.store(0, Ordering::Release);
            }
            shared.inbound.push_disconnected(gen_id);
        }
        if let Some(ref w) = shared.wakeup {
            w();
        }
    }
}
