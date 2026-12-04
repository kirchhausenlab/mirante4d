use crate::error::AnnotationError;
use crate::tracks::{TrackChannel, TrackPoint, TrackRecord, TrackUndoOp, TracksStore};
use rusqlite::{Connection, params};
use std::path::Path;

impl TracksStore {
    pub fn import_sqlite(&mut self, src_db: &Path) -> Result<Vec<TrackChannel>, AnnotationError> {
        let src_conn = Connection::open(src_db)?;
        let mut ch_stmt = src_conn.prepare(
            "SELECT id, name, visible, r, g, b, override_color, point_radius, line_width, trail_length, all_past, show_past_centroids
             FROM track_channels ORDER BY id",
        )?;
        let src_channels: Vec<TrackChannel> = ch_stmt
            .query_map([], |r| {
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
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut created = Vec::with_capacity(src_channels.len());
        for src_ch in src_channels {
            let mut ch = self.create_channel(&src_ch.name)?;
            ch.visible = src_ch.visible;
            ch.color_srgb = src_ch.color_srgb;
            ch.override_color = src_ch.override_color;
            ch.point_radius = src_ch.point_radius;
            ch.line_width = src_ch.line_width;
            ch.trail_length = src_ch.trail_length;
            ch.all_past = src_ch.all_past;
            ch.show_past_centroids = src_ch.show_past_centroids;
            self.update_channel_style(&ch)?;

            let mut tr_stmt = src_conn.prepare(
                "SELECT id, channel_id, name, visible, locked, sort_order, cr, cg, cb, parent_id
                 FROM tracks WHERE channel_id = ?1 ORDER BY sort_order, id",
            )?;
            let src_tracks: Vec<TrackRecord> = tr_stmt
                .query_map(params![src_ch.id], row_to_track)?
                .collect::<Result<Vec<_>, _>>()?;

            let mut id_map = std::collections::HashMap::new();
            for st in &src_tracks {
                let mut tr = self.create_track(ch.id, Some(&st.name), None)?;
                tr.visible = st.visible;
                tr.locked = st.locked;
                tr.sort_order = st.sort_order;
                tr.color_override = st.color_override;
                update_track_row(&self.conn, &tr)?;
                id_map.insert(st.id, tr.id);
            }

            let mut pt_stmt = src_conn.prepare(
                "SELECT p.track_id, p.t, p.x, p.y, p.z
                 FROM track_points p INNER JOIN tracks tr ON tr.id = p.track_id
                 WHERE tr.channel_id = ?1",
            )?;
            let pts: Vec<TrackPoint> = pt_stmt
                .query_map(params![src_ch.id], |r| {
                    Ok(TrackPoint {
                        track_id: r.get(0)?,
                        t: r.get(1)?,
                        x: r.get(2)?,
                        y: r.get(3)?,
                        z: r.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let tx = self.conn.unchecked_transaction()?;
            for p in pts {
                if let Some(&new_tid) = id_map.get(&p.track_id) {
                    tx.execute(
                        "INSERT INTO track_points (track_id, t, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![new_tid, p.t, p.x, p.y, p.z],
                    )?;
                }
            }
            tx.commit()?;
            self.dirty_channels.remove(&ch.id);
            created.push(ch);
        }
        Ok(created)
    }

    pub fn undo(&mut self) -> Result<bool, AnnotationError> {
        let Some(op) = self.undo.pop_back() else {
            return Ok(false);
        };
        match &op {
            TrackUndoOp::CreateTrack(tr) => {
                self.conn
                    .execute("DELETE FROM track_points WHERE track_id=?1", params![tr.id])?;
                self.conn
                    .execute("DELETE FROM tracks WHERE id=?1", params![tr.id])?;
                self.dirty_channels.insert(tr.channel_id);
            }
            TrackUndoOp::DeleteTrack { track, points } => {
                insert_track_row(&self.conn, track)?;
                for p in points {
                    self.conn.execute(
                        "INSERT INTO track_points (track_id, t, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![p.track_id, p.t, p.x, p.y, p.z],
                    )?;
                }
                self.dirty_channels.insert(track.channel_id);
            }
            TrackUndoOp::SetPoint {
                track_id,
                t,
                before,
                ..
            } => {
                apply_point_opt(&self.conn, *track_id, *t, *before)?;
                if let Some(tr) = self.get_track(*track_id)? {
                    self.dirty_channels.insert(tr.channel_id);
                }
            }
            TrackUndoOp::UpdateTrackMeta { before, .. } => {
                update_track_row(&self.conn, before)?;
                self.dirty_channels.insert(before.channel_id);
            }
        }
        self.redo.push(op);
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool, AnnotationError> {
        let Some(op) = self.redo.pop() else {
            return Ok(false);
        };
        match &op {
            TrackUndoOp::CreateTrack(tr) => {
                insert_track_row(&self.conn, tr)?;
                self.dirty_channels.insert(tr.channel_id);
            }
            TrackUndoOp::DeleteTrack { track, .. } => {
                self.conn.execute(
                    "DELETE FROM track_points WHERE track_id=?1",
                    params![track.id],
                )?;
                self.conn
                    .execute("DELETE FROM tracks WHERE id=?1", params![track.id])?;
                self.dirty_channels.insert(track.channel_id);
            }
            TrackUndoOp::SetPoint {
                track_id, t, after, ..
            } => {
                apply_point_opt(&self.conn, *track_id, *t, *after)?;
                if let Some(tr) = self.get_track(*track_id)? {
                    self.dirty_channels.insert(tr.channel_id);
                }
            }
            TrackUndoOp::UpdateTrackMeta { after, .. } => {
                update_track_row(&self.conn, after)?;
                self.dirty_channels.insert(after.channel_id);
            }
        }
        self.undo.push_back(op);
        Ok(true)
    }

    pub(crate) fn push_undo(&mut self, op: TrackUndoOp) {
        self.redo.clear();
        self.undo.push_back(op);
        while self.undo.len() > self.max_undo {
            self.undo.pop_front();
        }
    }
}

pub(crate) fn row_to_track(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRecord> {
    let cr: Option<f32> = r.get(6)?;
    let cg: Option<f32> = r.get(7)?;
    let cb: Option<f32> = r.get(8)?;
    let color_override = match (cr, cg, cb) {
        (Some(r), Some(g), Some(b)) => Some([r, g, b]),
        _ => None,
    };
    Ok(TrackRecord {
        id: r.get(0)?,
        channel_id: r.get(1)?,
        name: r.get(2)?,
        visible: r.get::<_, i64>(3)? != 0,
        locked: r.get::<_, i64>(4)? != 0,
        sort_order: r.get(5)?,
        color_override,
        parent_id: r.get(9)?,
    })
}

pub(crate) fn insert_track_row(conn: &Connection, tr: &TrackRecord) -> Result<(), AnnotationError> {
    let (cr, cg, cb) = tr
        .color_override
        .map_or((None, None, None), |c| (Some(c[0]), Some(c[1]), Some(c[2])));
    conn.execute(
        "INSERT INTO tracks (id, channel_id, name, visible, locked, sort_order, cr, cg, cb, parent_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            tr.id,
            tr.channel_id,
            tr.name,
            i64::from(tr.visible),
            i64::from(tr.locked),
            tr.sort_order,
            cr,
            cg,
            cb,
            tr.parent_id
        ],
    )?;
    Ok(())
}

pub(crate) fn update_track_row(conn: &Connection, tr: &TrackRecord) -> Result<(), AnnotationError> {
    let (cr, cg, cb) = tr
        .color_override
        .map_or((None, None, None), |c| (Some(c[0]), Some(c[1]), Some(c[2])));
    conn.execute(
        "UPDATE tracks SET name=?1, visible=?2, locked=?3, sort_order=?4, cr=?5, cg=?6, cb=?7, parent_id=?8 WHERE id=?9",
        params![
            tr.name,
            i64::from(tr.visible),
            i64::from(tr.locked),
            tr.sort_order,
            cr,
            cg,
            cb,
            tr.parent_id,
            tr.id
        ],
    )?;
    Ok(())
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
