use crate::error::AnnotationError;
use crate::label_io::{alloc_monotonic_u32_tx, seed_tracks_store_meta};
use crate::labels::deterministic_label_color;
use crate::sqlite_util::save_sqlite_atomic;
use crate::tracks_io::{insert_track_row, row_to_track, update_track_row};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackChannel {
    pub id: u32,
    pub name: String,
    pub visible: bool,
    pub color_srgb: [f32; 3],
    pub override_color: bool,
    pub point_radius: f32,
    pub line_width: f32,
    pub trail_length: u32,
    pub all_past: bool,
    pub show_past_centroids: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackRecord {
    pub id: u32,
    pub channel_id: u32,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub sort_order: i32,
    pub color_override: Option<[f32; 3]>,
    pub parent_id: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct TrackPoint {
    pub track_id: u32,
    pub t: u32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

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

pub struct TracksStore {
    pub(crate) conn: Connection,
    pub(crate) undo: VecDeque<TrackUndoOp>,
    pub(crate) redo: Vec<TrackUndoOp>,
    pub(crate) max_undo: usize,
    pub(crate) dirty_channels: HashSet<u32>,
}

impl TracksStore {
    pub fn open(db_path: &Path) -> Result<Self, AnnotationError> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS store_meta (
                 key TEXT PRIMARY KEY,
                 value INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS track_channels (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 visible INTEGER NOT NULL,
                 r REAL NOT NULL,
                 g REAL NOT NULL,
                 b REAL NOT NULL,
                 override_color INTEGER NOT NULL DEFAULT 0,
                 point_radius REAL NOT NULL,
                 line_width REAL NOT NULL,
                 trail_length INTEGER NOT NULL,
                 all_past INTEGER NOT NULL DEFAULT 0,
                 show_past_centroids INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS tracks (
                 id INTEGER PRIMARY KEY,
                 channel_id INTEGER NOT NULL,
                 name TEXT NOT NULL,
                 visible INTEGER NOT NULL,
                 locked INTEGER NOT NULL DEFAULT 0,
                 sort_order INTEGER NOT NULL DEFAULT 0,
                 cr REAL,
                 cg REAL,
                 cb REAL,
                 parent_id INTEGER
             );
             CREATE TABLE IF NOT EXISTS track_points (
                 track_id INTEGER NOT NULL,
                 t INTEGER NOT NULL,
                 x REAL NOT NULL,
                 y REAL NOT NULL,
                 z REAL NOT NULL,
                 PRIMARY KEY (track_id, t)
             );
             CREATE INDEX IF NOT EXISTS idx_tracks_channel ON tracks(channel_id);",
        )?;
        seed_tracks_store_meta(&conn)?;
        Ok(Self {
            conn,
            undo: VecDeque::new(),
            redo: Vec::new(),
            max_undo: 50,
            dirty_channels: HashSet::new(),
        })
    }

    pub fn is_channel_dirty(&self, channel_id: u32) -> bool {
        self.dirty_channels.contains(&channel_id)
    }

    pub fn any_dirty(&self) -> bool {
        !self.dirty_channels.is_empty()
    }

    pub fn dirty_channels(&self) -> &HashSet<u32> {
        &self.dirty_channels
    }

    pub fn set_dirty_channels(&mut self, dirty: HashSet<u32>) {
        self.dirty_channels = dirty;
    }

    pub fn has_undo_or_redo(&self) -> bool {
        !self.undo.is_empty() || !self.redo.is_empty()
    }

    pub fn mark_channel_clean(&mut self, channel_id: u32) {
        self.dirty_channels.remove(&channel_id);
    }

    pub fn mark_all_clean(&mut self) {
        self.dirty_channels.clear();
    }

    pub fn create_channel(&mut self, name: &str) -> Result<TrackChannel, AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        let next_id = alloc_monotonic_u32_tx(
            &tx,
            "next_channel_id",
            "SELECT COALESCE(MAX(id) + 1, 0) FROM track_channels",
            0,
        )?;
        let col = deterministic_label_color((next_id as u16).saturating_add(1));
        tx.execute(
            "INSERT INTO track_channels (id, name, visible, r, g, b, override_color, point_radius, line_width, trail_length, all_past, show_past_centroids)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, 0, 1.5, 1.5, 10, 0, 0)",
            params![next_id, name, col[0], col[1], col[2]],
        )?;
        tx.commit()?;
        self.dirty_channels.insert(next_id);
        Ok(TrackChannel {
            id: next_id,
            name: name.to_string(),
            visible: true,
            color_srgb: col,
            override_color: false,
            point_radius: 1.5,
            line_width: 1.5,
            trail_length: 10,
            all_past: false,
            show_past_centroids: false,
        })
    }

    pub fn list_channels(&self) -> Result<Vec<TrackChannel>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, visible, r, g, b, override_color, point_radius, line_width, trail_length, all_past, show_past_centroids
             FROM track_channels ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TrackChannel {
                id: r.get(0)?,
                name: r.get(1)?,
                visible: r.get::<_, i64>(2)? != 0,
                color_srgb: [r.get(3)?, r.get(4)?, r.get(5)?],
                override_color: r.get::<_, i64>(6)? != 0,
                point_radius: r.get(7)?,
                line_width: r.get(8)?,
                trail_length: r.get(9)?,
                all_past: r.get::<_, i64>(10)? != 0,
                show_past_centroids: r.get::<_, i64>(11)? != 0,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn rename_channel(&mut self, channel_id: u32, name: &str) -> Result<(), AnnotationError> {
        let changed = self.conn.execute(
            "UPDATE track_channels SET name = ?1 WHERE id = ?2",
            params![name, channel_id],
        )?;
        if changed > 0 {
            self.dirty_channels.insert(channel_id);
        }
        Ok(())
    }

    pub fn delete_channel(&mut self, channel_id: u32) -> Result<(), AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM track_points WHERE track_id IN (SELECT id FROM tracks WHERE channel_id = ?1)",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM tracks WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM track_channels WHERE id = ?1",
            params![channel_id],
        )?;
        tx.commit()?;
        self.dirty_channels.remove(&channel_id);
        self.purge_undo_for_channel(channel_id);
        Ok(())
    }

    pub fn clear_all_tracks(&mut self, channel_id: u32) -> Result<(), AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM track_channels WHERE id = ?1",
                params![channel_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Ok(());
        }
        tx.execute(
            "DELETE FROM track_points WHERE track_id IN (SELECT id FROM tracks WHERE channel_id = ?1)",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM tracks WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.commit()?;
        self.dirty_channels.insert(channel_id);
        self.purge_undo_for_channel(channel_id);
        Ok(())
    }

    pub fn update_channel_style(&mut self, ch: &TrackChannel) -> Result<(), AnnotationError> {
        if !ch.color_srgb.iter().all(|c| c.is_finite())
            || !ch.point_radius.is_finite()
            || !ch.line_width.is_finite()
        {
            return Err(AnnotationError::InvalidInput(
                "track channel style values must be finite".into(),
            ));
        }
        let changed = self.conn.execute(
            "UPDATE track_channels
             SET name=?1, visible=?2, r=?3, g=?4, b=?5, override_color=?6, point_radius=?7, line_width=?8, trail_length=?9, all_past=?10, show_past_centroids=?11
             WHERE id=?12",
            params![
                ch.name,
                i64::from(ch.visible),
                ch.color_srgb[0],
                ch.color_srgb[1],
                ch.color_srgb[2],
                i64::from(ch.override_color),
                ch.point_radius,
                ch.line_width,
                ch.trail_length,
                i64::from(ch.all_past),
                i64::from(ch.show_past_centroids),
                ch.id
            ],
        )?;
        if changed > 0 {
            self.dirty_channels.insert(ch.id);
        }
        Ok(())
    }

    pub fn create_track(
        &mut self,
        channel_id: u32,
        name: Option<&str>,
        parent_id: Option<u32>,
    ) -> Result<TrackRecord, AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        let ch_exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM track_channels WHERE id = ?1",
                params![channel_id],
                |r| r.get(0),
            )
            .optional()?;
        if ch_exists.is_none() {
            return Err(AnnotationError::InvalidInput(format!(
                "unknown track channel {channel_id}"
            )));
        }
        if let Some(pid) = parent_id {
            let parent_ch: Option<u32> = tx
                .query_row(
                    "SELECT channel_id FROM tracks WHERE id = ?1",
                    params![pid],
                    |r| r.get(0),
                )
                .optional()?;
            match parent_ch {
                None => {
                    return Err(AnnotationError::InvalidInput(format!(
                        "unknown parent track {pid}"
                    )));
                }
                Some(pch) if pch != channel_id => {
                    return Err(AnnotationError::InvalidInput(
                        "parent track belongs to a different channel".into(),
                    ));
                }
                Some(_) => {}
            }
        }
        let next_id = alloc_monotonic_u32_tx(
            &tx,
            "next_track_id",
            "SELECT COALESCE(MAX(id) + 1, 1) FROM tracks",
            1,
        )?;
        let max_order: Option<i32> = tx.query_row(
            "SELECT MAX(sort_order) FROM tracks WHERE channel_id = ?1",
            params![channel_id],
            |r| r.get(0),
        )?;
        let col = deterministic_label_color((next_id as u16).max(1));
        let track = TrackRecord {
            id: next_id,
            channel_id,
            name: name
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("Object {next_id}")),
            visible: true,
            locked: false,
            sort_order: max_order.map_or(0, |v| v + 1),
            color_override: Some(col),
            parent_id,
        };
        insert_track_row(&tx, &track)?;
        tx.commit()?;
        self.dirty_channels.insert(channel_id);
        self.push_undo(TrackUndoOp::CreateTrack(track.clone()));
        Ok(track)
    }

    pub fn reorder_track(
        &mut self,
        channel_id: u32,
        track_id: u32,
        delta: i32,
    ) -> Result<(), AnnotationError> {
        let mut tracks = self.list_tracks(channel_id)?;
        let Some(pos) = tracks.iter().position(|t| t.id == track_id) else {
            return Ok(());
        };
        let target = (pos as i32 + delta).clamp(0, tracks.len().saturating_sub(1) as i32) as usize;
        if target == pos {
            return Ok(());
        }
        let item = tracks.remove(pos);
        tracks.insert(target, item);
        let tx = self.conn.unchecked_transaction()?;
        for (idx, tr) in tracks.iter().enumerate() {
            tx.execute(
                "UPDATE tracks SET sort_order = ?1 WHERE id = ?2",
                params![idx as i32, tr.id],
            )?;
        }
        tx.commit()?;
        self.dirty_channels.insert(channel_id);
        Ok(())
    }

    pub fn delete_track(&mut self, track_id: u32) -> Result<(), AnnotationError> {
        let Some(track) = self.get_track(track_id)? else {
            return Ok(());
        };
        if track.locked {
            return Err(AnnotationError::InvalidInput(format!(
                "track {track_id} is locked"
            )));
        }
        let points = self.points_for_track(track_id)?;
        let cleared_children = {
            let tx = self.conn.unchecked_transaction()?;
            let mut stmt =
                tx.prepare("SELECT id, locked FROM tracks WHERE parent_id = ?1 ORDER BY id")?;
            let child_rows: Vec<(u32, bool)> = stmt
                .query_map(params![track_id], |r| {
                    Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            if child_rows.iter().any(|(_, locked)| *locked) {
                return Err(AnnotationError::InvalidInput(format!(
                    "track {track_id} has a locked child track"
                )));
            }
            let children: Vec<u32> = child_rows.into_iter().map(|(id, _)| id).collect();
            tx.execute(
                "UPDATE tracks SET parent_id = NULL WHERE parent_id = ?1",
                params![track_id],
            )?;
            tx.execute(
                "DELETE FROM track_points WHERE track_id = ?1",
                params![track_id],
            )?;
            tx.execute("DELETE FROM tracks WHERE id = ?1", params![track_id])?;
            tx.commit()?;
            children
        };
        self.dirty_channels.insert(track.channel_id);
        self.push_undo(TrackUndoOp::DeleteTrack {
            track,
            points,
            cleared_children,
        });
        Ok(())
    }

    pub fn update_track_metadata(&mut self, updated: &TrackRecord) -> Result<(), AnnotationError> {
        let Some(before) = self.get_track(updated.id)? else {
            return Err(AnnotationError::InvalidInput(format!(
                "unknown track {}",
                updated.id
            )));
        };
        if updated.channel_id != before.channel_id {
            return Err(AnnotationError::InvalidInput(
                "cannot move track across channels".into(),
            ));
        }
        if let Some(color) = updated.color_override
            && !color.iter().all(|c| c.is_finite())
        {
            return Err(AnnotationError::InvalidInput(
                "track color must be finite".into(),
            ));
        }
        if let Some(pid) = updated.parent_id {
            if pid == updated.id {
                return Err(AnnotationError::InvalidInput(
                    "track cannot be its own parent".into(),
                ));
            }
            let Some(parent) = self.get_track(pid)? else {
                return Err(AnnotationError::InvalidInput(format!(
                    "unknown parent track {pid}"
                )));
            };
            if parent.channel_id != before.channel_id {
                return Err(AnnotationError::InvalidInput(
                    "parent track belongs to a different channel".into(),
                ));
            }
            let mut cur = parent.parent_id;
            let mut seen = HashSet::new();
            seen.insert(pid);
            while let Some(anc_id) = cur {
                if anc_id == updated.id {
                    return Err(AnnotationError::InvalidInput(
                        "parent assignment creates a lineage cycle".into(),
                    ));
                }
                if !seen.insert(anc_id) {
                    return Err(AnnotationError::InvalidInput(
                        "existing lineage cycle detected".into(),
                    ));
                }
                cur = self.get_track(anc_id)?.and_then(|t| t.parent_id);
            }
        }
        if &before == updated {
            return Ok(());
        }
        update_track_row(&self.conn, updated)?;
        self.dirty_channels.insert(before.channel_id);
        let only_ui_flags_changed = before.name == updated.name
            && before.color_override == updated.color_override
            && before.parent_id == updated.parent_id
            && before.sort_order == updated.sort_order;
        if !only_ui_flags_changed {
            self.push_undo(TrackUndoOp::UpdateTrackMeta {
                before,
                after: updated.clone(),
            });
        }
        Ok(())
    }

    pub fn set_point(
        &mut self,
        track_id: u32,
        t: u32,
        pos_world: [f64; 3],
    ) -> Result<(), AnnotationError> {
        if !pos_world.iter().all(|v| v.is_finite()) {
            return Err(AnnotationError::InvalidInput(
                "track point coordinates must be finite".into(),
            ));
        }
        let Some(tr) = self.get_track(track_id)? else {
            return Err(AnnotationError::InvalidInput(format!(
                "unknown track {track_id}"
            )));
        };
        if tr.locked {
            return Ok(());
        }
        let before: Option<[f64; 3]> = self
            .conn
            .query_row(
                "SELECT x, y, z FROM track_points WHERE track_id = ?1 AND t = ?2",
                params![track_id, t],
                |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
            )
            .optional()?;
        self.conn.execute(
            "INSERT INTO track_points (track_id, t, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(track_id, t) DO UPDATE SET x=excluded.x, y=excluded.y, z=excluded.z",
            params![track_id, t, pos_world[0], pos_world[1], pos_world[2]],
        )?;
        self.dirty_channels.insert(tr.channel_id);
        self.push_undo(TrackUndoOp::SetPoint {
            channel_id: tr.channel_id,
            track_id,
            t,
            before,
            after: Some(pos_world),
        });
        Ok(())
    }

    pub fn delete_point(&mut self, track_id: u32, t: u32) -> Result<(), AnnotationError> {
        let Some(tr) = self.get_track(track_id)? else {
            return Err(AnnotationError::InvalidInput(format!(
                "unknown track {track_id}"
            )));
        };
        if tr.locked {
            return Ok(());
        }
        let before: Option<[f64; 3]> = self
            .conn
            .query_row(
                "SELECT x, y, z FROM track_points WHERE track_id = ?1 AND t = ?2",
                params![track_id, t],
                |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
            )
            .optional()?;
        if before.is_none() {
            return Ok(());
        }
        self.conn.execute(
            "DELETE FROM track_points WHERE track_id = ?1 AND t = ?2",
            params![track_id, t],
        )?;
        self.dirty_channels.insert(tr.channel_id);
        self.push_undo(TrackUndoOp::SetPoint {
            channel_id: tr.channel_id,
            track_id,
            t,
            before,
            after: None,
        });
        Ok(())
    }

    pub fn get_track(&self, track_id: u32) -> Result<Option<TrackRecord>, AnnotationError> {
        self.conn
            .query_row(
                "SELECT id, channel_id, name, visible, locked, sort_order, cr, cg, cb, parent_id FROM tracks WHERE id = ?1",
                params![track_id],
                row_to_track,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_tracks(&self, channel_id: u32) -> Result<Vec<TrackRecord>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, channel_id, name, visible, locked, sort_order, cr, cg, cb, parent_id
             FROM tracks WHERE channel_id = ?1 ORDER BY sort_order, id",
        )?;
        let rows = stmt.query_map(params![channel_id], row_to_track)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn points_for_track(&self, track_id: u32) -> Result<Vec<TrackPoint>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, t, x, y, z FROM track_points WHERE track_id = ?1 ORDER BY t",
        )?;
        let rows = stmt.query_map(params![track_id], |r| {
            Ok(TrackPoint {
                track_id: r.get(0)?,
                t: r.get(1)?,
                x: r.get(2)?,
                y: r.get(3)?,
                z: r.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn points_for_channel(&self, channel_id: u32) -> Result<Vec<TrackPoint>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT p.track_id, p.t, p.x, p.y, p.z
             FROM track_points p
             INNER JOIN tracks tr ON tr.id = p.track_id
             WHERE tr.channel_id = ?1
             ORDER BY p.track_id, p.t",
        )?;
        let rows = stmt.query_map(params![channel_id], |r| {
            Ok(TrackPoint {
                track_id: r.get(0)?,
                t: r.get(1)?,
                x: r.get(2)?,
                y: r.get(3)?,
                z: r.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn save_atomic(&self, destination: &Path) -> Result<(), AnnotationError> {
        save_sqlite_atomic(&self.conn, destination)
    }

    fn purge_undo_for_channel(&mut self, channel_id: u32) {
        self.undo.retain(|op| op.channel_id() != channel_id);
        self.redo.retain(|op| op.channel_id() != channel_id);
    }
}
