use crate::labels::LabelChunkKey;
use std::collections::VecDeque;

pub const DEFAULT_MAX_UNDO_STEPS: usize = 50;
pub const DEFAULT_MAX_UNDO_BYTES: usize = 256 * 1024 * 1024;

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
}

impl SegUndoStep {
    pub fn new(label: impl Into<String>, deltas: Vec<ChunkDelta>) -> Self {
        let bytes = deltas.iter().map(ChunkDelta::byte_len).sum();
        Self {
            label: label.into(),
            deltas,
            bytes,
        }
    }
}

pub struct SegUndoHistory {
    undo_stack: VecDeque<SegUndoStep>,
    redo_stack: Vec<SegUndoStep>,
    total_bytes: usize,
    max_steps: usize,
    max_bytes: usize,
}

impl Default for SegUndoHistory {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_UNDO_STEPS, DEFAULT_MAX_UNDO_BYTES)
    }
}

impl SegUndoHistory {
    pub fn new(max_steps: usize, max_bytes: usize) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            total_bytes: 0,
            max_steps: max_steps.max(1),
            max_bytes: max_bytes.max(1024 * 1024),
        }
    }

    pub fn push(&mut self, step: SegUndoStep) {
        if step.deltas.is_empty() {
            return;
        }
        for dropped in self.redo_stack.drain(..) {
            self.total_bytes = self.total_bytes.saturating_sub(dropped.bytes);
        }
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
        let Some(step) = self.undo_stack.pop_back() else {
            return false;
        };
        self.redo_stack.push(step);
        true
    }

    pub fn peek_redo(&self) -> Option<&SegUndoStep> {
        self.redo_stack.last()
    }

    pub fn commit_redo(&mut self) -> bool {
        let Some(step) = self.redo_stack.pop() else {
            return false;
        };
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

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }
}
