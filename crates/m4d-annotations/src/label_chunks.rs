use crate::error::AnnotationError;
use crate::label_io::{
    decode_label_chunk, downsample_foreground_into, encode_label_chunk, read_raw_blob_tx,
    write_raw_blob_tx,
};
use crate::labels::{
    CachedLabelChunk, LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey, SegmentationStore,
};
use crate::undo::{ChunkDelta, SegUndoStep};
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};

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
            entry.tick = self.tick;
            return Ok(entry.voxels.clone());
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
        let [nx, ny, nz] = self.dimensions_xyz;
        if voxel[0] >= nx || voxel[1] >= ny || voxel[2] >= nz {
            return 0;
        }
        let key = LabelChunkKey {
            channel: channel_id,
            t,
            lod: 0,
            bx: voxel[0] / LABEL_CHUNK_DIM,
            by: voxel[1] / LABEL_CHUNK_DIM,
            bz: voxel[2] / LABEL_CHUNK_DIM,
        };
        let Some(entry) = self.cache.get(&key) else {
            return 0;
        };
        let lx = (voxel[0] % LABEL_CHUNK_DIM) as usize;
        let ly = (voxel[1] % LABEL_CHUNK_DIM) as usize;
        let lz = (voxel[2] % LABEL_CHUNK_DIM) as usize;
        entry.voxels[(lz * 64 + ly) * 64 + lx]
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
        if modified_chunks.is_empty() {
            return Ok(Vec::new());
        }
        let mut deltas = Vec::with_capacity(modified_chunks.len());
        let mut l0_keys = Vec::with_capacity(modified_chunks.len());

        let tx = self.conn.unchecked_transaction()?;
        for (key, voxels) in &modified_chunks {
            let before = read_raw_blob_tx(&tx, *key)?;
            let is_empty = voxels.iter().all(|&v| v == 0);
            let after = if is_empty {
                None
            } else {
                Some(encode_label_chunk(voxels)?)
            };
            if before == after {
                continue;
            }
            write_raw_blob_tx(&tx, *key, after.as_deref())?;
            deltas.push(ChunkDelta {
                key: *key,
                before,
                after,
            });
            l0_keys.push(*key);
            self.dirty_channels.insert(key.channel);
        }
        tx.commit()?;

        for (key, voxels) in modified_chunks {
            self.insert_cache(key, voxels);
        }
        if !deltas.is_empty() {
            self.undo.push(SegUndoStep::new(step_label, deltas));
        }

        let mut all_dirty = l0_keys.clone();
        let coarse_dirty = self.rebuild_coarse_lods_for(&l0_keys)?;
        all_dirty.extend(coarse_dirty);
        Ok(all_dirty)
    }

    pub fn undo(&mut self) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let Some(step) = self.undo.pop_undo() else {
            return Ok(Vec::new());
        };
        let mut l0_keys = Vec::with_capacity(step.deltas.len());
        let tx = self.conn.unchecked_transaction()?;
        for delta in &step.deltas {
            write_raw_blob_tx(&tx, delta.key, delta.before.as_deref())?;
            l0_keys.push(delta.key);
            self.dirty_channels.insert(delta.key.channel);
        }
        tx.commit()?;
        for delta in &step.deltas {
            let vox = match &delta.before {
                Some(b) => decode_label_chunk(b)?,
                None => vec![0u16; LABEL_CHUNK_VOXELS],
            };
            self.insert_cache(delta.key, vox);
        }
        let mut all_dirty = l0_keys.clone();
        all_dirty.extend(self.rebuild_coarse_lods_for(&l0_keys)?);
        Ok(all_dirty)
    }

    pub fn redo(&mut self) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        let Some(step) = self.undo.pop_redo() else {
            return Ok(Vec::new());
        };
        let mut l0_keys = Vec::with_capacity(step.deltas.len());
        let tx = self.conn.unchecked_transaction()?;
        for delta in &step.deltas {
            write_raw_blob_tx(&tx, delta.key, delta.after.as_deref())?;
            l0_keys.push(delta.key);
            self.dirty_channels.insert(delta.key.channel);
        }
        tx.commit()?;
        for delta in &step.deltas {
            let vox = match &delta.after {
                Some(b) => decode_label_chunk(b)?,
                None => vec![0u16; LABEL_CHUNK_VOXELS],
            };
            self.insert_cache(delta.key, vox);
        }
        let mut all_dirty = l0_keys.clone();
        all_dirty.extend(self.rebuild_coarse_lods_for(&l0_keys)?);
        Ok(all_dirty)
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
        let mut prev_dirty: Vec<LabelChunkKey> = l0_dirty.to_vec();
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

    pub(crate) fn rebuild_coarse_lods_for(
        &mut self,
        l0_dirty: &[LabelChunkKey],
    ) -> Result<Vec<LabelChunkKey>, AnnotationError> {
        if self.levels.len() <= 1 || l0_dirty.is_empty() {
            return Ok(Vec::new());
        }
        let mut all_coarse = Vec::new();
        let mut prev_dirty: Vec<LabelChunkKey> = l0_dirty.to_vec();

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
            let mut writes: Vec<(LabelChunkKey, Option<Vec<u8>>, Vec<u16>)> =
                Vec::with_capacity(parents.len());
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
                let is_empty = parent_vox.iter().all(|&v| v == 0);
                let blob = if is_empty {
                    None
                } else {
                    Some(encode_label_chunk(&parent_vox)?)
                };
                writes.push((parent, blob, parent_vox));
            }
            let tx = self.conn.unchecked_transaction()?;
            for (parent, blob, _) in &writes {
                write_raw_blob_tx(&tx, *parent, blob.as_deref())?;
            }
            tx.commit()?;
            for (parent, _, parent_vox) in writes {
                self.insert_cache(parent, parent_vox);
                next_dirty.push(parent);
                all_coarse.push(parent);
            }
            prev_dirty = next_dirty;
        }
        Ok(all_coarse)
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
    }
}
