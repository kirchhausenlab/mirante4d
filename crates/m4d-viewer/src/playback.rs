use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackDirection {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackPreference {
    Cadence,
    Quality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackPhase {
    #[default]
    Stopped,
    Preparing,
    Advancing,
    Delayed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParkedPlayback {
    pub fps: f64,
    pub looping: bool,
    pub direction: PlaybackDirection,
    pub preference: PlaybackPreference,
    pub prefetch_depth: u32,
}

#[derive(Debug, Clone)]
pub struct PlaybackController {
    phase: PlaybackPhase,
    fps: f64,
    looping: bool,
    direction: PlaybackDirection,
    preference: PlaybackPreference,
    prefetch_depth: u32,
    next_deadline: Option<Instant>,
}

impl Default for PlaybackController {
    fn default() -> Self {
        Self {
            phase: PlaybackPhase::Stopped,
            fps: 15.0,
            looping: true,
            direction: PlaybackDirection::Forward,
            preference: PlaybackPreference::Cadence,
            prefetch_depth: 3,
            next_deadline: None,
        }
    }
}

impl PlaybackController {
    pub fn park(&self) -> ParkedPlayback {
        ParkedPlayback {
            fps: self.fps,
            looping: self.looping,
            direction: self.direction,
            preference: self.preference,
            prefetch_depth: self.prefetch_depth,
        }
    }

    pub fn from_parked(parked: ParkedPlayback) -> Self {
        Self {
            phase: PlaybackPhase::Stopped,
            fps: parked.fps,
            looping: parked.looping,
            direction: parked.direction,
            preference: parked.preference,
            prefetch_depth: parked.prefetch_depth,
            next_deadline: None,
        }
    }

    pub fn phase(&self) -> PlaybackPhase {
        self.phase
    }

    pub fn is_playing(&self) -> bool {
        self.phase != PlaybackPhase::Stopped
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn direction(&self) -> PlaybackDirection {
        self.direction
    }

    pub fn preference(&self) -> PlaybackPreference {
        self.preference
    }

    pub fn cache_ahead(&self) -> u32 {
        self.prefetch_depth
    }

    pub fn interval(&self) -> Duration {
        let safe_fps = if self.fps.is_finite() {
            self.fps.clamp(1.0, 120.0)
        } else {
            10.0
        };
        Duration::from_secs_f64(1.0 / safe_fps)
    }

    pub fn set_fps(&mut self, fps: f64, _current_frame: u32, now: Instant) {
        if !fps.is_finite() {
            return;
        }
        self.fps = fps.clamp(1.0, 120.0);
        if self.phase == PlaybackPhase::Advancing {
            self.next_deadline = Some(now + self.interval());
        }
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn set_direction(
        &mut self,
        direction: PlaybackDirection,
        _current_frame: u32,
        _now: Instant,
    ) {
        if self.direction != direction {
            self.direction = direction;
            self.reprepare();
        }
    }

    pub fn toggle_direction(&mut self, current_frame: u32, now: Instant) {
        let next = match self.direction {
            PlaybackDirection::Forward => PlaybackDirection::Reverse,
            PlaybackDirection::Reverse => PlaybackDirection::Forward,
        };
        self.set_direction(next, current_frame, now);
    }

    pub fn set_preference(&mut self, preference: PlaybackPreference) {
        if self.preference != preference {
            self.preference = preference;
            self.reprepare();
        }
    }

    pub fn set_cache_ahead(&mut self, depth: u32) {
        let clamped = depth.clamp(1, 10);
        if self.prefetch_depth != clamped {
            self.prefetch_depth = clamped;
            self.reprepare();
        }
    }

    pub fn play(&mut self, _current_frame: u32, _now: Instant) {
        self.phase = PlaybackPhase::Preparing;
        self.next_deadline = None;
    }

    pub fn pause(&mut self) {
        self.phase = PlaybackPhase::Stopped;
        self.next_deadline = None;
    }

    pub fn reprepare(&mut self) {
        if self.is_playing() {
            self.phase = PlaybackPhase::Preparing;
            self.next_deadline = None;
        }
    }

    pub fn toggle(&mut self, current_frame: u32, now: Instant) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play(current_frame, now);
        }
    }

    pub fn on_manual_seek(&mut self, _new_frame: u32, _now: Instant) {
        self.reprepare();
    }

    pub fn next_timepoint(&self, current_t: u32, timepoint_count: u32) -> Option<u32> {
        if timepoint_count <= 1 {
            return None;
        }
        let n = i64::from(timepoint_count);
        let step = match self.direction {
            PlaybackDirection::Forward => 1i64,
            PlaybackDirection::Reverse => -1i64,
        };
        let raw = i64::from(current_t) + step;
        if self.looping {
            Some(raw.rem_euclid(n) as u32)
        } else if raw >= 0 && raw < n {
            Some(raw as u32)
        } else {
            None
        }
    }

    pub fn advance_ready(
        &mut self,
        current_t: u32,
        timepoint_count: u32,
        now: Instant,
        horizon_ready: bool,
        next_ready: bool,
    ) -> Option<u32> {
        if self.phase == PlaybackPhase::Stopped {
            return None;
        }
        if timepoint_count <= 1 {
            self.pause();
            return None;
        }
        let interval = self.interval();
        match self.phase {
            PlaybackPhase::Stopped => None,
            PlaybackPhase::Preparing => {
                if horizon_ready {
                    self.phase = PlaybackPhase::Advancing;
                    self.next_deadline = Some(now + interval);
                }
                None
            }
            PlaybackPhase::Advancing => {
                let Some(next_t) = self.next_timepoint(current_t, timepoint_count) else {
                    self.pause();
                    return None;
                };
                let deadline = *self.next_deadline.get_or_insert(now + interval);
                if now < deadline {
                    return None;
                }
                if next_ready {
                    self.next_deadline = Some(now + interval);
                    Some(next_t)
                } else {
                    self.phase = PlaybackPhase::Delayed;
                    None
                }
            }
            PlaybackPhase::Delayed => {
                let Some(next_t) = self.next_timepoint(current_t, timepoint_count) else {
                    self.pause();
                    return None;
                };
                if next_ready {
                    self.phase = PlaybackPhase::Advancing;
                    self.next_deadline = Some(now + interval);
                    Some(next_t)
                } else {
                    None
                }
            }
        }
    }

    pub fn next_frame_wait(&self, now: Instant) -> Option<Duration> {
        match self.phase {
            PlaybackPhase::Stopped => None,
            PlaybackPhase::Preparing | PlaybackPhase::Delayed => Some(Duration::from_millis(4)),
            PlaybackPhase::Advancing => {
                let deadline = self.next_deadline?;
                Some(
                    deadline
                        .saturating_duration_since(now)
                        .max(Duration::from_millis(1)),
                )
            }
        }
    }

    pub fn prefetch_timepoints(&self, current_t: u32, timepoint_count: u32) -> Vec<u32> {
        if !self.is_playing() || timepoint_count <= 1 {
            return Vec::new();
        }
        let n = i64::from(timepoint_count);
        let step = match self.direction {
            PlaybackDirection::Forward => 1i64,
            PlaybackDirection::Reverse => -1i64,
        };
        let mut out = Vec::with_capacity(self.prefetch_depth as usize);
        for d in 1..=self.prefetch_depth {
            let raw = i64::from(current_t) + step * i64::from(d);
            let next = if self.looping {
                raw.rem_euclid(n) as u32
            } else if raw >= 0 && raw < n {
                raw as u32
            } else {
                break;
            };
            if next != current_t && !out.contains(&next) {
                out.push(next);
            }
        }
        out
    }
}
