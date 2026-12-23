use super::protocol::{ClientMessage, IDR_REASON_CODEC_FALLBACK, PoseInputData};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_UNAUTH_WS_CONNS: usize = 4;
pub const MAX_UNAUTH_WS_PER_IP: usize = 2;
pub const MAX_PRE_AUTH_CONNS: usize = 8;
pub const MAX_PRE_AUTH_PER_IP: usize = 6;
pub const PIN_BASE_BACKOFF: Duration = Duration::from_millis(500);
pub const PIN_MAX_BACKOFF: Duration = Duration::from_secs(30);
pub const MAX_TRACKED_THROTTLE_IPS: usize = 256;
pub const MAX_PENDING_SESSION_EVENTS: usize = 64;
const THROTTLE_IDLE_PRUNE: Duration = Duration::from_secs(300);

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

struct PinThrottleEntry {
    failures: u32,
    blocked_until: Instant,
    last_seen: Instant,
}

#[derive(Default)]
pub struct PinThrottle {
    entries: Mutex<HashMap<IpAddr, PinThrottleEntry>>,
}

impl PinThrottle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn check_allowed(&self, ip: IpAddr, now: Instant) -> bool {
        let Ok(guard) = self.entries.lock() else {
            return false;
        };
        guard
            .get(&ip)
            .is_none_or(|entry| now >= entry.blocked_until)
    }

    pub fn record_failure(&self, ip: IpAddr, now: Instant) -> Duration {
        let Ok(mut guard) = self.entries.lock() else {
            return PIN_MAX_BACKOFF;
        };
        if !guard.contains_key(&ip) && guard.len() >= MAX_TRACKED_THROTTLE_IPS {
            guard.retain(|_, e| now.saturating_duration_since(e.last_seen) <= THROTTLE_IDLE_PRUNE);
            if guard.len() >= MAX_TRACKED_THROTTLE_IPS
                && let Some(oldest_ip) = guard
                    .iter()
                    .min_by_key(|(_, e)| e.last_seen)
                    .map(|(k, _)| *k)
            {
                guard.remove(&oldest_ip);
            }
        }
        let entry = guard.entry(ip).or_insert(PinThrottleEntry {
            failures: 0,
            blocked_until: now,
            last_seen: now,
        });
        entry.failures = entry.failures.saturating_add(1);
        let shift = entry.failures.saturating_sub(1).min(6);
        let backoff = PIN_BASE_BACKOFF
            .saturating_mul(1u32 << shift)
            .min(PIN_MAX_BACKOFF);
        entry.blocked_until = now + backoff;
        entry.last_seen = now;
        backoff
    }

    pub fn record_success(&self, ip: IpAddr) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.remove(&ip);
        }
    }

    pub fn tracked_ips(&self) -> usize {
        self.entries.lock().map(|g| g.len()).unwrap_or(0)
    }
}

#[derive(Default)]
struct LimiterState {
    total: usize,
    per_ip: HashMap<IpAddr, usize>,
}

pub struct ConnLimiter {
    max_total: usize,
    max_per_ip: usize,
    state: Mutex<LimiterState>,
}

pub struct ConnLimitGuard {
    limiter: Arc<ConnLimiter>,
    ip: IpAddr,
}

impl Drop for ConnLimitGuard {
    fn drop(&mut self) {
        if let Ok(mut state) = self.limiter.state.lock() {
            state.total = state.total.saturating_sub(1);
            if let Some(count) = state.per_ip.get_mut(&self.ip) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    state.per_ip.remove(&self.ip);
                }
            }
        }
    }
}

impl ConnLimiter {
    pub fn new(max_total: usize, max_per_ip: usize) -> Arc<Self> {
        Arc::new(Self {
            max_total,
            max_per_ip,
            state: Mutex::new(LimiterState::default()),
        })
    }

    pub fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<ConnLimitGuard> {
        let mut state = self.state.lock().ok()?;
        let ip_count = state.per_ip.get(&ip).copied().unwrap_or(0);
        if state.total >= self.max_total || ip_count >= self.max_per_ip {
            return None;
        }
        state.total += 1;
        state.per_ip.insert(ip, ip_count + 1);
        Some(ConnLimitGuard {
            limiter: Arc::clone(self),
            ip,
        })
    }
}

pub type UnauthLimiter = ConnLimiter;
pub type UnauthGuard = ConnLimitGuard;

pub fn new_unauth_ws_limiter() -> Arc<ConnLimiter> {
    ConnLimiter::new(MAX_UNAUTH_WS_CONNS, MAX_UNAUTH_WS_PER_IP)
}

pub fn new_pre_auth_limiter() -> Arc<ConnLimiter> {
    ConnLimiter::new(MAX_PRE_AUTH_CONNS, MAX_PRE_AUTH_PER_IP)
}

struct CoalescedAck {
    generation: u32,
    frame_seq: u32,
    shown_timepoint: u32,
    shown_placement_seq: u32,
    menu_seq: u32,
}

#[derive(Default)]
struct InboundState {
    events: VecDeque<LanEvent>,
    pending_session_events: usize,
    latest_pose: Option<Box<PoseInputData>>,
    latest_ack: Option<CoalescedAck>,
}

#[derive(Default)]
pub struct InboundQueue {
    state: Mutex<InboundState>,
}

impl InboundQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_paired(
        &self,
        generation: u32,
        supports_h264: bool,
        supports_hevc: bool,
        supports_ar: bool,
    ) {
        if let Ok(mut state) = self.state.lock() {
            state
                .events
                .retain(|ev| !matches!(ev, LanEvent::Message(_)));
            state.pending_session_events = 0;
            state.latest_pose = None;
            state.latest_ack = None;
            state.events.push_back(LanEvent::ClientPaired {
                generation,
                supports_h264,
                supports_hevc,
                supports_ar,
            });
        }
    }

    pub fn push_disconnected(&self, generation: u32) {
        if let Ok(mut state) = self.state.lock() {
            if state
                .latest_pose
                .as_ref()
                .is_some_and(|p| p.generation == generation)
            {
                state.latest_pose = None;
            }
            if state
                .latest_ack
                .as_ref()
                .is_some_and(|a| a.generation == generation)
            {
                state.latest_ack = None;
            }
            state
                .events
                .push_back(LanEvent::ClientDisconnected { generation });
        }
    }

    pub fn push_session_event(&self, generation: u32, kind: u8) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.pending_session_events >= MAX_PENDING_SESSION_EVENTS {
            return false;
        }
        if (1..=5).contains(&kind) {
            if state
                .latest_pose
                .as_ref()
                .is_some_and(|p| p.generation == generation)
            {
                state.latest_pose = None;
            }
            if state
                .latest_ack
                .as_ref()
                .is_some_and(|a| a.generation == generation)
            {
                state.latest_ack = None;
            }
        }
        state.pending_session_events += 1;
        state
            .events
            .push_back(LanEvent::Message(ClientMessage::SessionEvent {
                generation,
                kind,
            }));
        true
    }

    pub fn push_idr(&self, generation: u32, reason: u8) {
        if let Ok(mut state) = self.state.lock() {
            for ev in &mut state.events {
                if let LanEvent::Message(ClientMessage::RequestIdr {
                    generation: ev_gen,
                    reason: ev_reason,
                }) = ev
                    && *ev_gen == generation
                {
                    if reason == IDR_REASON_CODEC_FALLBACK {
                        *ev_reason = reason;
                    }
                    return;
                }
            }
            state
                .events
                .push_back(LanEvent::Message(ClientMessage::RequestIdr {
                    generation,
                    reason,
                }));
        }
    }

    pub fn push_pose(&self, pose: Box<PoseInputData>) {
        if let Ok(mut state) = self.state.lock() {
            state.latest_pose = Some(pose);
        }
    }

    pub fn push_ack(
        &self,
        generation: u32,
        frame_seq: u32,
        shown_timepoint: u32,
        shown_placement_seq: u32,
        menu_seq: u32,
    ) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(cur) = state.latest_ack.as_mut()
                && cur.generation == generation
            {
                if frame_seq > cur.frame_seq {
                    cur.frame_seq = frame_seq;
                    cur.shown_timepoint = shown_timepoint;
                    cur.shown_placement_seq = shown_placement_seq;
                }
                cur.menu_seq = cur.menu_seq.max(menu_seq);
            } else {
                state.latest_ack = Some(CoalescedAck {
                    generation,
                    frame_seq,
                    shown_timepoint,
                    shown_placement_seq,
                    menu_seq,
                });
            }
        }
    }

    pub fn drain(&self) -> Vec<LanEvent> {
        let Ok(mut state) = self.state.lock() else {
            return Vec::new();
        };
        let extra =
            usize::from(state.latest_ack.is_some()) + usize::from(state.latest_pose.is_some());
        let mut out = Vec::with_capacity(state.events.len() + extra);
        out.extend(state.events.drain(..));
        state.pending_session_events = 0;
        if let Some(ack) = state.latest_ack.take() {
            out.push(LanEvent::Message(ClientMessage::FrameAck {
                generation: ack.generation,
                frame_seq: ack.frame_seq,
                shown_timepoint: ack.shown_timepoint,
                shown_placement_seq: ack.shown_placement_seq,
                menu_seq: ack.menu_seq,
            }));
        }
        if let Some(pose) = state.latest_pose.take() {
            out.push(LanEvent::Message(ClientMessage::PoseInput(pose)));
        }
        out
    }
}
