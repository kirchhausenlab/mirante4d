use crate::error::AnnotationError;
use crate::rois::{ActiveRoi, RoiRecord, RoiShape, RoiStore};
use rusqlite::{Connection, params};

#[derive(Debug, Clone)]
pub(crate) enum RoiStoreDelta {
    Insert(RoiRecord),
    InsertBatch(Vec<RoiRecord>),
    Replace {
        before: RoiRecord,
        after: RoiRecord,
    },
    Delete(RoiRecord),
    DeleteMany(Vec<RoiRecord>),
    Reorder {
        before: Vec<(u32, i32)>,
        after: Vec<(u32, i32)>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct RoiUndoOp {
    pub active_before: Option<ActiveRoi>,
    pub active_after: Option<ActiveRoi>,
    pub store_delta: Option<RoiStoreDelta>,
    pub undo_seq: u64,
    pub redo_seq: u64,
}

impl RoiStore {
    pub fn undo(&mut self) -> Result<bool, AnnotationError> {
        let Some(op) = self.undo.back().cloned() else {
            return Ok(false);
        };
        if let Some(ref delta) = op.store_delta {
            self.ensure_delta_unlocked(delta)?;
            let tx = self.conn.unchecked_transaction()?;
            apply_delta_undo(&tx, delta)?;
            tx.commit()?;
            self.dirty = true;
        }
        self.active_roi = op.active_before.clone();
        if let Some(mut popped) = self.undo.pop_back() {
            popped.redo_seq = self.clock.next_seq();
            self.redo.push(popped);
        }
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool, AnnotationError> {
        if self.top_valid_redo_seq().is_none() {
            return Ok(false);
        }
        let Some(op) = self.redo.last().cloned() else {
            return Ok(false);
        };
        if let Some(ref delta) = op.store_delta {
            self.ensure_delta_unlocked(delta)?;
            let tx = self.conn.unchecked_transaction()?;
            apply_delta_redo(&tx, delta)?;
            tx.commit()?;
            self.dirty = true;
        }
        self.active_roi = op.active_after.clone();
        if let Some(mut popped) = self.redo.pop() {
            popped.undo_seq = self.clock.next_seq();
            popped.redo_seq = 0;
            self.undo.push_back(popped);
        }
        Ok(true)
    }

    fn ensure_delta_unlocked(&self, delta: &RoiStoreDelta) -> Result<(), AnnotationError> {
        let check = |id: u32| -> Result<(), AnnotationError> {
            if self.get_roi(id)?.is_some_and(|r| r.locked) {
                return Err(AnnotationError::InvalidInput(
                    "cannot undo or redo edits affecting a locked ROI".into(),
                ));
            }
            Ok(())
        };
        match delta {
            RoiStoreDelta::Insert(r) | RoiStoreDelta::Delete(r) => check(r.id),
            RoiStoreDelta::InsertBatch(rs) | RoiStoreDelta::DeleteMany(rs) => {
                for r in rs {
                    check(r.id)?;
                }
                Ok(())
            }
            RoiStoreDelta::Replace { before, after } => {
                if before.locked == after.locked {
                    check(before.id)?;
                }
                Ok(())
            }
            RoiStoreDelta::Reorder { .. } => Ok(()),
        }
    }

    pub(crate) fn push_undo(&mut self, mut op: RoiUndoOp) {
        self.redo.clear();
        op.undo_seq = self.clock.next_edit_seq();
        op.redo_seq = 0;
        self.undo.push_back(op);
        while self.undo.len() > self.max_undo {
            self.undo.pop_front();
        }
    }
}

fn apply_delta_undo(
    tx: &rusqlite::Transaction<'_>,
    delta: &RoiStoreDelta,
) -> Result<(), AnnotationError> {
    match delta {
        RoiStoreDelta::Insert(r) => {
            tx.execute("DELETE FROM rois WHERE id = ?1", params![r.id])?;
        }
        RoiStoreDelta::InsertBatch(rs) => {
            for r in rs {
                tx.execute("DELETE FROM rois WHERE id = ?1", params![r.id])?;
            }
        }
        RoiStoreDelta::Replace { before, .. } => {
            update_roi_row(tx, before)?;
        }
        RoiStoreDelta::Delete(r) => {
            insert_roi_row(tx, r)?;
        }
        RoiStoreDelta::DeleteMany(rs) => {
            for r in rs {
                insert_roi_row(tx, r)?;
            }
        }
        RoiStoreDelta::Reorder { before, .. } => {
            for &(id, order) in before {
                tx.execute(
                    "UPDATE rois SET sort_order = ?1 WHERE id = ?2",
                    params![order, id],
                )?;
            }
        }
    }
    Ok(())
}

fn apply_delta_redo(
    tx: &rusqlite::Transaction<'_>,
    delta: &RoiStoreDelta,
) -> Result<(), AnnotationError> {
    match delta {
        RoiStoreDelta::Insert(r) => {
            insert_roi_row(tx, r)?;
        }
        RoiStoreDelta::InsertBatch(rs) => {
            for r in rs {
                insert_roi_row(tx, r)?;
            }
        }
        RoiStoreDelta::Replace { after, .. } => {
            update_roi_row(tx, after)?;
        }
        RoiStoreDelta::Delete(r) => {
            tx.execute("DELETE FROM rois WHERE id = ?1", params![r.id])?;
        }
        RoiStoreDelta::DeleteMany(rs) => {
            for r in rs {
                tx.execute("DELETE FROM rois WHERE id = ?1", params![r.id])?;
            }
        }
        RoiStoreDelta::Reorder { after, .. } => {
            for &(id, order) in after {
                tx.execute(
                    "UPDATE rois SET sort_order = ?1 WHERE id = ?2",
                    params![order, id],
                )?;
            }
        }
    }
    Ok(())
}

pub(crate) fn row_to_roi(
    r: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<RoiRecord, AnnotationError>> {
    let id: u32 = r.get(0)?;
    let name: String = r.get(1)?;
    let kind: String = r.get(2)?;
    let a = [r.get(3)?, r.get(4)?, r.get(5)?];
    let b = [r.get(6)?, r.get(7)?, r.get(8)?];
    let q = [r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?];
    let thickness: u32 = r.get(13)?;
    let timepoint: Option<u32> = r.get(14)?;
    let color_rgb = [
        r.get::<_, u8>(15)?,
        r.get::<_, u8>(16)?,
        r.get::<_, u8>(17)?,
    ];
    let visible = r.get::<_, i64>(18)? != 0;
    let locked = r.get::<_, i64>(19)? != 0;
    let sort_order: i32 = r.get(20)?;
    Ok(
        RoiShape::from_db(&kind, a, b, thickness, q).map(|shape| RoiRecord {
            id,
            name,
            shape,
            timepoint,
            color_rgb,
            visible,
            locked,
            sort_order,
        }),
    )
}

pub(crate) fn insert_roi_row(conn: &Connection, rec: &RoiRecord) -> Result<(), AnnotationError> {
    let (kind, a, b, thickness, q) = rec.shape.db_parts();
    conn.execute(
        "INSERT INTO rois (id, name, kind, ax, ay, az, bx, by, bz, qx, qy, qz, qw, thickness_voxels, timepoint, color_r, color_g, color_b, visible, locked, sort_order)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
        params![
            rec.id,
            rec.name,
            kind,
            a[0],
            a[1],
            a[2],
            b[0],
            b[1],
            b[2],
            q[0],
            q[1],
            q[2],
            q[3],
            thickness,
            rec.timepoint,
            rec.color_rgb[0],
            rec.color_rgb[1],
            rec.color_rgb[2],
            i64::from(rec.visible),
            i64::from(rec.locked),
            rec.sort_order,
        ],
    )?;
    Ok(())
}

pub(crate) fn update_roi_row(conn: &Connection, rec: &RoiRecord) -> Result<(), AnnotationError> {
    let (kind, a, b, thickness, q) = rec.shape.db_parts();
    conn.execute(
        "UPDATE rois SET name=?1, kind=?2, ax=?3, ay=?4, az=?5, bx=?6, by=?7, bz=?8, qx=?9, qy=?10, qz=?11, qw=?12, thickness_voxels=?13, timepoint=?14, color_r=?15, color_g=?16, color_b=?17, visible=?18, locked=?19, sort_order=?20 WHERE id=?21",
        params![
            rec.name,
            kind,
            a[0],
            a[1],
            a[2],
            b[0],
            b[1],
            b[2],
            q[0],
            q[1],
            q[2],
            q[3],
            thickness,
            rec.timepoint,
            rec.color_rgb[0],
            rec.color_rgb[1],
            rec.color_rgb[2],
            i64::from(rec.visible),
            i64::from(rec.locked),
            rec.sort_order,
            rec.id,
        ],
    )?;
    Ok(())
}
