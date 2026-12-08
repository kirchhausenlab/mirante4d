use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_IN_FLIGHT_FRAMES: usize = 2;
pub const MAX_IN_FLIGHT_MENU: usize = 1;
pub const FRAME_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(1500);
pub const MENU_MIN_UPLOAD_INTERVAL: Duration = Duration::from_millis(33);

#[derive(Debug)]
pub struct CreditPipeline {
    generation: u32,
    next_frame_seq: u32,
    next_menu_seq: u32,
    min_valid_frame_seq: u32,
    in_flight_frames: VecDeque<(u32, Instant)>,
    in_flight_menu: Option<(u32, Instant)>,
    last_menu_send: Option<Instant>,
    last_acked_frame: u32,
    shown_timepoint: Option<u32>,
    shown_placement_seq: u32,
    pending_idr: bool,
    watchdog_trips: u32,
}

impl Default for CreditPipeline {
    fn default() -> Self {
        Self::new(1)
    }
}

impl CreditPipeline {
    pub fn new(generation: u32) -> Self {
        Self {
            generation,
            next_frame_seq: 1,
            next_menu_seq: 1,
            min_valid_frame_seq: 1,
            in_flight_frames: VecDeque::with_capacity(MAX_IN_FLIGHT_FRAMES),
            in_flight_menu: None,
            last_menu_send: None,
            last_acked_frame: 0,
            shown_timepoint: None,
            shown_placement_seq: 0,
            pending_idr: true,
            watchdog_trips: 0,
        }
    }

    pub fn reset_generation(&mut self, generation: u32) {
        *self = Self::new(generation);
    }

    pub fn reset_in_flight(&mut self) {
        self.min_valid_frame_seq = self.next_frame_seq;
        self.in_flight_frames.clear();
        self.in_flight_menu = None;
        self.last_menu_send = None;
        self.shown_timepoint = None;
        self.pending_idr = true;
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    pub fn can_send_frame(&mut self, now: Instant) -> bool {
        self.check_watchdog(now);
        self.in_flight_frames.len() < MAX_IN_FLIGHT_FRAMES
    }

    pub fn acquire_frame_seq(&mut self, now: Instant) -> Option<u32> {
        if !self.can_send_frame(now) {
            return None;
        }
        let seq = self.next_frame_seq;
        self.next_frame_seq = self.next_frame_seq.wrapping_add(1).max(1);
        self.in_flight_frames.push_back((seq, now));
        Some(seq)
    }

    pub fn release_frame_seq(&mut self, seq: u32) {
        if let Some(pos) = self.in_flight_frames.iter().position(|(s, _)| *s == seq) {
            self.in_flight_frames.remove(pos);
        }
    }

    pub fn can_send_menu(&mut self, now: Instant) -> bool {
        self.check_watchdog(now);
        if self.in_flight_menu.is_some() {
            return false;
        }
        self.last_menu_send
            .is_none_or(|t| now.saturating_duration_since(t) >= MENU_MIN_UPLOAD_INTERVAL)
    }

    pub fn acquire_menu_seq(&mut self, now: Instant) -> Option<u32> {
        if !self.can_send_menu(now) {
            return None;
        }
        let seq = self.next_menu_seq;
        self.next_menu_seq = self.next_menu_seq.wrapping_add(1).max(1);
        self.in_flight_menu = Some((seq, now));
        self.last_menu_send = Some(now);
        Some(seq)
    }

    pub fn release_menu_seq(&mut self, seq: u32) {
        if let Some((pending_m, _)) = self.in_flight_menu
            && pending_m == seq
        {
            self.in_flight_menu = None;
            self.last_menu_send = None;
        }
    }

    pub fn on_ack(
        &mut self,
        generation: u32,
        frame_seq: u32,
        shown_timepoint: u32,
        shown_placement_seq: u32,
        menu_seq: u32,
    ) {
        if generation == 0 || generation != self.generation {
            return;
        }
        if frame_seq >= self.min_valid_frame_seq
            && frame_seq < self.next_frame_seq
            && frame_seq >= self.last_acked_frame
        {
            let is_newer = frame_seq > self.last_acked_frame;
            self.last_acked_frame = frame_seq;
            while let Some(&(seq, _)) = self.in_flight_frames.front() {
                if seq <= frame_seq {
                    self.in_flight_frames.pop_front();
                } else {
                    break;
                }
            }
            if is_newer || self.shown_timepoint.is_none() {
                self.shown_timepoint = Some(shown_timepoint);
                self.shown_placement_seq = shown_placement_seq;
            }
        }
        if let Some((pending_m, _)) = self.in_flight_menu
            && menu_seq >= pending_m
            && menu_seq < self.next_menu_seq
        {
            self.in_flight_menu = None;
        }
    }

    pub fn request_idr(&mut self) {
        self.pending_idr = true;
    }

    pub fn take_pending_idr(&mut self) -> bool {
        std::mem::take(&mut self.pending_idr)
    }

    pub fn check_watchdog(&mut self, now: Instant) -> bool {
        let mut tripped = false;
        if let Some(&(_, sent_at)) = self.in_flight_frames.front()
            && now.saturating_duration_since(sent_at) >= FRAME_WATCHDOG_TIMEOUT
        {
            self.in_flight_frames.clear();
            self.pending_idr = true;
            self.watchdog_trips = self.watchdog_trips.saturating_add(1);
            tripped = true;
        }
        if let Some((_, sent_at)) = self.in_flight_menu
            && now.saturating_duration_since(sent_at) >= FRAME_WATCHDOG_TIMEOUT
        {
            self.in_flight_menu = None;
        }
        tripped
    }

    pub fn in_flight_frames(&self) -> usize {
        self.in_flight_frames.len()
    }

    pub fn shown_timepoint(&self) -> Option<u32> {
        self.shown_timepoint
    }

    pub fn shown_placement_seq(&self) -> u32 {
        self.shown_placement_seq
    }

    pub fn watchdog_trips(&self) -> u32 {
        self.watchdog_trips
    }
}
