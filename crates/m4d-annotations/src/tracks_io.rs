use crate::error::AnnotationError;
use crate::label_io::alloc_monotonic_u32_tx;
use crate::labels::deterministic_label_color;
use crate::sqlite_util::open_sqlite_readonly;
use crate::tracks::{TrackChannel, TrackPoint, TrackRecord, TrackUndoOp, TracksStore};
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::path::Path;

pub(crate) enum TrackColorInit {
    Explicit(Option<[f32; 3]>),
    Deterministic,
}

pub(crate) struct BulkTrackSpec {
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub sort_order: i32,
    pub color: TrackColorInit,
    pub parent_index: Option<usize>,
    pub points: Vec<(u32, [f64; 3])>,
}

pub(crate) struct BulkChannelSpec {
    pub name: String,
    pub visible: bool,
    pub color_srgb: Option<[f32; 3]>,
    pub override_color: bool,
    pub point_radius: f32,
    pub line_width: f32,
    pub trail_length: u32,
    pub all_past: bool,
    pub show_past_centroids: bool,
    pub tracks: Vec<BulkTrackSpec>,
}

impl BulkChannelSpec {
    pub(crate) fn default_with_tracks(name: String, tracks: Vec<BulkTrackSpec>) -> Self {
        Self {
            name,
            visible: true,
            color_srgb: None,
            override_color: false,
            point_radius: 1.5,
            line_width: 1.5,
            trail_length: 10,
            all_past: false,
            show_past_centroids: false,
            tracks,
        }
    }
}

impl TracksStore {
    pub fn import_sqlite(&mut self, src_db: &Path) -> Result<Vec<TrackChannel>, AnnotationError> {
        let src_conn = open_sqlite_readonly(src_db)?;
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

        let mut specs = Vec::with_capacity(src_channels.len());
        for src_ch in src_channels {
            let mut tr_stmt = src_conn.prepare(
                "SELECT id, channel_id, name, visible, locked, sort_order, cr, cg, cb, parent_id
                 FROM tracks WHERE channel_id = ?1 ORDER BY sort_order, id",
            )?;
            let src_tracks: Vec<TrackRecord> = tr_stmt
                .query_map(params![src_ch.id], row_to_track)?
                .collect::<Result<Vec<_>, _>>()?;

            let mut src_id_to_idx = HashMap::with_capacity(src_tracks.len());
            for (idx, st) in src_tracks.iter().enumerate() {
                src_id_to_idx.insert(st.id, idx);
            }

            let mut pt_stmt = src_conn.prepare(
                "SELECT p.track_id, p.t, p.x, p.y, p.z
                 FROM track_points p INNER JOIN tracks tr ON tr.id = p.track_id
                 WHERE tr.channel_id = ?1
                 ORDER BY p.track_id, p.t",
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

            let mut track_points: Vec<Vec<(u32, [f64; 3])>> = vec![Vec::new(); src_tracks.len()];
            for p in pts {
                if let Some(&idx) = src_id_to_idx.get(&p.track_id) {
                    track_points[idx].push((p.t, [p.x, p.y, p.z]));
                }
            }

            let mut track_specs = Vec::with_capacity(src_tracks.len());
            for (idx, st) in src_tracks.into_iter().enumerate() {
                let parent_index = match st.parent_id {
                    None => None,
                    Some(pid) => match src_id_to_idx.get(&pid) {
                        Some(&pidx) => Some(pidx),
                        None => {
                            return Err(AnnotationError::InvalidInput(format!(
                                "imported track {} references missing or cross-channel parent {}",
                                st.id, pid
                            )));
                        }
                    },
                };
                track_specs.push(BulkTrackSpec {
                    name: st.name,
                    visible: st.visible,
                    locked: st.locked,
                    sort_order: st.sort_order,
                    color: TrackColorInit::Explicit(st.color_override),
                    parent_index,
                    points: std::mem::take(&mut track_points[idx]),
                });
            }

            specs.push(BulkChannelSpec {
                name: src_ch.name,
                visible: src_ch.visible,
                color_srgb: Some(src_ch.color_srgb),
                override_color: src_ch.override_color,
                point_radius: src_ch.point_radius,
                line_width: src_ch.line_width,
                trail_length: src_ch.trail_length,
                all_past: src_ch.all_past,
                show_past_centroids: src_ch.show_past_centroids,
                tracks: track_specs,
            });
        }

        self.insert_bulk_channels(specs, false)
    }

    pub(crate) fn insert_bulk_channels(
        &mut self,
        specs: Vec<BulkChannelSpec>,
        mark_dirty: bool,
    ) -> Result<Vec<TrackChannel>, AnnotationError> {
        for spec in &specs {
            validate_bulk_channel(spec)?;
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut created = Vec::with_capacity(specs.len());
        for spec in specs {
            let ch_id = alloc_monotonic_u32_tx(
                &tx,
                "next_channel_id",
                "SELECT COALESCE(MAX(id) + 1, 0) FROM track_channels",
                0,
            )?;
            let col = spec
                .color_srgb
                .unwrap_or_else(|| deterministic_label_color((ch_id as u16).saturating_add(1)));
            tx.execute(
                "INSERT INTO track_channels (id, name, visible, r, g, b, override_color, point_radius, line_width, trail_length, all_past, show_past_centroids)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    ch_id,
                    spec.name,
                    i64::from(spec.visible),
                    col[0],
                    col[1],
                    col[2],
                    i64::from(spec.override_color),
                    spec.point_radius,
                    spec.line_width,
                    spec.trail_length,
                    i64::from(spec.all_past),
                    i64::from(spec.show_past_centroids),
                ],
            )?;

            let mut track_ids = Vec::with_capacity(spec.tracks.len());
            for _ in 0..spec.tracks.len() {
                let tid = alloc_monotonic_u32_tx(
                    &tx,
                    "next_track_id",
                    "SELECT COALESCE(MAX(id) + 1, 1) FROM tracks",
                    1,
                )?;
                track_ids.push(tid);
            }

            for (idx, tspec) in spec.tracks.into_iter().enumerate() {
                let tid = track_ids[idx];
                let color_override = match tspec.color {
                    TrackColorInit::Explicit(c) => c,
                    TrackColorInit::Deterministic => {
                        Some(deterministic_label_color((tid as u16).max(1)))
                    }
                };
                let tr = TrackRecord {
                    id: tid,
                    channel_id: ch_id,
                    name: tspec.name,
                    visible: tspec.visible,
                    locked: tspec.locked,
                    sort_order: tspec.sort_order,
                    color_override,
                    parent_id: tspec.parent_index.map(|pi| track_ids[pi]),
                };
                insert_track_row(&tx, &tr)?;
                for (t, pos) in tspec.points {
                    tx.execute(
                        "INSERT INTO track_points (track_id, t, x, y, z) VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(track_id, t) DO UPDATE SET x=excluded.x, y=excluded.y, z=excluded.z",
                        params![tid, t, pos[0], pos[1], pos[2]],
                    )?;
                }
            }

            created.push(TrackChannel {
                id: ch_id,
                name: spec.name,
                visible: spec.visible,
                color_srgb: col,
                override_color: spec.override_color,
                point_radius: spec.point_radius,
                line_width: spec.line_width,
                trail_length: spec.trail_length,
                all_past: spec.all_past,
                show_past_centroids: spec.show_past_centroids,
            });
        }
        tx.commit()?;
        if mark_dirty {
            for ch in &created {
                self.dirty_channels.insert(ch.id);
            }
        }
        Ok(created)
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
        let Some(op) = self.undo.back().cloned() else {
            return Ok(false);
        };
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
        self.undo.pop_back();
        self.redo.push(op);
        self.dirty_channels.insert(dirty_ch);
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool, AnnotationError> {
        let Some(op) = self.redo.last().cloned() else {
            return Ok(false);
        };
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
        self.redo.pop();
        self.undo.push_back(op);
        self.dirty_channels.insert(dirty_ch);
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

fn validate_bulk_channel(spec: &BulkChannelSpec) -> Result<(), AnnotationError> {
    if let Some(col) = spec.color_srgb
        && !col.iter().all(|c| c.is_finite())
    {
        return Err(AnnotationError::InvalidInput(
            "non-finite track channel color".into(),
        ));
    }
    if !spec.point_radius.is_finite() || !spec.line_width.is_finite() {
        return Err(AnnotationError::InvalidInput(
            "non-finite track channel style".into(),
        ));
    }
    let n = spec.tracks.len();
    for (idx, tr) in spec.tracks.iter().enumerate() {
        if let TrackColorInit::Explicit(Some(col)) = tr.color
            && !col.iter().all(|c| c.is_finite())
        {
            return Err(AnnotationError::InvalidInput(
                "non-finite track color override".into(),
            ));
        }
        if let Some(pi) = tr.parent_index {
            if pi >= n {
                return Err(AnnotationError::InvalidInput(format!(
                    "track parent index {pi} out of bounds"
                )));
            }
            if pi == idx {
                return Err(AnnotationError::InvalidInput(
                    "track cannot be its own parent".into(),
                ));
            }
        }
        for &(_, pos) in &tr.points {
            if !pos.iter().all(|v| v.is_finite()) {
                return Err(AnnotationError::InvalidInput(
                    "non-finite track point coordinates".into(),
                ));
            }
        }
    }
    let mut state = vec![0u8; n];
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        let mut cur = Some(start);
        let mut path = Vec::new();
        while let Some(node) = cur {
            match state[node] {
                1 => {
                    return Err(AnnotationError::InvalidInput(
                        "lineage cycle detected in imported tracks".into(),
                    ));
                }
                2 => break,
                _ => {
                    state[node] = 1;
                    path.push(node);
                    cur = spec.tracks[node].parent_index;
                }
            }
        }
        for node in path {
            state[node] = 2;
        }
    }
    Ok(())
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
