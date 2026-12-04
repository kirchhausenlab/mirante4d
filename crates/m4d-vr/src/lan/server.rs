use crate::lan::assets::lookup_receiver_asset;
use crate::lan::protocol::{
    ClientMessage, ServerMessage, decode_client_message, encode_server_message,
};
use crate::lan::tls::{collect_lan_ips, load_or_create_tls_config, primary_lan_ip};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use qrcode::{Color, QrCode};
use rand::Rng;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tungstenite::Message;

const MAX_CONCURRENT_CONNS: usize = 16;
const PAIR_TIMEOUT: Duration = Duration::from_secs(5);
const BAD_PIN_DELAY: Duration = Duration::from_millis(500);

pub type WakeupCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone)]
pub struct PairingInfo {
    pub url: String,
    pub pin: String,
    pub port: u16,
    pub host_ip: IpAddr,
    pub qr_matrix: Vec<Vec<bool>>,
}

#[derive(Debug)]
pub enum LanEvent {
    ClientPaired {
        generation: u32,
        supports_h264: bool,
        supports_hevc: bool,
        supports_ar: bool,
    },
    ClientDisconnected {
        generation: u32,
    },
    Message(ClientMessage),
}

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

struct ServerShared {
    tls_cfg: Arc<ServerConfig>,
    expected_pin: String,
    shutdown: Arc<AtomicBool>,
    event_tx: Sender<LanEvent>,
    outbound_slot: Arc<Mutex<Option<Sender<Vec<u8>>>>>,
    active_gen: Arc<AtomicU32>,
    active_conns: Arc<AtomicUsize>,
    wakeup: Option<WakeupCallback>,
}

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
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

pub struct LanServer {
    pairing: PairingInfo,
    shutdown: Arc<AtomicBool>,
    event_rx: Receiver<LanEvent>,
    outbound_slot: Arc<Mutex<Option<Sender<Vec<u8>>>>>,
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

        let ips = collect_lan_ips();
        let tls_cfg = load_or_create_tls_config(&ips)?;
        let host_ip = if bind_addr.ip().is_loopback() {
            bind_addr.ip()
        } else {
            primary_lan_ip()
        };

        let pin_num: u32 = rand::rng().random_range(100_000..=999_999);
        let pin = format!("{pin_num:06}");
        let url = format!("https://{host_ip}:{port}/?pin={pin}");
        let qr_matrix = build_qr_matrix(&url);
        let pairing = PairingInfo {
            url,
            pin: pin.clone(),
            port,
            host_ip,
            qr_matrix,
        };

        let shutdown = Arc::new(AtomicBool::new(false));
        let (event_tx, event_rx) = unbounded();
        let outbound_slot: Arc<Mutex<Option<Sender<Vec<u8>>>>> = Arc::new(Mutex::new(None));
        let active_generation = Arc::new(AtomicU32::new(0));

        let shared = Arc::new(ServerShared {
            tls_cfg,
            expected_pin: pin,
            shutdown: Arc::clone(&shutdown),
            event_tx,
            outbound_slot: Arc::clone(&outbound_slot),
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
            event_rx,
            outbound_slot,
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
        let mut out = Vec::new();
        while let Ok(ev) = self.event_rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn send(&self, msg: &ServerMessage) -> bool {
        let bytes = encode_server_message(msg);
        if let Ok(guard) = self.outbound_slot.lock()
            && let Some(tx) = guard.as_ref()
        {
            return tx.try_send(bytes).is_ok();
        }
        false
    }
}

impl Drop for LanServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Ok(mut guard) = self.outbound_slot.lock() {
            *guard = None;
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

type ActiveWsSlot = Arc<Mutex<Option<Arc<AtomicBool>>>>;

fn accept_loop(listener: TcpListener, shared: Arc<ServerShared>) {
    let active_ws: ActiveWsSlot = Arc::new(Mutex::new(None));

    while !shared.shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let prev = shared.active_conns.fetch_add(1, Ordering::AcqRel);
                if prev >= MAX_CONCURRENT_CONNS {
                    shared.active_conns.fetch_sub(1, Ordering::AcqRel);
                    drop(stream);
                    continue;
                }
                let guard = ConnGuard(Arc::clone(&shared.active_conns));
                let shared_c = Arc::clone(&shared);
                let active_c = Arc::clone(&active_ws);
                if thread::Builder::new()
                    .name("m4d-vr-conn".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        handle_accepted_stream(stream, shared_c, active_c);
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

    if let Ok(mut guard) = active_ws.lock()
        && let Some(stop) = guard.take()
    {
        stop.store(true, Ordering::Release);
        if let Ok(mut g) = shared.outbound_slot.lock() {
            *g = None;
        }
    }
}

fn handle_accepted_stream(stream: TcpStream, shared: Arc<ServerShared>, active_ws: ActiveWsSlot) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let Ok(conn) = ServerConnection::new(Arc::clone(&shared.tls_cfg)) else {
        return;
    };
    let mut tls = StreamOwned::new(conn, stream);
    let Ok(head) = read_http_head(&mut tls) else {
        return;
    };
    if is_websocket_upgrade(&head) {
        run_ws_session(tls, head, active_ws, shared);
    } else {
        serve_http_asset(&mut tls, &head);
    }
}

fn read_http_head(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    while buf.len() < 8192 {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            return Ok(buf);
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

fn run_ws_session(
    tls: StreamOwned<ServerConnection, TcpStream>,
    head: Vec<u8>,
    active_ws: ActiveWsSlot,
    shared: Arc<ServerShared>,
) {
    let prefixed = PrefixedStream {
        prefix: head,
        pos: 0,
        inner: tls,
    };
    let Ok(mut ws) = tungstenite::accept(prefixed) else {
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
    let (out_tx, out_rx) = bounded::<Vec<u8>>(8);

    while !shared.shutdown.load(Ordering::Acquire) && !session_stop.load(Ordering::Acquire) {
        if paired_gen.is_none() && connected_at.elapsed() >= PAIR_TIMEOUT {
            break;
        }
        while let Ok(payload) = out_rx.try_recv() {
            if ws.send(Message::Binary(payload.into())).is_err() {
                session_stop.store(true, Ordering::Release);
                break;
            }
        }
        if session_stop.load(Ordering::Acquire) {
            break;
        }
        match ws.read() {
            Ok(Message::Binary(data)) => {
                if let Ok(msg) = decode_client_message(&data) {
                    match msg {
                        ClientMessage::PairRequest {
                            pin,
                            supports_h264,
                            supports_hevc,
                            supports_ar,
                        } => {
                            let accepted =
                                constant_time_eq(pin.as_slice(), shared.expected_pin.as_bytes());
                            if !accepted {
                                thread::sleep(BAD_PIN_DELAY);
                            }
                            let gen_id = if accepted {
                                if let Ok(mut active) = active_ws.lock()
                                    && let Some(prev_stop) =
                                        active.replace(Arc::clone(&session_stop))
                                {
                                    prev_stop.store(true, Ordering::Release);
                                }
                                shared.active_gen.fetch_add(1, Ordering::AcqRel) + 1
                            } else {
                                0
                            };
                            let resp = ServerMessage::PairResponse {
                                accepted,
                                generation: gen_id,
                                config_json: "{}".to_string(),
                            };
                            let _ = ws.send(Message::Binary(encode_server_message(&resp).into()));
                            if accepted {
                                paired_gen = Some(gen_id);
                                if let Ok(mut g) = shared.outbound_slot.lock() {
                                    *g = Some(out_tx.clone());
                                }
                                let _ = shared.event_tx.send(LanEvent::ClientPaired {
                                    generation: gen_id,
                                    supports_h264,
                                    supports_hevc,
                                    supports_ar,
                                });
                                if let Some(ref w) = shared.wakeup {
                                    w();
                                }
                            } else {
                                break;
                            }
                        }
                        other => {
                            if paired_gen.is_some() {
                                let _ = shared.event_tx.send(LanEvent::Message(other));
                                if let Some(ref w) = shared.wakeup {
                                    w();
                                }
                            }
                        }
                    }
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(Message::Ping(p)) => {
                let _ = ws.send(Message::Pong(p));
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
            }
            Err(_) => break,
        }
    }

    if let Some(gen_id) = paired_gen {
        if shared.active_gen.load(Ordering::Acquire) == gen_id
            && let Ok(mut g) = shared.outbound_slot.lock()
        {
            *g = None;
        }
        let _ = shared
            .event_tx
            .send(LanEvent::ClientDisconnected { generation: gen_id });
        if let Some(ref w) = shared.wakeup {
            w();
        }
    }
}
