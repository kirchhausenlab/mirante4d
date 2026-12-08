use crate::error::AnnotationError;
use crate::labels::{
    LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey, LabelInfo, MAX_LABEL_ID,
    SegmentationChannel, SegmentationStore,
};
use m4d_format::os::sync_parent_dir;
use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::NamedTempFile;

pub(crate) fn ensure_channel_writable_tx(
    tx: &Transaction<'_>,
    channel_id: u32,
) -> Result<(), AnnotationError> {
    let ro: Option<i64> = tx
        .query_row(
            "SELECT read_only FROM channels WHERE id = ?1",
            params![channel_id],
            |r| r.get(0),
        )
        .optional()?;
    match ro {
        None => Err(AnnotationError::InvalidInput(format!(
            "unknown segmentation channel {channel_id}"
        ))),
        Some(v) if v != 0 => Err(AnnotationError::InvalidInput(format!(
            "segmentation channel {channel_id} is read-only"
        ))),
        Some(_) => Ok(()),
    }
}

pub(crate) fn ensure_channel_writable(
    conn: &Connection,
    channel_id: u32,
) -> Result<(), AnnotationError> {
    let ro: Option<i64> = conn
        .query_row(
            "SELECT read_only FROM channels WHERE id = ?1",
            params![channel_id],
            |r| r.get(0),
        )
        .optional()?;
    match ro {
        None => Err(AnnotationError::InvalidInput(format!(
            "unknown segmentation channel {channel_id}"
        ))),
        Some(v) if v != 0 => Err(AnnotationError::InvalidInput(format!(
            "segmentation channel {channel_id} is read-only"
        ))),
        Some(_) => Ok(()),
    }
}

pub(crate) fn locked_label_ids_tx(
    tx: &Transaction<'_>,
    channel_id: u32,
) -> Result<HashSet<u16>, AnnotationError> {
    let mut stmt =
        tx.prepare("SELECT label_id FROM labels WHERE channel_id = ?1 AND locked != 0")?;
    let rows = stmt.query_map(params![channel_id], |r| Ok(r.get::<_, u32>(0)? as u16))?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(Into::into)
}

pub(crate) fn save_sqlite_atomic(
    conn: &Connection,
    destination: &Path,
) -> Result<(), AnnotationError> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
    let tmp_path = NamedTempFile::new_in(parent)
        .map_err(|e| AnnotationError::io(parent, e))?
        .into_temp_path();
    {
        let mut dst = Connection::open(&tmp_path)?;
        {
            let backup = Backup::new(conn, &mut dst)?;
            backup.run_to_completion(100, Duration::ZERO, None)?;
        }
        dst.close().map_err(|(_, e)| AnnotationError::Sqlite(e))?;
    }
    {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| AnnotationError::io(&tmp_path, e))?;
        file.sync_all()
            .map_err(|e| AnnotationError::io(&tmp_path, e))?;
    }
    tmp_path
        .persist(destination)
        .map_err(|e| AnnotationError::io(destination, e.error))?;
    let _ = sync_parent_dir(destination);
    Ok(())
}

pub(crate) fn downsample_foreground_into(
    child: &[u16],
    parent: &mut [u16],
    child_sub: [u32; 3],
    ratio: [u32; 3],
) {
    let sub_x = LABEL_CHUNK_DIM / ratio[0];
    let sub_y = LABEL_CHUNK_DIM / ratio[1];
    let sub_z = LABEL_CHUNK_DIM / ratio[2];
    let off_x = child_sub[0] * sub_x;
    let off_y = child_sub[1] * sub_y;
    let off_z = child_sub[2] * sub_z;
    let mut samples = [0u16; 8];

    for pz in 0..sub_z {
        for py in 0..sub_y {
            for px in 0..sub_x {
                let mut count = 0usize;
                for sz in 0..ratio[2] {
                    let cz = (pz * ratio[2] + sz) as usize;
                    for sy in 0..ratio[1] {
                        let cy = (py * ratio[1] + sy) as usize;
                        for sx in 0..ratio[0] {
                            let cx = (px * ratio[0] + sx) as usize;
                            let v = child[(cz * 64 + cy) * 64 + cx];
                            if v != 0 && count < 8 {
                                samples[count] = v;
                                count += 1;
                            }
                        }
                    }
                }
                let winner = if count == 0 {
                    0
                } else {
                    foreground_mode(&samples[..count])
                };
                let dx = (off_x + px) as usize;
                let dy = (off_y + py) as usize;
                let dz = (off_z + pz) as usize;
                parent[(dz * 64 + dy) * 64 + dx] = winner;
            }
        }
    }
}

fn foreground_mode(vals: &[u16]) -> u16 {
    let mut best_val = vals[0];
    let mut best_cnt = 1usize;
    for (i, &v) in vals.iter().enumerate() {
        let mut cnt = 1usize;
        for &o in &vals[i + 1..] {
            if o == v {
                cnt += 1;
            }
        }
        if cnt > best_cnt || (cnt == best_cnt && v < best_val) {
            best_cnt = cnt;
            best_val = v;
        }
    }
    best_val
}

pub(crate) fn encode_label_chunk(voxels: &[u16]) -> Result<Vec<u8>, AnnotationError> {
    if voxels.len() != LABEL_CHUNK_VOXELS {
        return Err(AnnotationError::InvalidInput(format!(
            "expected {LABEL_CHUNK_VOXELS} voxels in label chunk, got {}",
            voxels.len()
        )));
    }
    let mut raw = Vec::with_capacity(voxels.len() * 2);
    for &v in voxels {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    zstd::bulk::compress(&raw, 1)
        .map_err(|e| AnnotationError::InvalidInput(format!("zstd compress failed: {e}")))
}

pub(crate) fn decode_label_chunk(blob: &[u8]) -> Result<Vec<u16>, AnnotationError> {
    let expected_bytes = LABEL_CHUNK_VOXELS * 2;
    let raw = zstd::bulk::decompress(blob, expected_bytes)
        .map_err(|e| AnnotationError::InvalidInput(format!("zstd decompress failed: {e}")))?;
    if raw.len() != expected_bytes {
        return Err(AnnotationError::InvalidInput(format!(
            "invalid label chunk payload size: {} bytes (expected {expected_bytes})",
            raw.len()
        )));
    }
    let mut out = Vec::with_capacity(LABEL_CHUNK_VOXELS);
    for &pair in raw.as_chunks::<2>().0 {
        out.push(u16::from_le_bytes(pair));
    }
    Ok(out)
}

pub(crate) fn read_raw_blob_tx(
    tx: &Transaction<'_>,
    key: LabelChunkKey,
) -> Result<Option<Vec<u8>>, AnnotationError> {
    tx.query_row(
        "SELECT data FROM chunks WHERE channel_id=?1 AND t=?2 AND lod=?3 AND bx=?4 AND by=?5 AND bz=?6",
        params![key.channel, key.t, key.lod, key.bx, key.by, key.bz],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

pub(crate) fn write_raw_blob_tx(
    tx: &Transaction<'_>,
    key: LabelChunkKey,
    blob: Option<&[u8]>,
) -> Result<(), AnnotationError> {
    if let Some(data) = blob {
        tx.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(channel_id, t, lod, bx, by, bz) DO UPDATE SET data = excluded.data",
            params![key.channel, key.t, key.lod, key.bx, key.by, key.bz, data],
        )?;
    } else {
        tx.execute(
            "DELETE FROM chunks WHERE channel_id=?1 AND t=?2 AND lod=?3 AND bx=?4 AND by=?5 AND bz=?6",
            params![key.channel, key.t, key.lod, key.bx, key.by, key.bz],
        )?;
    }
    Ok(())
}

pub(crate) fn alloc_monotonic_u32_tx(
    tx: &Transaction<'_>,
    meta_key: &str,
    table_max_sql: &str,
    min_id: u32,
) -> Result<u32, AnnotationError> {
    let stored: Option<i64> = tx
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![meta_key],
            |r| r.get(0),
        )
        .optional()?;
    let table_next: i64 = tx.query_row(table_max_sql, [], |r| r.get(0))?;
    let next = stored
        .unwrap_or(i64::from(min_id))
        .max(table_next)
        .max(i64::from(min_id));
    let next_u32 = u32::try_from(next)
        .map_err(|_| AnnotationError::InvalidInput(format!("ID overflow for {meta_key}")))?;
    let next_stored = next
        .checked_add(1)
        .ok_or_else(|| AnnotationError::InvalidInput(format!("ID overflow for {meta_key}")))?;
    tx.execute(
        "INSERT INTO store_meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![meta_key, next_stored],
    )?;
    Ok(next_u32)
}

pub(crate) fn alloc_label_id_tx(
    tx: &Transaction<'_>,
    channel_id: u32,
) -> Result<u16, AnnotationError> {
    let meta_key = format!("next_label_id:{channel_id}");
    let stored: Option<i64> = tx
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![&meta_key],
            |r| r.get(0),
        )
        .optional()?;
    let table_max: Option<i64> = tx.query_row(
        "SELECT MAX(label_id) FROM labels WHERE channel_id = ?1",
        params![channel_id],
        |r| r.get(0),
    )?;
    let table_next = table_max.map_or(1, |m| m.saturating_add(1));
    let next = stored.unwrap_or(1).max(table_next).max(1);
    if next > i64::from(MAX_LABEL_ID) {
        return Err(AnnotationError::LabelOverflow);
    }
    tx.execute(
        "INSERT INTO store_meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![&meta_key, next + 1],
    )?;
    Ok(next as u16)
}

pub(crate) fn advance_meta_at_least_tx(
    tx: &Transaction<'_>,
    meta_key: &str,
    min_next: i64,
) -> Result<(), AnnotationError> {
    let stored: Option<i64> = tx
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![meta_key],
            |r| r.get(0),
        )
        .optional()?;
    let target = stored.map_or(min_next, |cur| cur.max(min_next));
    tx.execute(
        "INSERT INTO store_meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![meta_key, target],
    )?;
    Ok(())
}

pub(crate) fn seed_seg_store_meta(conn: &Connection) -> Result<(), AnnotationError> {
    let tx = conn.unchecked_transaction()?;
    let next_ch: i64 = tx.query_row("SELECT COALESCE(MAX(id) + 1, 0) FROM channels", [], |r| {
        r.get(0)
    })?;
    advance_meta_at_least_tx(&tx, "next_channel_id", next_ch)?;
    let mut stmt = tx.prepare(
        "SELECT c.id, COALESCE(MAX(l.label_id) + 1, 1)
         FROM channels c
         LEFT JOIN labels l ON l.channel_id = c.id
         GROUP BY c.id",
    )?;
    let pairs: Vec<(u32, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for (ch_id, next_lbl) in pairs {
        advance_meta_at_least_tx(&tx, &format!("next_label_id:{ch_id}"), next_lbl)?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn seed_tracks_store_meta(conn: &Connection) -> Result<(), AnnotationError> {
    let tx = conn.unchecked_transaction()?;
    let next_ch: i64 = tx.query_row(
        "SELECT COALESCE(MAX(id) + 1, 0) FROM track_channels",
        [],
        |r| r.get(0),
    )?;
    advance_meta_at_least_tx(&tx, "next_channel_id", next_ch)?;
    let next_tr: i64 = tx.query_row("SELECT COALESCE(MAX(id) + 1, 1) FROM tracks", [], |r| {
        r.get(0)
    })?;
    advance_meta_at_least_tx(&tx, "next_track_id", next_tr)?;
    tx.commit()?;
    Ok(())
}

struct ImportedSegChannel {
    name: String,
    visible: bool,
    opacity: f32,
    labels: Vec<LabelInfo>,
    chunks: Vec<(u32, u32, u32, u32, u32, Vec<u8>)>,
}

impl SegmentationStore {
    pub fn copy_channel(
        &mut self,
        src_channel_id: u32,
        new_name: &str,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let tx = self.conn.unchecked_transaction()?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM channels WHERE id = ?1",
                params![src_channel_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(AnnotationError::InvalidInput(format!(
                "unknown segmentation channel {src_channel_id}"
            )));
        }
        let dst_id = alloc_monotonic_u32_tx(
            &tx,
            "next_channel_id",
            "SELECT COALESCE(MAX(id) + 1, 0) FROM channels",
            0,
        )?;
        tx.execute(
            "INSERT INTO channels (id, name, visible, opacity, read_only) VALUES (?1, ?2, 1, 0.55, 0)",
            params![dst_id, new_name],
        )?;
        tx.execute(
            "INSERT INTO labels (channel_id, label_id, name, r, g, b, visible, locked, sort_order)
             SELECT ?1, label_id, name, r, g, b, visible, locked, sort_order
             FROM labels WHERE channel_id = ?2",
            params![dst_id, src_channel_id],
        )?;
        let dst_next_lbl: i64 = tx.query_row(
            "SELECT COALESCE(MAX(label_id) + 1, 1) FROM labels WHERE channel_id = ?1",
            params![dst_id],
            |r| r.get(0),
        )?;
        advance_meta_at_least_tx(&tx, &format!("next_label_id:{dst_id}"), dst_next_lbl)?;
        tx.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data)
             SELECT ?1, t, lod, bx, by, bz, data
             FROM chunks WHERE channel_id = ?2",
            params![dst_id, src_channel_id],
        )?;
        tx.commit()?;
        self.dirty_channels.insert(dst_id);
        Ok(SegmentationChannel {
            id: dst_id,
            name: new_name.to_string(),
            visible: true,
            opacity: 0.55,
            read_only: false,
        })
    }

    pub fn import_sqlite(
        &mut self,
        src_db: &Path,
        name_override: Option<&str>,
        read_only: bool,
    ) -> Result<Vec<SegmentationChannel>, AnnotationError> {
        if !src_db.exists() {
            return Err(AnnotationError::io(
                src_db,
                std::io::Error::new(std::io::ErrorKind::NotFound, "sqlite file not found"),
            ));
        }
        let src_conn = Connection::open_with_flags(
            src_db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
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

        let mut imported = Vec::with_capacity(src_channels.len());
        for (idx, (src_id, src_name, visible, opacity)) in src_channels.into_iter().enumerate() {
            if !opacity.is_finite() {
                return Err(AnnotationError::InvalidInput(format!(
                    "non-finite opacity in imported channel {src_id}"
                )));
            }
            let final_name = match name_override {
                Some(ov) if idx == 0 => ov.to_string(),
                Some(ov) => format!("{ov} {}", idx + 1),
                None => src_name,
            };
            let mut lbl_stmt = src_conn.prepare(
                "SELECT label_id, name, r, g, b, visible, locked, sort_order
                 FROM labels WHERE channel_id = ?1",
            )?;
            let raw_lbls: Vec<(i64, String, [f32; 3], bool, bool, i32)> = lbl_stmt
                .query_map(params![src_id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        [r.get(2)?, r.get(3)?, r.get(4)?],
                        r.get::<_, i64>(5)? != 0,
                        r.get::<_, i64>(6)? != 0,
                        r.get::<_, i32>(7)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut labels = Vec::with_capacity(raw_lbls.len());
            for (raw_id, name, color_srgb, lbl_vis, locked, sort_order) in raw_lbls {
                if !(1..=i64::from(MAX_LABEL_ID)).contains(&raw_id) {
                    return Err(AnnotationError::InvalidInput(format!(
                        "invalid imported label_id {raw_id} (expected 1..={MAX_LABEL_ID})"
                    )));
                }
                if !color_srgb.iter().all(|c| c.is_finite()) {
                    return Err(AnnotationError::InvalidInput(format!(
                        "non-finite color in imported label {raw_id}"
                    )));
                }
                labels.push(LabelInfo {
                    channel_id: 0,
                    label_id: raw_id as u16,
                    name,
                    color_srgb,
                    visible: lbl_vis,
                    locked,
                    sort_order,
                });
            }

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
            for (_, _, _, _, _, data) in &chunks {
                let _ = decode_label_chunk(data)?;
            }

            imported.push(ImportedSegChannel {
                name: final_name,
                visible,
                opacity: opacity.clamp(0.0, 1.0),
                labels,
                chunks,
            });
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut created = Vec::with_capacity(imported.len());
        for ch_spec in imported {
            let ch_id = alloc_monotonic_u32_tx(
                &tx,
                "next_channel_id",
                "SELECT COALESCE(MAX(id) + 1, 0) FROM channels",
                0,
            )?;
            tx.execute(
                "INSERT INTO channels (id, name, visible, opacity, read_only) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    ch_id,
                    ch_spec.name,
                    i64::from(ch_spec.visible),
                    ch_spec.opacity,
                    i64::from(read_only),
                ],
            )?;
            let mut max_lbl: i64 = 0;
            for info in &ch_spec.labels {
                max_lbl = max_lbl.max(i64::from(info.label_id));
                tx.execute(
                    "INSERT INTO labels (channel_id, label_id, name, r, g, b, visible, locked, sort_order)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        ch_id,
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
            advance_meta_at_least_tx(&tx, &format!("next_label_id:{ch_id}"), max_lbl + 1)?;
            for (t, lod, bx, by, bz, data) in ch_spec.chunks {
                tx.execute(
                    "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![ch_id, t, lod, bx, by, bz, data],
                )?;
            }
            created.push(SegmentationChannel {
                id: ch_id,
                name: ch_spec.name,
                visible: ch_spec.visible,
                opacity: ch_spec.opacity,
                read_only,
            });
        }
        tx.commit()?;
        if !read_only {
            for ch in &created {
                self.dirty_channels.insert(ch.id);
            }
        }
        Ok(created)
    }
}
