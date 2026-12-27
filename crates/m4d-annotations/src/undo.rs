use crate::labels::LabelChunkKey;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const DEFAULT_MAX_UNDO_STEPS: usize = 50;
pub const DEFAULT_MAX_UNDO_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct UndoClock {
    clock: Arc<AtomicU64>,
    last_new_edit_seq: Arc<AtomicU64>,
}

impl Default for UndoClock {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoClock {
    pub fn new() -> Self {
        Self {
            clock: Arc::new(AtomicU64::new(0)),
            last_new_edit_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn next_edit_seq(&self) -> u64 {
        let seq = self.clock.fetch_add(1, Ordering::AcqRel) + 1;
        self.last_new_edit_seq.fetch_max(seq, Ordering::AcqRel);
        seq
    }

    pub fn next_seq(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn last_new_edit_seq(&self) -> u64 {
        self.last_new_edit_seq.load(Ordering::Acquire)
    }

    pub fn is_redo_valid(&self, redo_seq: u64) -> bool {
        redo_seq > self.last_new_edit_seq()
    }
}

#[derive(Debug, Clone)]
pub struct ChunkDelta {
    pub key: LabelChunkKey,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

impl ChunkDelta {
    pub fn byte_len(&self) -> usize {
        self.before.as_ref().map_or(0, Vec::len) + self.after.as_ref().map_or(0, Vec::len)
    }
}

#[derive(Debug, Clone)]
pub struct SegUndoStep {
    pub label: String,
    pub deltas: Vec<ChunkDelta>,
    pub bytes: usize,
    pub undo_seq: u64,
    pub redo_seq: u64,
}

impl SegUndoStep {
    pub fn new(label: impl Into<String>, deltas: Vec<ChunkDelta>) -> Self {
        let bytes = deltas.iter().map(ChunkDelta::byte_len).sum();
        Self {
            label: label.into(),
            deltas,
            bytes,
            undo_seq: 0,
            redo_seq: 0,
        }
    }
}

pub struct SegUndoHistory {
    undo_stack: VecDeque<SegUndoStep>,
    redo_stack: Vec<SegUndoStep>,
    total_bytes: usize,
    max_steps: usize,
    max_bytes: usize,
    clock: UndoClock,
}

impl Default for SegUndoHistory {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_UNDO_STEPS, DEFAULT_MAX_UNDO_BYTES)
    }
}

impl SegUndoHistory {
    pub fn new(max_steps: usize, max_bytes: usize) -> Self {
        Self::with_clock(max_steps, max_bytes, UndoClock::new())
    }

    pub fn with_clock(max_steps: usize, max_bytes: usize, clock: UndoClock) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            total_bytes: 0,
            max_steps: max_steps.max(1),
            max_bytes: max_bytes.max(1024 * 1024),
            clock,
        }
    }

    pub fn set_clock(&mut self, clock: UndoClock) {
        self.clock = clock;
    }

    pub fn clock(&self) -> &UndoClock {
        &self.clock
    }

    pub fn push(&mut self, mut step: SegUndoStep) {
        if step.deltas.is_empty() {
            return;
        }
        for dropped in self.redo_stack.drain(..) {
            self.total_bytes = self.total_bytes.saturating_sub(dropped.bytes);
        }
        step.undo_seq = self.clock.next_edit_seq();
        step.redo_seq = 0;
        self.total_bytes += step.bytes;
        self.undo_stack.push_back(step);
        while self.undo_stack.len() > self.max_steps
            || (self.total_bytes > self.max_bytes && self.undo_stack.len() > 1)
        {
            if let Some(evicted) = self.undo_stack.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
        }
    }

    pub fn peek_undo(&self) -> Option<&SegUndoStep> {
        self.undo_stack.back()
    }

    pub fn commit_undo(&mut self) -> bool {
        let Some(mut step) = self.undo_stack.pop_back() else {
            return false;
        };
        step.redo_seq = self.clock.next_seq();
        self.redo_stack.push(step);
        true
    }

    pub fn peek_redo(&self) -> Option<&SegUndoStep> {
        let step = self.redo_stack.last()?;
        if self.clock.is_redo_valid(step.redo_seq) {
            Some(step)
        } else {
            None
        }
    }

    pub fn commit_redo(&mut self) -> bool {
        if self.peek_redo().is_none() {
            return false;
        }
        let Some(mut step) = self.redo_stack.pop() else {
            return false;
        };
        step.undo_seq = self.clock.next_seq();
        step.redo_seq = 0;
        self.undo_stack.push_back(step);
        true
    }

    pub fn purge_channel(&mut self, channel_id: u32) {
        let retain_step = |step: &mut SegUndoStep| {
            step.deltas.retain(|d| d.key.channel != channel_id);
            step.bytes = step.deltas.iter().map(ChunkDelta::byte_len).sum();
            !step.deltas.is_empty()
        };
        self.undo_stack.retain_mut(retain_step);
        self.redo_stack.retain_mut(retain_step);
        self.total_bytes = self
            .undo_stack
            .iter()
            .chain(self.redo_stack.iter())
            .map(|s| s.bytes)
            .sum();
    }

    pub fn top_undo_seq(&self) -> Option<u64> {
        self.undo_stack.back().map(|s| s.undo_seq)
    }

    pub fn top_valid_redo_seq(&self) -> Option<u64> {
        self.peek_redo().map(|s| s.redo_seq)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.peek_redo().is_some()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        let cutoff = self.clock.last_new_edit_seq();
        self.redo_stack
            .iter()
            .filter(|s| s.redo_seq > cutoff)
            .count()
    }
}
