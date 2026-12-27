use crate::error::AnnotationError;
use crate::label_io::alloc_monotonic_u32_tx;
use crate::labels::deterministic_label_color;
pub use crate::roi_shape::RoiShape;
use crate::rois_undo::{RoiStoreDelta, RoiUndoOp, insert_roi_row, row_to_roi, update_roi_row};
use crate::undo::{DEFAULT_MAX_UNDO_STEPS, UndoClock};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveRoi {
    pub shape: RoiShape,
    pub timepoint: Option<u32>,
    pub linked_saved_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoiImportSpec {
    pub name: String,
    pub shape: RoiShape,
    pub timepoint: Option<u32>,
    pub color_rgb: Option<[u8; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoiRecord {
    pub id: u32,
    pub name: String,
    pub shape: RoiShape,
    pub timepoint: Option<u32>,
    pub color_rgb: [u8; 3],
    pub visible: bool,
    pub locked: bool,
    pub sort_order: i32,
}

pub struct RoiStore {
    pub(crate) conn: Connection,
    pub(crate) active_roi: Option<ActiveRoi>,
    pub(crate) undo: VecDeque<RoiUndoOp>,
    pub(crate) redo: Vec<RoiUndoOp>,
    pub(crate) max_undo: usize,
    pub(crate) dirty: bool,
    pub(crate) clock: UndoClock,
}

impl RoiStore {
    pub fn open(db_path: &Path) -> Result<Self, AnnotationError> {
        Self::open_with_clock(db_path, UndoClock::new())
    }

    pub fn open_with_clock(db_path: &Path, clock: UndoClock) -> Result<Self, AnnotationError> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS store_meta (
                 key TEXT PRIMARY KEY,
                 value INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS rois (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 ax REAL NOT NULL,
                 ay REAL NOT NULL,
                 az REAL NOT NULL,
                 bx REAL NOT NULL,
                 by REAL NOT NULL,
                 bz REAL NOT NULL,
                 qx REAL NOT NULL DEFAULT 0.0,
                 qy REAL NOT NULL DEFAULT 0.0,
                 qz REAL NOT NULL DEFAULT 0.0,
                 qw REAL NOT NULL DEFAULT 1.0,
                 thickness_voxels INTEGER NOT NULL DEFAULT 1,
                 timepoint INTEGER,
                 color_r INTEGER NOT NULL,
                 color_g INTEGER NOT NULL,
                 color_b INTEGER NOT NULL,
                 visible INTEGER NOT NULL DEFAULT 1,
                 locked INTEGER NOT NULL DEFAULT 0,
                 sort_order INTEGER NOT NULL DEFAULT 0
             );",
        )?;
        Ok(Self {
            conn,
            active_roi: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            max_undo: DEFAULT_MAX_UNDO_STEPS,
            dirty: false,
            clock,
        })
    }

    pub fn active_roi(&self) -> Option<&ActiveRoi> {
        self.active_roi.as_ref()
    }

    pub fn set_active_roi_live(&mut self, active: Option<ActiveRoi>) {
        self.active_roi = active;
    }

    pub fn set_active_roi_undoable(&mut self, next: Option<ActiveRoi>) {
        if self.active_roi == next {
            return;
        }
        let before = self.active_roi.clone();
        self.active_roi = next.clone();
        self.push_undo(RoiUndoOp {
            active_before: before,
            active_after: next,
            store_delta: None,
            undo_seq: 0,
            redo_seq: 0,
        });
    }

    pub fn commit_active_roi_edit(&mut self, before: Option<ActiveRoi>, after: Option<ActiveRoi>) {
        if before == after {
            self.active_roi = after;
            return;
        }
        self.active_roi = after.clone();
        self.push_undo(RoiUndoOp {
            active_before: before,
            active_after: after,
            store_delta: None,
            undo_seq: 0,
            redo_seq: 0,
        });
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn set_dirty(&mut self, dirty: bool) {
        self.dirty = dirty;
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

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

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.top_valid_redo_seq().is_some()
    }

    pub fn has_undo_or_redo(&self) -> bool {
        let cutoff = self.clock.last_new_edit_seq();
        let persistent_undo = self.undo.iter().any(|op| op.store_delta.is_some());
        let persistent_redo = self
            .redo
            .iter()
            .any(|op| op.redo_seq > cutoff && op.store_delta.is_some());
        persistent_undo || persistent_redo
    }

    pub fn list_rois(&self) -> Result<Vec<RoiRecord>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, ax, ay, az, bx, by, bz, qx, qy, qz, qw, thickness_voxels, timepoint, color_r, color_g, color_b, visible, locked, sort_order
             FROM rois ORDER BY sort_order, id",
        )?;
        let rows = stmt.query_map([], row_to_roi)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row??);
        }
        Ok(out)
    }

    pub fn get_roi(&self, id: u32) -> Result<Option<RoiRecord>, AnnotationError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, name, kind, ax, ay, az, bx, by, bz, qx, qy, qz, qw, thickness_voxels, timepoint, color_r, color_g, color_b, visible, locked, sort_order
                 FROM rois WHERE id = ?1",
                params![id],
                row_to_roi,
            )
            .optional()?;
        match row {
            Some(res) => Ok(Some(res?)),
            None => Ok(None),
        }
    }

    pub fn add_roi(
        &mut self,
        name: Option<&str>,
        shape: RoiShape,
        timepoint: Option<u32>,
        color_rgb: Option<[u8; 3]>,
        link_active: bool,
    ) -> Result<RoiRecord, AnnotationError> {
        if !shape.is_valid_shape() {
            return Err(AnnotationError::InvalidInput("invalid roi geometry".into()));
        }
        let shape = shape.normalized();
        let active_before = self.active_roi.clone();
        let tx = self.conn.unchecked_transaction()?;
        let next_id = alloc_monotonic_u32_tx(
            &tx,
            "next_roi_id",
            "SELECT COALESCE(MAX(id) + 1, 1) FROM rois",
            1,
        )?;
        let max_order: Option<i32> =
            tx.query_row("SELECT MAX(sort_order) FROM rois", [], |r| r.get(0))?;
        let sort_order = max_order.map_or(0, |v| v + 1);
        let color = color_rgb.unwrap_or_else(|| {
            let c = deterministic_label_color((next_id as u16).max(1));
            [
                (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            ]
        });
        let rec = RoiRecord {
            id: next_id,
            name: name
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("{} {next_id}", shape.kind_name())),
            shape,
            timepoint,
            color_rgb: color,
            visible: true,
            locked: false,
            sort_order,
        };
        insert_roi_row(&tx, &rec)?;
        tx.commit()?;
        self.dirty = true;
        if link_active {
            self.active_roi = Some(ActiveRoi {
                shape: rec.shape,
                timepoint: rec.timepoint,
                linked_saved_id: Some(rec.id),
            });
        }
        let active_after = self.active_roi.clone();
        self.push_undo(RoiUndoOp {
            active_before,
            active_after,
            store_delta: Some(RoiStoreDelta::Insert(rec.clone())),
            undo_seq: 0,
            redo_seq: 0,
        });
        Ok(rec)
    }

    pub fn update_roi_geometry(
        &mut self,
        id: u32,
        shape: RoiShape,
        timepoint: Option<u32>,
    ) -> Result<RoiRecord, AnnotationError> {
        if !shape.is_valid_shape() {
            return Err(AnnotationError::InvalidInput("invalid roi geometry".into()));
        }
        let Some(before) = self.get_roi(id)? else {
            return Err(AnnotationError::InvalidInput(format!("unknown roi {id}")));
        };
        if before.locked {
            return Err(AnnotationError::InvalidInput(format!("roi {id} is locked")));
        }
        let mut after = before.clone();
        after.shape = shape.normalized();
        after.timepoint = timepoint;
        if before == after {
            return Ok(after);
        }
        let active_before = self.active_roi.clone();
        update_roi_row(&self.conn, &after)?;
        self.dirty = true;
        if let Some(ref mut act) = self.active_roi
            && act.linked_saved_id == Some(id)
        {
            act.shape = after.shape;
            act.timepoint = after.timepoint;
        }
        let active_after = self.active_roi.clone();
        self.push_undo(RoiUndoOp {
            active_before,
            active_after,
            store_delta: Some(RoiStoreDelta::Replace {
                before,
                after: after.clone(),
            }),
            undo_seq: 0,
            redo_seq: 0,
        });
        Ok(after)
    }

    pub fn update_roi_metadata(
        &mut self,
        id: u32,
        name: String,
        color_rgb: [u8; 3],
        visible: bool,
        locked: bool,
        timepoint: Option<u32>,
    ) -> Result<RoiRecord, AnnotationError> {
        let Some(before) = self.get_roi(id)? else {
            return Err(AnnotationError::InvalidInput(format!("unknown roi {id}")));
        };
        let mut after = before.clone();
        after.name = name;
        after.color_rgb = color_rgb;
        after.visible = visible;
        after.locked = locked;
        after.timepoint = timepoint;
        if before == after {
            return Ok(after);
        }
        let only_toggle_flags = before.name == after.name
            && before.color_rgb == after.color_rgb
            && before.timepoint == after.timepoint;
        let active_before = self.active_roi.clone();
        update_roi_row(&self.conn, &after)?;
        self.dirty = true;
        if let Some(ref mut act) = self.active_roi
            && act.linked_saved_id == Some(id)
        {
            act.timepoint = after.timepoint;
        }
        if !only_toggle_flags {
            let active_after = self.active_roi.clone();
            self.push_undo(RoiUndoOp {
                active_before,
                active_after,
                store_delta: Some(RoiStoreDelta::Replace {
                    before,
                    after: after.clone(),
                }),
                undo_seq: 0,
                redo_seq: 0,
            });
        }
        Ok(after)
    }

    pub fn duplicate_roi(&mut self, id: u32) -> Result<RoiRecord, AnnotationError> {
        let Some(src) = self.get_roi(id)? else {
            return Err(AnnotationError::InvalidInput(format!("unknown roi {id}")));
        };
        let name = format!("{} copy", src.name);
        self.add_roi(
            Some(&name),
            src.shape,
            src.timepoint,
            Some(src.color_rgb),
            true,
        )
    }

    pub fn delete_roi(&mut self, id: u32) -> Result<(), AnnotationError> {
        let Some(before) = self.get_roi(id)? else {
            return Ok(());
        };
        if before.locked {
            return Err(AnnotationError::InvalidInput(format!("roi {id} is locked")));
        }
        let active_before = self.active_roi.clone();
        self.conn
            .execute("DELETE FROM rois WHERE id = ?1", params![id])?;
        self.dirty = true;
        if self
            .active_roi
            .as_ref()
            .is_some_and(|a| a.linked_saved_id == Some(id))
        {
            self.active_roi = None;
        }
        let active_after = self.active_roi.clone();
        self.push_undo(RoiUndoOp {
            active_before,
            active_after,
            store_delta: Some(RoiStoreDelta::Delete(before)),
            undo_seq: 0,
            redo_seq: 0,
        });
        Ok(())
    }

    pub fn clear_unlocked(&mut self) -> Result<usize, AnnotationError> {
        let all = self.list_rois()?;
        if all.is_empty() {
            return Ok(0);
        }
        let unlocked: Vec<RoiRecord> = all.into_iter().filter(|r| !r.locked).collect();
        if unlocked.is_empty() {
            return Err(AnnotationError::InvalidInput("all ROIs are locked".into()));
        }
        let active_before = self.active_roi.clone();
        let tx = self.conn.unchecked_transaction()?;
        for rec in &unlocked {
            tx.execute("DELETE FROM rois WHERE id = ?1", params![rec.id])?;
        }
        tx.commit()?;
        self.dirty = true;
        if let Some(linked) = self.active_roi.as_ref().and_then(|a| a.linked_saved_id)
            && unlocked.iter().any(|r| r.id == linked)
        {
            self.active_roi = None;
        }
        let active_after = self.active_roi.clone();
        let count = unlocked.len();
        self.push_undo(RoiUndoOp {
            active_before,
            active_after,
            store_delta: Some(RoiStoreDelta::DeleteMany(unlocked)),
            undo_seq: 0,
            redo_seq: 0,
        });
        Ok(count)
    }

    pub fn reorder_roi(&mut self, id: u32, delta: i32) -> Result<(), AnnotationError> {
        let mut rois = self.list_rois()?;
        let Some(pos) = rois.iter().position(|r| r.id == id) else {
            return Ok(());
        };
        let target = (pos as i32 + delta).clamp(0, rois.len().saturating_sub(1) as i32) as usize;
        if target == pos {
            return Ok(());
        }
        let before: Vec<(u32, i32)> = rois.iter().map(|r| (r.id, r.sort_order)).collect();
        let item = rois.remove(pos);
        rois.insert(target, item);
        let after: Vec<(u32, i32)> = rois
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id, i as i32))
            .collect();
        let tx = self.conn.unchecked_transaction()?;
        for &(rid, order) in &after {
            tx.execute(
                "UPDATE rois SET sort_order = ?1 WHERE id = ?2",
                params![order, rid],
            )?;
        }
        tx.commit()?;
        self.dirty = true;
        let active = self.active_roi.clone();
        self.push_undo(RoiUndoOp {
            active_before: active.clone(),
            active_after: active,
            store_delta: Some(RoiStoreDelta::Reorder { before, after }),
            undo_seq: 0,
            redo_seq: 0,
        });
        Ok(())
    }

    pub fn insert_batch(
        &mut self,
        items: Vec<RoiImportSpec>,
        mark_dirty: bool,
    ) -> Result<Vec<RoiRecord>, AnnotationError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let active_before = self.active_roi.clone();
        let tx = self.conn.unchecked_transaction()?;
        let max_order: Option<i32> =
            tx.query_row("SELECT MAX(sort_order) FROM rois", [], |r| r.get(0))?;
        let base_order = max_order.map_or(0, |v| v + 1);
        let mut created = Vec::with_capacity(items.len());
        for (offset, spec) in items.into_iter().enumerate() {
            if !spec.shape.is_valid_shape() {
                return Err(AnnotationError::InvalidInput("invalid roi geometry".into()));
            }
            let shape = spec.shape.normalized();
            let id = alloc_monotonic_u32_tx(
                &tx,
                "next_roi_id",
                "SELECT COALESCE(MAX(id) + 1, 1) FROM rois",
                1,
            )?;
            let color_rgb = spec.color_rgb.unwrap_or_else(|| {
                let c = deterministic_label_color((id as u16).max(1));
                [
                    (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                ]
            });
            let rec = RoiRecord {
                id,
                name: spec.name,
                shape,
                timepoint: spec.timepoint,
                color_rgb,
                visible: true,
                locked: false,
                sort_order: base_order + offset as i32,
            };
            insert_roi_row(&tx, &rec)?;
            created.push(rec);
        }
        tx.commit()?;
        if mark_dirty {
            self.dirty = true;
            let active_after = self.active_roi.clone();
            self.push_undo(RoiUndoOp {
                active_before,
                active_after,
                store_delta: Some(RoiStoreDelta::InsertBatch(created.clone())),
                undo_seq: 0,
                redo_seq: 0,
            });
        }
        Ok(created)
    }
}
