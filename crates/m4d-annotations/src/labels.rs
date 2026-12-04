use crate::error::AnnotationError;
use crate::undo::SegUndoHistory;
use m4d_format::{BRICK_CORE_DIM, LevelInfo};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;

pub const LABEL_CHUNK_DIM: u32 = BRICK_CORE_DIM;
pub const LABEL_CHUNK_VOXELS: usize =
    (LABEL_CHUNK_DIM as usize) * (LABEL_CHUNK_DIM as usize) * (LABEL_CHUNK_DIM as usize);
pub const MAX_LABEL_ID: u16 = u16::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LabelChunkKey {
    pub channel: u32,
    pub t: u32,
    pub lod: u32,
    pub bx: u32,
    pub by: u32,
    pub bz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentationChannel {
    pub id: u32,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabelInfo {
    pub channel_id: u32,
    pub label_id: u16,
    pub name: String,
    pub color_srgb: [f32; 3],
    pub visible: bool,
    pub locked: bool,
    pub sort_order: i32,
}

pub(crate) struct CachedLabelChunk {
    pub voxels: Vec<u16>,
    pub tick: u64,
}

pub struct SegmentationStore {
    pub(crate) conn: Connection,
    pub(crate) dimensions_xyz: [u32; 3],
    pub(crate) levels: Vec<LevelInfo>,
    pub(crate) cache: HashMap<LabelChunkKey, CachedLabelChunk>,
    pub(crate) lru: VecDeque<(LabelChunkKey, u64)>,
    pub(crate) cache_limit_chunks: usize,
    pub(crate) tick: u64,
    pub(crate) undo: SegUndoHistory,
    pub(crate) dirty_channels: HashSet<u32>,
}

impl SegmentationStore {
    pub fn open(
        db_path: &Path,
        dimensions_xyz: [u32; 3],
        levels: Vec<LevelInfo>,
    ) -> Result<Self, AnnotationError> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS channels (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 visible INTEGER NOT NULL,
                 opacity REAL NOT NULL,
                 read_only INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS labels (
                 channel_id INTEGER NOT NULL,
                 label_id INTEGER NOT NULL,
                 name TEXT NOT NULL,
                 r REAL NOT NULL,
                 g REAL NOT NULL,
                 b REAL NOT NULL,
                 visible INTEGER NOT NULL,
                 locked INTEGER NOT NULL DEFAULT 0,
                 sort_order INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (channel_id, label_id)
             );
             CREATE TABLE IF NOT EXISTS chunks (
                 channel_id INTEGER NOT NULL,
                 t INTEGER NOT NULL,
                 lod INTEGER NOT NULL,
                 bx INTEGER NOT NULL,
                 by INTEGER NOT NULL,
                 bz INTEGER NOT NULL,
                 data BLOB NOT NULL,
                 PRIMARY KEY (channel_id, t, lod, bx, by, bz)
             );",
        )?;
        Ok(Self {
            conn,
            dimensions_xyz,
            levels,
            cache: HashMap::new(),
            lru: VecDeque::new(),
            cache_limit_chunks: 256,
            tick: 0,
            undo: SegUndoHistory::default(),
            dirty_channels: HashSet::new(),
        })
    }

    pub fn dimensions_xyz(&self) -> [u32; 3] {
        self.dimensions_xyz
    }

    pub fn levels(&self) -> &[LevelInfo] {
        &self.levels
    }

    pub fn undo_history(&self) -> &SegUndoHistory {
        &self.undo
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
        self.undo.can_undo() || self.undo.can_redo()
    }

    pub fn mark_channel_clean(&mut self, channel_id: u32) {
        self.dirty_channels.remove(&channel_id);
    }

    pub fn mark_all_clean(&mut self) {
        self.dirty_channels.clear();
    }

    pub fn create_channel(&mut self, name: &str) -> Result<SegmentationChannel, AnnotationError> {
        self.create_channel_with_mode(name, false)
    }

    pub fn create_channel_with_mode(
        &mut self,
        name: &str,
        read_only: bool,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let next_id: u32 =
            self.conn
                .query_row("SELECT COALESCE(MAX(id) + 1, 0) FROM channels", [], |r| {
                    r.get(0)
                })?;
        self.conn.execute(
            "INSERT INTO channels (id, name, visible, opacity, read_only) VALUES (?1, ?2, 1, 0.55, ?3)",
            params![next_id, name, i64::from(read_only)],
        )?;
        if !read_only {
            self.dirty_channels.insert(next_id);
        }
        Ok(SegmentationChannel {
            id: next_id,
            name: name.to_string(),
            visible: true,
            opacity: 0.55,
            read_only,
        })
    }

    pub fn list_channels(&self) -> Result<Vec<SegmentationChannel>, AnnotationError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, visible, opacity, read_only FROM channels ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(SegmentationChannel {
                id: r.get(0)?,
                name: r.get(1)?,
                visible: r.get::<_, i64>(2)? != 0,
                opacity: r.get(3)?,
                read_only: r.get::<_, i64>(4)? != 0,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn rename_channel(&mut self, channel_id: u32, name: &str) -> Result<(), AnnotationError> {
        self.conn.execute(
            "UPDATE channels SET name = ?1 WHERE id = ?2",
            params![name, channel_id],
        )?;
        self.dirty_channels.insert(channel_id);
        Ok(())
    }

    pub fn delete_channel(&mut self, channel_id: u32) -> Result<(), AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM chunks WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM labels WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.execute("DELETE FROM channels WHERE id = ?1", params![channel_id])?;
        tx.commit()?;
        self.cache.retain(|k, _| k.channel != channel_id);
        self.dirty_channels.remove(&channel_id);
        Ok(())
    }

    pub fn copy_channel(
        &mut self,
        src_channel_id: u32,
        new_name: &str,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let dst = self.create_channel_with_mode(new_name, false)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO labels (channel_id, label_id, name, r, g, b, visible, locked, sort_order)
             SELECT ?1, label_id, name, r, g, b, visible, locked, sort_order
             FROM labels WHERE channel_id = ?2",
            params![dst.id, src_channel_id],
        )?;
        tx.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data)
             SELECT ?1, t, lod, bx, by, bz, data
             FROM chunks WHERE channel_id = ?2",
            params![dst.id, src_channel_id],
        )?;
        tx.commit()?;
        self.dirty_channels.insert(dst.id);
        Ok(dst)
    }

    pub fn import_sqlite(
        &mut self,
        src_db: &Path,
        name_override: Option<&str>,
        read_only: bool,
    ) -> Result<Vec<SegmentationChannel>, AnnotationError> {
        let src_conn = Connection::open(src_db)?;
        let mut ch_stmt =
            src_conn.prepare("SELECT id, name, visible, opacity FROM channels ORDER BY id")?;
        let src_channels: Vec<(u32, String, bool, f32)> = ch_stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, f32>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut created = Vec::with_capacity(src_channels.len());
        for (idx, (src_id, src_name, visible, opacity)) in src_channels.into_iter().enumerate() {
            let final_name = match name_override {
                Some(ov) if idx == 0 => ov.to_string(),
                Some(ov) => format!("{ov} {}", idx + 1),
                None => src_name,
            };
            let mut ch = self.create_channel_with_mode(&final_name, read_only)?;
            ch.visible = visible;
            ch.opacity = opacity;
            self.set_channel_visibility(ch.id, visible)?;
            self.set_channel_opacity(ch.id, opacity)?;

            let mut lbl_stmt = src_conn.prepare(
                "SELECT label_id, name, r, g, b, visible, locked, sort_order
                 FROM labels WHERE channel_id = ?1",
            )?;
            let lbls: Vec<LabelInfo> = lbl_stmt
                .query_map(params![src_id], |r| {
                    Ok(LabelInfo {
                        channel_id: ch.id,
                        label_id: r.get::<_, u32>(0)? as u16,
                        name: r.get(1)?,
                        color_srgb: [r.get(2)?, r.get(3)?, r.get(4)?],
                        visible: r.get::<_, i64>(5)? != 0,
                        locked: r.get::<_, i64>(6)? != 0,
                        sort_order: r.get(7)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut chk_stmt = src_conn
                .prepare("SELECT t, lod, bx, by, bz, data FROM chunks WHERE channel_id = ?1")?;
            let chunks: Vec<(u32, u32, u32, u32, u32, Vec<u8>)> = chk_stmt
                .query_map(params![src_id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let tx = self.conn.unchecked_transaction()?;
            for info in &lbls {
                tx.execute(
                    "INSERT INTO labels (channel_id, label_id, name, r, g, b, visible, locked, sort_order)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        ch.id,
                        u32::from(info.label_id),
                        info.name,
                        info.color_srgb[0],
                        info.color_srgb[1],
                        info.color_srgb[2],
                        i64::from(info.visible),
                        i64::from(info.locked),
                        info.sort_order,
                    ],
                )?;
            }
            for (t, lod, bx, by, bz, data) in chunks {
                tx.execute(
                    "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![ch.id, t, lod, bx, by, bz, data],
                )?;
            }
            tx.commit()?;
            if read_only {
                self.dirty_channels.remove(&ch.id);
            }
            created.push(ch);
        }
        Ok(created)
    }

    pub fn set_channel_visibility(
        &mut self,
        channel_id: u32,
        visible: bool,
    ) -> Result<(), AnnotationError> {
        self.conn.execute(
            "UPDATE channels SET visible = ?1 WHERE id = ?2",
            params![i64::from(visible), channel_id],
        )?;
        Ok(())
    }

    pub fn set_channel_opacity(
        &mut self,
        channel_id: u32,
        opacity: f32,
    ) -> Result<(), AnnotationError> {
        self.conn.execute(
            "UPDATE channels SET opacity = ?1 WHERE id = ?2",
            params![opacity.clamp(0.0, 1.0), channel_id],
        )?;
        Ok(())
    }

    pub fn allocate_label(
        &mut self,
        channel_id: u32,
        name: Option<&str>,
    ) -> Result<LabelInfo, AnnotationError> {
        let (max_id, max_order): (Option<u32>, Option<i32>) = self.conn.query_row(
            "SELECT MAX(label_id), MAX(sort_order) FROM labels WHERE channel_id = ?1",
            params![channel_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let next = max_id.unwrap_or(0) + 1;
        if next > u32::from(MAX_LABEL_ID) {
            return Err(AnnotationError::LabelOverflow);
        }
        let label_id = next as u16;
        let sort_order = max_order.map_or(0, |v| v + 1);
        let color = deterministic_label_color(label_id);
        let label_name = name
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("Label {label_id}"));
        let info = LabelInfo {
            channel_id,
            label_id,
            name: label_name,
            color_srgb: color,
            visible: true,
            locked: false,
            sort_order,
        };
        self.upsert_label(&info)?;
        Ok(info)
    }

    pub fn upsert_label(&mut self, info: &LabelInfo) -> Result<(), AnnotationError> {
        if info.label_id == 0 {
            return Err(AnnotationError::InvalidInput(
                "label_id 0 is background".into(),
            ));
        }
        self.conn.execute(
            "INSERT INTO labels (channel_id, label_id, name, r, g, b, visible, locked, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(channel_id, label_id) DO UPDATE SET
               name = excluded.name,
               r = excluded.r,
               g = excluded.g,
               b = excluded.b,
               visible = excluded.visible,
               locked = excluded.locked,
               sort_order = excluded.sort_order",
            params![
                info.channel_id,
                u32::from(info.label_id),
                info.name,
                info.color_srgb[0],
                info.color_srgb[1],
                info.color_srgb[2],
                i64::from(info.visible),
                i64::from(info.locked),
                info.sort_order,
            ],
        )?;
        self.dirty_channels.insert(info.channel_id);
        Ok(())
    }

    pub fn list_labels(&self, channel_id: u32) -> Result<Vec<LabelInfo>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT label_id, name, r, g, b, visible, locked, sort_order
             FROM labels WHERE channel_id = ?1 ORDER BY sort_order, label_id",
        )?;
        let rows = stmt.query_map(params![channel_id], |r| {
            Ok(LabelInfo {
                channel_id,
                label_id: r.get::<_, u32>(0)? as u16,
                name: r.get(1)?,
                color_srgb: [r.get(2)?, r.get(3)?, r.get(4)?],
                visible: r.get::<_, i64>(5)? != 0,
                locked: r.get::<_, i64>(6)? != 0,
                sort_order: r.get(7)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn locked_label_ids(&self, channel_id: u32) -> Result<HashSet<u16>, AnnotationError> {
        let mut stmt = self
            .conn
            .prepare("SELECT label_id FROM labels WHERE channel_id = ?1 AND locked != 0")?;
        let rows = stmt.query_map(params![channel_id], |r| Ok(r.get::<_, u32>(0)? as u16))?;
        rows.collect::<Result<HashSet<_>, _>>().map_err(Into::into)
    }

    pub fn reorder_label(
        &mut self,
        channel_id: u32,
        label_id: u16,
        delta: i32,
    ) -> Result<(), AnnotationError> {
        let mut labels = self.list_labels(channel_id)?;
        let Some(pos) = labels.iter().position(|l| l.label_id == label_id) else {
            return Ok(());
        };
        let target = (pos as i32 + delta).clamp(0, labels.len().saturating_sub(1) as i32) as usize;
        if target == pos {
            return Ok(());
        }
        let item = labels.remove(pos);
        labels.insert(target, item);
        let tx = self.conn.unchecked_transaction()?;
        for (idx, lbl) in labels.iter().enumerate() {
            tx.execute(
                "UPDATE labels SET sort_order = ?1 WHERE channel_id = ?2 AND label_id = ?3",
                params![idx as i32, channel_id, u32::from(lbl.label_id)],
            )?;
        }
        tx.commit()?;
        self.dirty_channels.insert(channel_id);
        Ok(())
    }

    pub fn delete_label(
        &mut self,
        channel_id: u32,
        label_id: u16,
        timepoint_count: u32,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let mut touched = HashMap::new();
        for t in 0..timepoint_count {
            for key in self.list_occupied_l0_chunks(channel_id, t)? {
                let mut vox = self.read_chunk(key)?;
                let mut changed = false;
                for v in &mut vox {
                    if *v == label_id {
                        *v = 0;
                        changed = true;
                    }
                }
                if changed {
                    touched.insert(key, vox);
                }
            }
        }
        let dirty = self.apply_l0_edits("Delete Label", touched)?;
        self.conn.execute(
            "DELETE FROM labels WHERE channel_id = ?1 AND label_id = ?2",
            params![channel_id, u32::from(label_id)],
        )?;
        self.dirty_channels.insert(channel_id);
        Ok(dirty)
    }

    pub fn clear_label_at_t(
        &mut self,
        channel_id: u32,
        label_id: u16,
        t: u32,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let mut touched = HashMap::new();
        for key in self.list_occupied_l0_chunks(channel_id, t)? {
            let mut vox = self.read_chunk(key)?;
            let mut changed = false;
            for v in &mut vox {
                if *v == label_id {
                    *v = 0;
                    changed = true;
                }
            }
            if changed {
                touched.insert(key, vox);
            }
        }
        self.apply_l0_edits("Clear Label", touched)
    }

    pub fn clear_all_labels(&mut self, channel_id: u32) -> Result<(), AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM chunks WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.execute(
            "DELETE FROM labels WHERE channel_id = ?1",
            params![channel_id],
        )?;
        tx.commit()?;
        self.cache.retain(|k, _| k.channel != channel_id);
        self.dirty_channels.insert(channel_id);
        Ok(())
    }

    pub fn save_atomic(&self, destination: &Path) -> Result<(), AnnotationError> {
        let parent = destination.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
        let tmp = parent.join(format!(".seg-save-{}.sqlite", uuid::Uuid::new_v4()));
        let escaped = tmp.to_string_lossy().replace('\'', "''");
        self.conn.execute(&format!("VACUUM INTO '{escaped}'"), [])?;
        fs::rename(&tmp, destination).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            AnnotationError::io(destination, e)
        })?;
        Ok(())
    }
}

pub fn deterministic_label_color(label_id: u16) -> [f32; 3] {
    let h = ((u32::from(label_id).wrapping_mul(137_508)) % 360) as f32;
    let s = 0.72f32;
    let v = 0.92f32;
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r + m, g + m, b + m]
}
