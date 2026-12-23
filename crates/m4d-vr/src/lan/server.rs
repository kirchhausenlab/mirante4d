use crate::lan::assets::lookup_receiver_asset;
use crate::lan::protocol::{ServerMessage, encode_server_message};
pub use crate::lan::security::LanEvent;
use crate::lan::security::{
    ConnLimiter, InboundQueue, PinThrottle, new_pre_auth_limiter, new_unauth_ws_limiter,
};
use crate::lan::tls::{collect_lan_ips, load_or_create_tls_config, primary_lan_ip_for};
use crate::lan::ws_session::run_ws_session;
use crossbeam_channel::Sender;
use qrcode::{Color, QrCode};
use rand::Rng;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_CONCURRENT_CONNS: usize = 16;
const MAX_HTTP_HEAD_BYTES: usize = 8192;

pub type WakeupCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone)]
pub struct PairingInfo {
    pub url: String,
    pub pin: String,
    pub port: u16,
    pub host_ip: IpAddr,
    pub qr_matrix: Vec<Vec<bool>>,
}

pub fn format_pairing_url(host_ip: IpAddr, port: u16, pin: &str) -> String {
    match host_ip {
        IpAddr::V4(v4) => format!("https://{v4}:{port}/?pin={pin}"),
        IpAddr::V6(v6) => format!("https://[{v6}]:{port}/?pin={pin}"),
    }
}

pub(crate) struct ActiveSession {
    pub generation: u32,
    pub stop: Arc<AtomicBool>,
    pub out_tx: Sender<Vec<u8>>,
    pub ctrl_tx: Sender<Vec<u8>>,
    pub overlay_slot: Arc<Mutex<Option<Vec<u8>>>>,
}

pub(crate) struct SessionSlot {
    pub next_gen: u32,
    pub current: Option<ActiveSession>,
}

pub(crate) struct ServerShared {
    pub tls_cfg: Arc<ServerConfig>,
    pub expected_pin: String,
    pub shutdown: Arc<AtomicBool>,
    pub inbound: Arc<InboundQueue>,
    pub pin_throttle: Arc<PinThrottle>,
    pub pre_auth_limiter: Arc<ConnLimiter>,
    pub unauth_limiter: Arc<ConnLimiter>,
    pub session_slot: Arc<Mutex<SessionSlot>>,
    pub active_gen: Arc<AtomicU32>,
    pub active_conns: Arc<AtomicUsize>,
    pub wakeup: Option<WakeupCallback>,
}

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct LanServer {
    pairing: PairingInfo,
    shutdown: Arc<AtomicBool>,
    inbound: Arc<InboundQueue>,
    session_slot: Arc<Mutex<SessionSlot>>,
    active_generation: Arc<AtomicU32>,
    accept_handle: Option<JoinHandle<()>>,
}

impl LanServer {
    pub fn bind(bind_addr: SocketAddr, wakeup: Option<WakeupCallback>) -> Result<Self, String> {
        let listener =
            TcpListener::bind(bind_addr).map_err(|e| format!("bind {bind_addr} failed: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("set_nonblocking failed: {e}"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("local_addr failed: {e}"))?;
        let port = local_addr.port();

        let host_ip = if bind_addr.ip().is_unspecified() {
            primary_lan_ip_for(bind_addr.is_ipv6())
        } else {
            bind_addr.ip()
        };
        let mut ips = collect_lan_ips();
        if !ips.contains(&host_ip) {
            ips.push(host_ip);
            ips.sort();
        }
        let tls_cfg = load_or_create_tls_config(&ips)?;

        let pin_num: u32 = rand::rng().random_range(100_000..=999_999);
        let pin = format!("{pin_num:06}");
        let url = format_pairing_url(host_ip, port, &pin);
        let qr_matrix = build_qr_matrix(&url);
        let pairing = PairingInfo {
            url,
            pin: pin.clone(),
            port,
            host_ip,
            qr_matrix,
        };

        let shutdown = Arc::new(AtomicBool::new(false));
        let inbound = Arc::new(InboundQueue::new());
        let session_slot = Arc::new(Mutex::new(SessionSlot {
            next_gen: 0,
            current: None,
        }));
        let active_generation = Arc::new(AtomicU32::new(0));

        let shared = Arc::new(ServerShared {
            tls_cfg,
            expected_pin: pin,
            shutdown: Arc::clone(&shutdown),
            inbound: Arc::clone(&inbound),
            pin_throttle: Arc::new(PinThrottle::new()),
            pre_auth_limiter: new_pre_auth_limiter(),
            unauth_limiter: new_unauth_ws_limiter(),
            session_slot: Arc::clone(&session_slot),
            active_gen: Arc::clone(&active_generation),
            active_conns: Arc::new(AtomicUsize::new(0)),
            wakeup,
        });
        let accept_handle = thread::Builder::new()
            .name("m4d-vr-accept".to_string())
            .spawn(move || {
                accept_loop(listener, shared);
            })
            .map_err(|e| format!("spawn vr accept thread failed: {e}"))?;

        Ok(Self {
            pairing,
            shutdown,
            inbound,
            session_slot,
            active_generation,
            accept_handle: Some(accept_handle),
        })
    }

    pub fn pairing(&self) -> &PairingInfo {
        &self.pairing
    }

    pub fn active_generation(&self) -> u32 {
        self.active_generation.load(Ordering::Acquire)
    }

    pub fn drain_events(&self) -> Vec<LanEvent> {
        self.inbound.drain()
    }

    pub fn send_for_generation(&self, generation: u32, msg: &ServerMessage) -> bool {
        if generation == 0 {
            return false;
        }
        let bytes = encode_server_message(msg);
        if let Ok(guard) = self.session_slot.lock()
            && let Some(active) = guard.current.as_ref()
            && active.generation == generation
        {
            return match msg {
                ServerMessage::ControlCommand { .. } => active.ctrl_tx.try_send(bytes).is_ok(),
                ServerMessage::SceneOverlay(_) => {
                    if let Ok(mut slot) = active.overlay_slot.lock() {
                        *slot = Some(bytes);
                        true
                    } else {
                        false
                    }
                }
                _ => active.out_tx.try_send(bytes).is_ok(),
            };
        }
        false
    }

    pub fn send(&self, msg: &ServerMessage) -> bool {
        let gen_id = self.active_generation();
        self.send_for_generation(gen_id, msg)
    }

    pub fn send_control_to_active(&self, kind: u8) -> bool {
        if let Ok(guard) = self.session_slot.lock()
            && let Some(active) = guard.current.as_ref()
        {
            let bytes = encode_server_message(&ServerMessage::ControlCommand {
                generation: active.generation,
                kind,
            });
            return active.ctrl_tx.try_send(bytes).is_ok();
        }
        false
    }
}

impl Drop for LanServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Ok(mut guard) = self.session_slot.lock()
            && let Some(active) = guard.current.take()
        {
            self.active_generation.store(0, Ordering::Release);
            active.stop.store(true, Ordering::Release);
        }
        if let Some(handle) = self.accept_handle.take() {
            let _ = handle.join();
        }
    }
}

fn build_qr_matrix(text: &str) -> Vec<Vec<bool>> {
    let Ok(code) = QrCode::new(text.as_bytes()) else {
        return Vec::new();
    };
    let w = code.width();
    let mut rows = vec![vec![false; w]; w];
    for (y, row) in rows.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            *cell = code[(x, y)] == Color::Dark;
        }
    }
    rows
}

fn accept_loop(listener: TcpListener, shared: Arc<ServerShared>) {
    while !shared.shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let peer_ip = peer.ip();
                let Some(pre_auth_guard) = shared.pre_auth_limiter.try_acquire(peer_ip) else {
                    drop(stream);
                    continue;
                };
                let prev = shared.active_conns.fetch_add(1, Ordering::AcqRel);
                if prev >= MAX_CONCURRENT_CONNS {
                    shared.active_conns.fetch_sub(1, Ordering::AcqRel);
                    drop(pre_auth_guard);
                    drop(stream);
                    continue;
                }
                let guard = ConnGuard(Arc::clone(&shared.active_conns));
                let shared_c = Arc::clone(&shared);
                if thread::Builder::new()
                    .name("m4d-vr-conn".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        handle_accepted_stream(stream, peer_ip, pre_auth_guard, shared_c);
                    })
                    .is_err()
                {
                    continue;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(25));
            }
        }
    }

    if let Ok(mut guard) = shared.session_slot.lock()
        && let Some(active) = guard.current.take()
    {
        shared.active_gen.store(0, Ordering::Release);
        active.stop.store(true, Ordering::Release);
    }
    let deadline = Instant::now() + Duration::from_millis(150);
    while shared.active_conns.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
}

fn handle_accepted_stream(
    stream: TcpStream,
    peer_ip: IpAddr,
    pre_auth_guard: crate::lan::security::ConnLimitGuard,
    shared: Arc<ServerShared>,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let Ok(conn) = ServerConnection::new(Arc::clone(&shared.tls_cfg)) else {
        return;
    };
    let mut tls = StreamOwned::new(conn, stream);
    let Ok(head) = read_http_head(&mut tls, &shared.shutdown) else {
        return;
    };
    if is_websocket_upgrade(&head) {
        let Some(unauth_guard) = shared.unauth_limiter.try_acquire(peer_ip) else {
            let resp = "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 17\r\nConnection: close\r\n\r\nToo Many Requests";
            let _ = tls.write_all(resp.as_bytes());
            let _ = tls.flush();
            return;
        };
        run_ws_session(tls, head, peer_ip, unauth_guard, pre_auth_guard, shared);
    } else {
        serve_http_asset(&mut tls, &head);
    }
}

fn read_http_head(stream: &mut impl Read, shutdown: &AtomicBool) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    while buf.len() < MAX_HTTP_HEAD_BYTES {
        if shutdown.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "header timeout"));
        }
        let max_read = (MAX_HTTP_HEAD_BYTES - buf.len()).min(tmp.len());
        match stream.read(&mut tmp[..max_read]) {
            Ok(0) => {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof"));
            }
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    return Ok(buf);
                }
            }
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "header too large",
    ))
}

fn is_websocket_upgrade(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(head);
    text.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("upgrade:") && lower.contains("websocket")
    })
}

fn serve_http_asset(stream: &mut impl Write, head: &[u8]) {
    let text = String::from_utf8_lossy(head);
    let path = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");
    if let Some(asset) = lookup_receiver_asset(path) {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            asset.content_type,
            asset.body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(asset.body);
        let _ = stream.flush();
    } else {
        let resp =
            "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found";
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
    }
}
