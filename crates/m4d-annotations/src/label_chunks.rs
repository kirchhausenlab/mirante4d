use crate::error::AnnotationError;
use crate::label_io::{
    decode_label_chunk, downsample_foreground_into, encode_label_chunk, ensure_channel_writable_tx,
    locked_label_ids_tx, read_raw_blob_tx, write_raw_blob_tx,
};
use crate::labels::{
    CachedLabelChunk, LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey, SegmentationStore,
};
use crate::undo::{ChunkDelta, SegUndoStep};
use rusqlite::{OptionalExtension, Transaction, params};
use std::collections::{HashMap, HashSet};

struct UndoApplyResult {
    all_dirty: Vec<LabelChunkKey>,
    staged: HashMap<LabelChunkKey, Vec<u16>>,
    touched_channels: HashSet<u32>,
}

impl SegmentationStore {
    pub fn pick_label_at(
        &mut self,
        channel_id: u32,
        t: u32,
        voxel: [u32; 3],
    ) -> Result<u16, AnnotationError> {
        let [nx, ny, nz] = self.dimensions_xyz;
        if voxel[0] >= nx || voxel[1] >= ny || voxel[2] >= nz {
            return Ok(0);
        }
        let key = LabelChunkKey {
            channel: channel_id,
            t,
            lod: 0,
            bx: voxel[0] / LABEL_CHUNK_DIM,
            by: voxel[1] / LABEL_CHUNK_DIM,
            bz: voxel[2] / LABEL_CHUNK_DIM,
        };
        let chunk = self.read_chunk(key)?;
        let lx = (voxel[0] % LABEL_CHUNK_DIM) as usize;
        let ly = (voxel[1] % LABEL_CHUNK_DIM) as usize;
        let lz = (voxel[2] % LABEL_CHUNK_DIM) as usize;
        Ok(chunk[(lz * 64 + ly) * 64 + lx])
    }

    pub fn read_chunk(&mut self, key: LabelChunkKey) -> Result<Vec<u16>, AnnotationError> {
        if let Some(entry) = self.cache.get_mut(&key) {
            self.tick = self.tick.wrapping_add(1);
            let tick = self.tick;
            entry.tick = tick;
            let voxels = entry.voxels.clone();
            self.lru.push_back((key, tick));
            self.maybe_compact_lru();
            return Ok(voxels);
        }
        let blob = self.read_raw_chunk_blob(key)?;
        let voxels = match blob {
            Some(b) => decode_label_chunk(&b)?,
            None => vec![0u16; LABEL_CHUNK_VOXELS],
        };
        self.insert_cache(key, voxels.clone());
        Ok(voxels)
    }

    pub fn peek_cached_voxel(&self, channel_id: u32, t: u32, voxel: [u32; 3]) -> u16 {
        self.peek_cached_voxel_at_lod(channel_id, t, 0, voxel)
            .unwrap_or(0)
    }

    pub fn peek_cached_voxel_at_lod(
        &self,
        channel_id: u32,
        t: u32,
        lod: u32,
        full_voxel: [u32; 3],
    ) -> Option<u16> {
        let [nx, ny, nz] = self.dimensions_xyz;
        if full_voxel[0] >= nx || full_voxel[1] >= ny || full_voxel[2] >= nz {
            return None;
        }
        let level = self.levels.get(lod as usize)?;
        let lx_full = full_voxel[0] / level.scale_xyz[0].max(1);
        let ly_full = full_voxel[1] / level.scale_xyz[1].max(1);
        let lz_full = full_voxel[2] / level.scale_xyz[2].max(1);
        let key = LabelChunkKey {
            channel: channel_id,
            t,
            lod,
            bx: lx_full / LABEL_CHUNK_DIM,
            by: ly_full / LABEL_CHUNK_DIM,
            bz: lz_full / LABEL_CHUNK_DIM,
        };
        let entry = self.cache.get(&key)?;
        let lx = (lx_full % LABEL_CHUNK_DIM) as usize;
        let ly = (ly_full % LABEL_CHUNK_DIM) as usize;
        let lz = (lz_full % LABEL_CHUNK_DIM) as usize;
        Some(entry.voxels[(lz * 64 + ly) * 64 + lx])
    }

    pub fn list_occupied_chunks(
        &self,
        channel_id: u32,
        t: u32,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT lod, bx, by, bz FROM chunks WHERE channel_id = ?1 AND t = ?2 ORDER BY lod DESC",
        )?;
        let rows = stmt.query_map(params![channel_id, t], |r| {
            Ok(LabelChunkKey {
                channel: channel_id,
                t,
                lod: r.get(0)?,
                bx: r.get(1)?,
                by: r.get(2)?,
                bz: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn list_occupied_l0_chunks(
        &self,
        channel_id: u32,
        t: u32,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        self.list_occupied_chunks_at_lod(channel_id, t, 0)
    }

    pub fn list_occupied_chunks_at_lod(
        &self,
        channel_id: u32,
        t: u32,
        lod: u32,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT bx, by, bz FROM chunks WHERE channel_id = ?1 AND t = ?2 AND lod = ?3",
        )?;
        let rows = stmt.query_map(params![channel_id, t, lod], |r| {
            Ok(LabelChunkKey {
                channel: channel_id,
                t,
                lod,
                bx: r.get(0)?,
                by: r.get(1)?,
                bz: r.get(2)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub(crate) fn list_all_occupied_l0_chunks(
        &self,
        channel_id: u32,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let mut stmt = self
            .conn
            .prepare("SELECT t, bx, by, bz FROM chunks WHERE channel_id = ?1 AND lod = 0")?;
        let rows = stmt.query_map(params![channel_id], |r| {
            Ok(LabelChunkKey {
                channel: channel_id,
                t: r.get(0)?,
                lod: 0,
                bx: r.get(1)?,
                by: r.get(2)?,
                bz: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn count_occupied_chunks_by_lod(
        &self,
        channel_id: u32,
        t: u32,
    ) -> Result<Vec<(u32, usize)>, AnnotationError> {
        let mut stmt = self.conn.prepare(
            "SELECT lod, COUNT(*) FROM chunks WHERE channel_id = ?1 AND t = ?2 GROUP BY lod",
        )?;
        let rows = stmt.query_map(params![channel_id, t], |r| {
            Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn apply_l0_edits(
        &mut self,
        step_label: &str,
        modified_chunks: HashMap<LabelChunkKey, Vec<u16>>,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        self.apply_l0_edits_inner(Some(step_label), modified_chunks)
    }

    pub fn write_l0_chunks_no_undo(
        &mut self,
        modified_chunks: HashMap<LabelChunkKey, Vec<u16>>,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        self.apply_l0_edits_inner(None, modified_chunks)
    }

    fn apply_l0_edits_inner(
        &mut self,
        step_label: Option<&str>,
        modified_chunks: HashMap<LabelChunkKey, Vec<u16>>,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        if modified_chunks.is_empty() {
            return Ok(Vec::new());
        }
        for (key, voxels) in &modified_chunks {
            if key.lod != 0 {
                return Err(AnnotationError::InvalidInput(format!(
                    "apply_l0_edits requires lod 0, got {}",
                    key.lod
                )));
            }
            if voxels.len() != LABEL_CHUNK_VOXELS {
                return Err(AnnotationError::InvalidInput(format!(
                    "expected {LABEL_CHUNK_VOXELS} voxels in label chunk, got {}",
                    voxels.len()
                )));
            }
        }

        let record_undo = step_label.is_some();
        let mut deltas = if record_undo {
            Vec::with_capacity(modified_chunks.len())
        } else {
            Vec::new()
        };
        let mut l0_keys = Vec::with_capacity(modified_chunks.len());
        let mut staged: HashMap<LabelChunkKey, Vec<u16>> =
            HashMap::with_capacity(modified_chunks.len());
        let mut touched_channels = HashSet::new();

        let (all_dirty, staged) = {
            let tx = self.conn.unchecked_transaction()?;
            let mut checked_channels = HashSet::new();
            for key in modified_chunks.keys() {
                if checked_channels.insert(key.channel) {
                    ensure_channel_writable_tx(&tx, key.channel)?;
                }
            }
            for (key, voxels) in modified_chunks {
                let before = read_raw_blob_tx(&tx, key)?;
                let is_empty = voxels.iter().all(|&v| v == 0);
                let after = if is_empty {
                    None
                } else {
                    Some(encode_label_chunk(&voxels)?)
                };
                if before == after {
                    continue;
                }
                write_raw_blob_tx(&tx, key, after.as_deref())?;
                if record_undo {
                    deltas.push(ChunkDelta { key, before, after });
                }
                l0_keys.push(key);
                touched_channels.insert(key.channel);
                staged.insert(key, voxels);
            }
            let mut all_dirty = l0_keys.clone();
            if !l0_keys.is_empty() {
                let coarse_dirty =
                    rebuild_coarse_lods_tx(&tx, &self.levels, &self.cache, &l0_keys, &mut staged)?;
                all_dirty.extend(coarse_dirty);
            }
            tx.commit()?;
            (all_dirty, staged)
        };

        for (key, voxels) in staged {
            self.insert_cache(key, voxels);
        }
        for ch in touched_channels {
            self.dirty_channels.insert(ch);
        }
        if let Some(label) = step_label
            && !deltas.is_empty()
        {
            self.undo.push(SegUndoStep::new(label, deltas));
        }
        Ok(all_dirty)
    }

    pub(crate) fn commit_delete_label_chunks(
        &mut self,
        channel_id: u32,
        label_id: u16,
        modified_chunks: HashMap<LabelChunkKey, Vec<u16>>,
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let mut l0_keys = Vec::with_capacity(modified_chunks.len());
        let mut staged: HashMap<LabelChunkKey, Vec<u16>> =
            HashMap::with_capacity(modified_chunks.len());

        let (all_dirty, staged, deleted_rows) = {
            let tx = self.conn.unchecked_transaction()?;
            ensure_channel_writable_tx(&tx, channel_id)?;
            for (key, voxels) in modified_chunks {
                let before = read_raw_blob_tx(&tx, key)?;
                let is_empty = voxels.iter().all(|&v| v == 0);
                let after = if is_empty {
                    None
                } else {
                    Some(encode_label_chunk(&voxels)?)
                };
                if before == after {
                    continue;
                }
                write_raw_blob_tx(&tx, key, after.as_deref())?;
                l0_keys.push(key);
                staged.insert(key, voxels);
            }
            let mut all_dirty = l0_keys.clone();
            if !l0_keys.is_empty() {
                let coarse_dirty =
                    rebuild_coarse_lods_tx(&tx, &self.levels, &self.cache, &l0_keys, &mut staged)?;
                all_dirty.extend(coarse_dirty);
            }
            let deleted_rows = tx.execute(
                "DELETE FROM labels WHERE channel_id = ?1 AND label_id = ?2",
                params![channel_id, u32::from(label_id)],
            )?;
            tx.commit()?;
            (all_dirty, staged, deleted_rows)
        };

        for (key, voxels) in staged {
            self.insert_cache(key, voxels);
        }
        if deleted_rows > 0 || !all_dirty.is_empty() {
            self.dirty_channels.insert(channel_id);
            self.undo.purge_channel(channel_id);
        }
        Ok(all_dirty)
    }

    pub fn undo(&mut self) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let step_deltas: Vec<(LabelChunkKey, Option<Vec<u8>>)> = {
            let Some(step) = self.undo.peek_undo() else {
                return Ok(Vec::new());
            };
            step.deltas
                .iter()
                .map(|d| (d.key, d.before.clone()))
                .collect()
        };
        let res = self.apply_undo_deltas(step_deltas)?;
        for (key, voxels) in res.staged {
            self.insert_cache(key, voxels);
        }
        for ch in res.touched_channels {
            self.dirty_channels.insert(ch);
        }
        self.undo.commit_undo();
        Ok(res.all_dirty)
    }

    pub fn redo(&mut self) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let step_deltas: Vec<(LabelChunkKey, Option<Vec<u8>>)> = {
            let Some(step) = self.undo.peek_redo() else {
                return Ok(Vec::new());
            };
            step.deltas
                .iter()
                .map(|d| (d.key, d.after.clone()))
                .collect()
        };
        let res = self.apply_undo_deltas(step_deltas)?;
        for (key, voxels) in res.staged {
            self.insert_cache(key, voxels);
        }
        for ch in res.touched_channels {
            self.dirty_channels.insert(ch);
        }
        self.undo.commit_redo();
        Ok(res.all_dirty)
    }

    fn apply_undo_deltas(
        &self,
        step_deltas: Vec<(LabelChunkKey, Option<Vec<u8>>)>,
    ) -> Result<UndoApplyResult, AnnotationError> {
        let mut decoded = Vec::with_capacity(step_deltas.len());
        for (key, blob) in step_deltas {
            let voxels = match &blob {
                Some(b) => decode_label_chunk(b)?,
                None => vec![0u16; LABEL_CHUNK_VOXELS],
            };
            decoded.push((key, blob, voxels));
        }

        let mut l0_keys = Vec::with_capacity(decoded.len());
        let mut staged: HashMap<LabelChunkKey, Vec<u16>> = HashMap::with_capacity(decoded.len());
        let mut touched_channels = HashSet::new();

        let tx = self.conn.unchecked_transaction()?;
        let mut locked_by_channel: HashMap<u32, HashSet<u16>> = HashMap::new();
        for (key, _, voxels) in &decoded {
            if let std::collections::hash_map::Entry::Vacant(e) =
                locked_by_channel.entry(key.channel)
            {
                ensure_channel_writable_tx(&tx, key.channel)?;
                let locked = locked_label_ids_tx(&tx, key.channel)?;
                e.insert(locked);
            }
            let locked = &locked_by_channel[&key.channel];
            if !locked.is_empty() {
                let current_voxels = match read_raw_blob_tx(&tx, *key)? {
                    Some(b) => decode_label_chunk(&b)?,
                    None => vec![0u16; LABEL_CHUNK_VOXELS],
                };
                for (&cur, &next) in current_voxels.iter().zip(voxels.iter()) {
                    if cur != next && (locked.contains(&cur) || locked.contains(&next)) {
                        return Err(AnnotationError::InvalidInput(
                            "cannot undo or redo edits affecting a locked label".into(),
                        ));
                    }
                }
            }
        }
        for (key, blob, voxels) in decoded {
            write_raw_blob_tx(&tx, key, blob.as_deref())?;
            l0_keys.push(key);
            touched_channels.insert(key.channel);
            staged.insert(key, voxels);
        }
        let mut all_dirty = l0_keys.clone();
        if !l0_keys.is_empty() {
            let coarse_dirty =
                rebuild_coarse_lods_tx(&tx, &self.levels, &self.cache, &l0_keys, &mut staged)?;
            all_dirty.extend(coarse_dirty);
        }
        tx.commit()?;
        Ok(UndoApplyResult {
            all_dirty,
            staged,
            touched_channels,
        })
    }

    pub fn compute_coarse_preview(
        &mut self,
        l0_overrides: &HashMap<LabelChunkKey, Vec<u16>>,
        l0_dirty: &[LabelChunkKey],
    ) -> Result<HashMap<LabelChunkKey, Vec<u16>>, AnnotationError> {
        let mut preview = HashMap::new();
        if self.levels.len() <= 1 || l0_dirty.is_empty() {
            return Ok(preview);
        }
        let mut prev_dirty: Vec<LabelChunkKey> = if self.levels.len() > 2 {
            let mut all_l0: HashSet<LabelChunkKey> = l0_overrides.keys().copied().collect();
            all_l0.extend(l0_dirty.iter().copied());
            all_l0.into_iter().collect()
        } else {
            l0_dirty.to_vec()
        };
        for lod in 1..self.levels.len() {
            let prev_lvl = &self.levels[lod - 1];
            let cur_lvl = &self.levels[lod];
            let child_grid = prev_lvl.brick_grid_xyz();
            let rx = (cur_lvl.scale_xyz[0] / prev_lvl.scale_xyz[0]).max(1);
            let ry = (cur_lvl.scale_xyz[1] / prev_lvl.scale_xyz[1]).max(1);
            let rz = (cur_lvl.scale_xyz[2] / prev_lvl.scale_xyz[2]).max(1);

            let mut parents = HashSet::new();
            for k in &prev_dirty {
                parents.insert(LabelChunkKey {
                    channel: k.channel,
                    t: k.t,
                    lod: lod as u32,
                    bx: k.bx / rx,
                    by: k.by / ry,
                    bz: k.bz / rz,
                });
            }

            let mut next_dirty = Vec::with_capacity(parents.len());
            for parent in parents {
                let mut parent_vox = vec![0u16; LABEL_CHUNK_VOXELS];
                for dz in 0..rz {
                    for dy in 0..ry {
                        for dx in 0..rx {
                            let child_key = LabelChunkKey {
                                channel: parent.channel,
                                t: parent.t,
                                lod: (lod - 1) as u32,
                                bx: parent.bx * rx + dx,
                                by: parent.by * ry + dy,
                                bz: parent.bz * rz + dz,
                            };
                            if child_key.bx >= child_grid[0]
                                || child_key.by >= child_grid[1]
                                || child_key.bz >= child_grid[2]
                            {
                                continue;
                            }
                            let child_opt = if lod == 1 {
                                l0_overrides.get(&child_key)
                            } else {
                                preview.get(&child_key)
                            };
                            if let Some(child) = child_opt {
                                downsample_foreground_into(
                                    child,
                                    &mut parent_vox,
                                    [dx, dy, dz],
                                    [rx, ry, rz],
                                );
                            } else {
                                let child = self.read_chunk(child_key)?;
                                downsample_foreground_into(
                                    &child,
                                    &mut parent_vox,
                                    [dx, dy, dz],
                                    [rx, ry, rz],
                                );
                            }
                        }
                    }
                }
                preview.insert(parent, parent_vox);
                next_dirty.push(parent);
            }
            prev_dirty = next_dirty;
        }
        Ok(preview)
    }

    fn read_raw_chunk_blob(&self, key: LabelChunkKey) -> Result<Option<Vec<u8>>, AnnotationError> {
        self.conn
            .query_row(
                "SELECT data FROM chunks WHERE channel_id=?1 AND t=?2 AND lod=?3 AND bx=?4 AND by=?5 AND bz=?6",
                params![key.channel, key.t, key.lod, key.bx, key.by, key.bz],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    fn insert_cache(&mut self, key: LabelChunkKey, voxels: Vec<u16>) {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.cache.insert(key, CachedLabelChunk { voxels, tick });
        self.lru.push_back((key, tick));
        while self.cache.len() > self.cache_limit_chunks {
            let Some((k, t)) = self.lru.pop_front() else {
                break;
            };
            if self.cache.get(&k).is_some_and(|e| e.tick == t) {
                self.cache.remove(&k);
            }
        }
        self.maybe_compact_lru();
    }

    fn maybe_compact_lru(&mut self) {
        if self.lru.len() > self.cache_limit_chunks.saturating_mul(4) {
            self.lru
                .retain(|(k, t)| self.cache.get(k).is_some_and(|e| e.tick == *t));
        }
    }
}

fn rebuild_coarse_lods_tx(
    tx: &Transaction<'_>,
    levels: &[m4d_format::LevelInfo],
    cache: &HashMap<LabelChunkKey, CachedLabelChunk>,
    l0_dirty: &[LabelChunkKey],
    staged: &mut HashMap<LabelChunkKey, Vec<u16>>,
) -> Result<Vec<LabelChunkKey>, AnnotationError> {
    if levels.len() <= 1 || l0_dirty.is_empty() {
        return Ok(Vec::new());
    }
    let mut all_coarse = Vec::new();
    let mut prev_dirty: Vec<LabelChunkKey> = l0_dirty.to_vec();

    for lod in 1..levels.len() {
        let prev_lvl = &levels[lod - 1];
        let cur_lvl = &levels[lod];
        let child_grid = prev_lvl.brick_grid_xyz();
        let rx = (cur_lvl.scale_xyz[0] / prev_lvl.scale_xyz[0]).max(1);
        let ry = (cur_lvl.scale_xyz[1] / prev_lvl.scale_xyz[1]).max(1);
        let rz = (cur_lvl.scale_xyz[2] / prev_lvl.scale_xyz[2]).max(1);

        let mut parents = HashSet::new();
        for k in &prev_dirty {
            parents.insert(LabelChunkKey {
                channel: k.channel,
                t: k.t,
                lod: lod as u32,
                bx: k.bx / rx,
                by: k.by / ry,
                bz: k.bz / rz,
            });
        }

        let mut next_dirty = Vec::with_capacity(parents.len());
        for parent in parents {
            let mut parent_vox = vec![0u16; LABEL_CHUNK_VOXELS];
            for dz in 0..rz {
                for dy in 0..ry {
                    for dx in 0..rx {
                        let child_key = LabelChunkKey {
                            channel: parent.channel,
                            t: parent.t,
                            lod: (lod - 1) as u32,
                            bx: parent.bx * rx + dx,
                            by: parent.by * ry + dy,
                            bz: parent.bz * rz + dz,
                        };
                        if child_key.bx >= child_grid[0]
                            || child_key.by >= child_grid[1]
                            || child_key.bz >= child_grid[2]
                        {
                            continue;
                        }
                        if let Some(child) = staged.get(&child_key) {
                            downsample_foreground_into(
                                child,
                                &mut parent_vox,
                                [dx, dy, dz],
                                [rx, ry, rz],
                            );
                        } else if let Some(entry) = cache.get(&child_key) {
                            downsample_foreground_into(
                                &entry.voxels,
                                &mut parent_vox,
                                [dx, dy, dz],
                                [rx, ry, rz],
                            );
                        } else if let Some(blob) = read_raw_blob_tx(tx, child_key)? {
                            let child = decode_label_chunk(&blob)?;
                            downsample_foreground_into(
                                &child,
                                &mut parent_vox,
                                [dx, dy, dz],
                                [rx, ry, rz],
                            );
                        }
                    }
                }
            }
            let is_empty = parent_vox.iter().all(|&v| v == 0);
            let blob = if is_empty {
                None
            } else {
                Some(encode_label_chunk(&parent_vox)?)
            };
            write_raw_blob_tx(tx, parent, blob.as_deref())?;
            staged.insert(parent, parent_vox);
            next_dirty.push(parent);
            all_coarse.push(parent);
        }
        prev_dirty = next_dirty;
    }
    Ok(all_coarse)
}
