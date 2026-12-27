use crate::error::AnnotationError;
use crate::tracks::{TrackPoint, TrackRecord, TracksStore};
use crate::tracks_io::{insert_track_row, update_track_row};
use rusqlite::{Connection, params};

#[derive(Debug, Clone)]
pub(crate) enum TrackUndoOp {
    CreateTrack(TrackRecord),
    DeleteTrack {
        track: TrackRecord,
        points: Vec<TrackPoint>,
        cleared_children: Vec<u32>,
    },
    SetPoint {
        channel_id: u32,
        track_id: u32,
        t: u32,
        before: Option<[f64; 3]>,
        after: Option<[f64; 3]>,
    },
    UpdateTrackMeta {
        before: TrackRecord,
        after: TrackRecord,
    },
}

impl TrackUndoOp {
    pub(crate) fn channel_id(&self) -> u32 {
        match self {
            Self::CreateTrack(tr) => tr.channel_id,
            Self::DeleteTrack { track, .. } => track.channel_id,
            Self::SetPoint { channel_id, .. } => *channel_id,
            Self::UpdateTrackMeta { before, .. } => before.channel_id,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TrackUndoEntry {
    pub op: TrackUndoOp,
    pub undo_seq: u64,
    pub redo_seq: u64,
}

impl TracksStore {
    pub fn top_undo_seq(&self) -> Option<u64> {
        self.undo.back().map(|e| e.undo_seq)
    }

    pub fn top_valid_redo_seq(&self) -> Option<u64> {
        let entry = self.redo.last()?;
        if self.clock.is_redo_valid(entry.redo_seq) {
            Some(entry.redo_seq)
        } else {
            None
        }
    }

    pub fn has_undo_or_redo(&self) -> bool {
        self.can_undo() || self.can_redo()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.top_valid_redo_seq().is_some()
    }

    pub(crate) fn push_undo(&mut self, op: TrackUndoOp) {
        self.redo.clear();
        let undo_seq = self.clock.next_edit_seq();
        self.undo.push_back(TrackUndoEntry {
            op,
            undo_seq,
            redo_seq: 0,
        });
        while self.undo.len() > self.max_undo {
            self.undo.pop_front();
        }
    }

    pub(crate) fn purge_undo_for_channel(&mut self, channel_id: u32) {
        self.undo.retain(|e| e.op.channel_id() != channel_id);
        self.redo.retain(|e| e.op.channel_id() != channel_id);
    }

    fn is_track_locked(&self, track_id: u32) -> Result<bool, AnnotationError> {
        Ok(self.get_track(track_id)?.is_some_and(|t| t.locked))
    }

    fn has_locked_child(&self, parent_id: u32) -> Result<bool, AnnotationError> {
        let locked: i64 = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE parent_id = ?1 AND locked != 0)",
            params![parent_id],
            |r| r.get(0),
        )?;
        Ok(locked != 0)
    }

    fn locked_undo_err() -> AnnotationError {
        AnnotationError::InvalidInput("cannot undo or redo edits affecting a locked track".into())
    }

    pub fn undo(&mut self) -> Result<bool, AnnotationError> {
        let Some(entry) = self.undo.back().cloned() else {
            return Ok(false);
        };
        let op = entry.op.clone();
        let meta_target = match &op {
            TrackUndoOp::CreateTrack(tr) => {
                if self.is_track_locked(tr.id)? || self.has_locked_child(tr.id)? {
                    return Err(Self::locked_undo_err());
                }
                None
            }
            TrackUndoOp::DeleteTrack {
                cleared_children, ..
            } => {
                for &child_id in cleared_children {
                    if self.is_track_locked(child_id)? {
                        return Err(Self::locked_undo_err());
                    }
                }
                None
            }
            TrackUndoOp::SetPoint { track_id, .. } => {
                if self.is_track_locked(*track_id)? {
                    return Err(Self::locked_undo_err());
                }
                None
            }
            TrackUndoOp::UpdateTrackMeta { before, after } => {
                let mut target = before.clone();
                if let Some(cur) = self.get_track(before.id)? {
                    if cur.locked {
                        return Err(Self::locked_undo_err());
                    }
                    if before.visible == after.visible {
                        target.visible = cur.visible;
                    }
                    if before.locked == after.locked {
                        target.locked = cur.locked;
                    }
                }
                Some(target)
            }
        };
        let dirty_ch = op.channel_id();
        let tx = self.conn.unchecked_transaction()?;
        match &op {
            TrackUndoOp::CreateTrack(tr) => {
                tx.execute(
                    "UPDATE tracks SET parent_id = NULL WHERE parent_id = ?1",
                    params![tr.id],
                )?;
                tx.execute("DELETE FROM track_points WHERE track_id=?1", params![tr.id])?;
                tx.execute("DELETE FROM tracks WHERE id=?1", params![tr.id])?;
            }
            TrackUndoOp::DeleteTrack {
                track,
                points,
                cleared_children,
            } => {
                insert_track_row(&tx, track)?;
                for p in points {
                    tx.execute(
                        "INSERT INTO track_points (track_id, t, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![p.track_id, p.t, p.x, p.y, p.z],
                    )?;
                }
                for &child_id in cleared_children {
                    tx.execute(
                        "UPDATE tracks SET parent_id = ?1 WHERE id = ?2",
                        params![track.id, child_id],
                    )?;
                }
            }
            TrackUndoOp::SetPoint {
                track_id,
                t,
                before,
                ..
            } => {
                apply_point_opt(&tx, *track_id, *t, *before)?;
            }
            TrackUndoOp::UpdateTrackMeta { .. } => {
                let target = meta_target.as_ref().expect("meta target");
                update_track_row(&tx, target)?;
            }
        }
        tx.commit()?;
        if let Some(mut popped) = self.undo.pop_back() {
            popped.redo_seq = self.clock.next_seq();
            self.redo.push(popped);
        }
        self.dirty_channels.insert(dirty_ch);
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool, AnnotationError> {
        if self.top_valid_redo_seq().is_none() {
            return Ok(false);
        }
        let Some(entry) = self.redo.last().cloned() else {
            return Ok(false);
        };
        let op = entry.op.clone();
        let meta_target = match &op {
            TrackUndoOp::CreateTrack(_) => None,
            TrackUndoOp::DeleteTrack { track, .. } => {
                if self.is_track_locked(track.id)? || self.has_locked_child(track.id)? {
                    return Err(Self::locked_undo_err());
                }
                None
            }
            TrackUndoOp::SetPoint { track_id, .. } => {
                if self.is_track_locked(*track_id)? {
                    return Err(Self::locked_undo_err());
                }
                None
            }
            TrackUndoOp::UpdateTrackMeta { before, after } => {
                let mut target = after.clone();
                if let Some(cur) = self.get_track(after.id)? {
                    if cur.locked {
                        return Err(Self::locked_undo_err());
                    }
                    if before.visible == after.visible {
                        target.visible = cur.visible;
                    }
                    if before.locked == after.locked {
                        target.locked = cur.locked;
                    }
                }
                Some(target)
            }
        };
        let dirty_ch = op.channel_id();
        let tx = self.conn.unchecked_transaction()?;
        match &op {
            TrackUndoOp::CreateTrack(tr) => {
                insert_track_row(&tx, tr)?;
            }
            TrackUndoOp::DeleteTrack { track, .. } => {
                tx.execute(
                    "UPDATE tracks SET parent_id = NULL WHERE parent_id = ?1",
                    params![track.id],
                )?;
                tx.execute(
                    "DELETE FROM track_points WHERE track_id=?1",
                    params![track.id],
                )?;
                tx.execute("DELETE FROM tracks WHERE id=?1", params![track.id])?;
            }
            TrackUndoOp::SetPoint {
                track_id, t, after, ..
            } => {
                apply_point_opt(&tx, *track_id, *t, *after)?;
            }
            TrackUndoOp::UpdateTrackMeta { .. } => {
                let target = meta_target.as_ref().expect("meta target");
                update_track_row(&tx, target)?;
            }
        }
        tx.commit()?;
        if let Some(mut popped) = self.redo.pop() {
            popped.undo_seq = self.clock.next_seq();
            popped.redo_seq = 0;
            self.undo.push_back(popped);
        }
        self.dirty_channels.insert(dirty_ch);
        Ok(true)
    }
}

fn apply_point_opt(
    conn: &Connection,
    track_id: u32,
    t: u32,
    pos: Option<[f64; 3]>,
) -> Result<(), AnnotationError> {
    if let Some(p) = pos {
        conn.execute(
            "INSERT INTO track_points (track_id, t, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(track_id, t) DO UPDATE SET x=excluded.x, y=excluded.y, z=excluded.z",
            params![track_id, t, p[0], p[1], p[2]],
        )?;
    } else {
        conn.execute(
            "DELETE FROM track_points WHERE track_id = ?1 AND t = ?2",
            params![track_id, t],
        )?;
    }
    Ok(())
}
