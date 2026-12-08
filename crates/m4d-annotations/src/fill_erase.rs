use crate::error::AnnotationError;
use crate::fill::{
    ConnectedFillParams, ConnectedRegion, FillLabelBarrier, FillResult, FillScope,
    find_connected_region,
};
use crate::label_io::ensure_channel_writable;
use crate::labels::{LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore};
use m4d_format::PackageReader;
use std::collections::{HashMap, HashSet, VecDeque};

pub fn apply_connected_region(
    store: &mut SegmentationStore,
    params: &ConnectedFillParams,
    region: &ConnectedRegion,
) -> Result<FillResult, AnnotationError> {
    ensure_channel_writable(&store.conn, params.seg_channel_id)?;
    if region.canceled || region.reached_chunks.is_empty() {
        return Ok(FillResult {
            filled_voxels: 0,
            dirty_chunks: Vec::new(),
            seed_rejected: region.seed_rejected,
        });
    }
    let locked = store.locked_label_ids(params.seg_channel_id)?;
    if params.label_id != 0 && locked.contains(&params.label_id) {
        return Ok(FillResult {
            filled_voxels: 0,
            dirty_chunks: Vec::new(),
            seed_rejected: false,
        });
    }

    let mut touched: HashMap<LabelChunkKey, Vec<u16>> =
        HashMap::with_capacity(region.reached_chunks.len());
    let mut filled = 0usize;

    for (&(bx, by, bz), bits) in &region.reached_chunks {
        let key = LabelChunkKey {
            channel: params.seg_channel_id,
            t: params.t,
            lod: 0,
            bx,
            by,
            bz,
        };
        let mut chunk = store.read_chunk(key)?;
        let mut modified = false;
        for (word_idx, &word_val) in bits.iter().enumerate() {
            let mut w = word_val;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                w &= w - 1;
                let idx = (word_idx << 6) | bit;
                let cur = chunk[idx];
                let can_write = cur != params.label_id
                    && (cur == 0 || !locked.contains(&cur))
                    && (cur == 0 || !params.only_unlabeled || params.label_id == 0);
                if can_write {
                    chunk[idx] = params.label_id;
                    filled += 1;
                    modified = true;
                }
            }
        }
        if modified {
            touched.insert(key, chunk);
        }
    }

    let dirty_chunks = if filled > 0 {
        store.apply_l0_edits("Connected Fill", touched)?
    } else {
        Vec::new()
    };
    Ok(FillResult {
        filled_voxels: filled,
        dirty_chunks,
        seed_rejected: false,
    })
}

pub fn connected_fill(
    store: &mut SegmentationStore,
    reader: &PackageReader,
    params: &ConnectedFillParams,
) -> Result<FillResult, AnnotationError> {
    ensure_channel_writable(&store.conn, params.seg_channel_id)?;
    let barrier = FillLabelBarrier::from_store(store, params)?;
    if barrier.is_target_locked() {
        return Ok(FillResult {
            filled_voxels: 0,
            dirty_chunks: Vec::new(),
            seed_rejected: false,
        });
    }
    let region = find_connected_region(reader, params, Some(&barrier), None, None)?;
    apply_connected_region(store, params, &region)
}

pub fn erase_connected_component(
    store: &mut SegmentationStore,
    seg_channel_id: u32,
    t: u32,
    seed_voxel: [u32; 3],
    only_label: Option<u16>,
    scope: FillScope,
    max_voxels: Option<usize>,
) -> Result<FillResult, AnnotationError> {
    ensure_channel_writable(&store.conn, seg_channel_id)?;
    let [nx, ny, nz] = store.dimensions_xyz();
    let [sx, sy, sz] = seed_voxel;
    if sx >= nx || sy >= ny || sz >= nz {
        return Ok(FillResult {
            filled_voxels: 0,
            dirty_chunks: Vec::new(),
            seed_rejected: false,
        });
    }
    let locked = store.locked_label_ids(seg_channel_id)?;
    let seed_label = store.pick_label_at(seg_channel_id, t, seed_voxel)?;
    if seed_label == 0 || locked.contains(&seed_label) {
        return Ok(FillResult {
            filled_voxels: 0,
            dirty_chunks: Vec::new(),
            seed_rejected: false,
        });
    }
    if let Some(target) = only_label
        && seed_label != target
    {
        return Ok(FillResult {
            filled_voxels: 0,
            dirty_chunks: Vec::new(),
            seed_rejected: false,
        });
    }

    let limit = max_voxels.unwrap_or(usize::MAX);
    let allow_x = !matches!(scope, FillScope::SliceYz);
    let allow_y = !matches!(scope, FillScope::SliceXz);
    let allow_z = !matches!(scope, FillScope::SliceXy);

    let seed_chunk = (
        sx / LABEL_CHUNK_DIM,
        sy / LABEL_CHUNK_DIM,
        sz / LABEL_CHUNK_DIM,
    );
    let seed_local =
        ((sz % LABEL_CHUNK_DIM) << 12) | ((sy % LABEL_CHUNK_DIM) << 6) | (sx % LABEL_CHUNK_DIM);

    let mut touched: HashMap<LabelChunkKey, Vec<u16>> = HashMap::new();
    let mut pending_seeds: HashMap<(u32, u32, u32), Vec<u32>> = HashMap::new();
    let mut chunk_queue: VecDeque<(u32, u32, u32)> = VecDeque::new();
    let mut queued_chunks: HashSet<(u32, u32, u32)> = HashSet::new();
    let mut local_queue: VecDeque<u32> = VecDeque::with_capacity(1024);
    let mut out_neighbors: Vec<((u32, u32, u32), u32)> = Vec::new();
    let mut erased = 0usize;

    pending_seeds.insert(seed_chunk, vec![seed_local]);
    chunk_queue.push_back(seed_chunk);
    queued_chunks.insert(seed_chunk);

    while let Some(chunk_coord) = chunk_queue.pop_front() {
        queued_chunks.remove(&chunk_coord);
        if erased >= limit {
            break;
        }
        let Some(seeds) = pending_seeds.remove(&chunk_coord) else {
            continue;
        };
        let (bx, by, bz) = chunk_coord;
        let key = LabelChunkKey {
            channel: seg_channel_id,
            t,
            lod: 0,
            bx,
            by,
            bz,
        };
        let chunk = match touched.entry(key) {
            std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => v.insert(store.read_chunk(key)?),
        };

        let x_base = bx * LABEL_CHUNK_DIM;
        let y_base = by * LABEL_CHUNK_DIM;
        let z_base = bz * LABEL_CHUNK_DIM;
        let lim_x = (nx - x_base).min(LABEL_CHUNK_DIM);
        let lim_y = (ny - y_base).min(LABEL_CHUNK_DIM);
        let lim_z = (nz - z_base).min(LABEL_CHUNK_DIM);

        local_queue.clear();
        out_neighbors.clear();
        for seed_idx in seeds {
            if erased < limit && chunk[seed_idx as usize] == seed_label {
                chunk[seed_idx as usize] = 0;
                erased += 1;
                local_queue.push_back(seed_idx);
            }
        }

        while let Some(cur) = local_queue.pop_front() {
            let lx = cur & 63;
            let ly = (cur >> 6) & 63;
            let lz = cur >> 12;

            if allow_x {
                if lx > 0 {
                    let nidx = cur - 1;
                    if erased < limit && chunk[nidx as usize] == seed_label {
                        chunk[nidx as usize] = 0;
                        erased += 1;
                        local_queue.push_back(nidx);
                    }
                } else if bx > 0 {
                    out_neighbors.push(((bx - 1, by, bz), (lz << 12) | (ly << 6) | 63));
                }
                if lx + 1 < lim_x {
                    let nidx = cur + 1;
                    if erased < limit && chunk[nidx as usize] == seed_label {
                        chunk[nidx as usize] = 0;
                        erased += 1;
                        local_queue.push_back(nidx);
                    }
                } else if lx == 63 && x_base + 64 < nx {
                    out_neighbors.push(((bx + 1, by, bz), (lz << 12) | (ly << 6)));
                }
            }

            if allow_y {
                if ly > 0 {
                    let nidx = cur - 64;
                    if erased < limit && chunk[nidx as usize] == seed_label {
                        chunk[nidx as usize] = 0;
                        erased += 1;
                        local_queue.push_back(nidx);
                    }
                } else if by > 0 {
                    out_neighbors.push(((bx, by - 1, bz), (lz << 12) | (63 << 6) | lx));
                }
                if ly + 1 < lim_y {
                    let nidx = cur + 64;
                    if erased < limit && chunk[nidx as usize] == seed_label {
                        chunk[nidx as usize] = 0;
                        erased += 1;
                        local_queue.push_back(nidx);
                    }
                } else if ly == 63 && y_base + 64 < ny {
                    out_neighbors.push(((bx, by + 1, bz), (lz << 12) | lx));
                }
            }

            if allow_z {
                if lz > 0 {
                    let nidx = cur - 4096;
                    if erased < limit && chunk[nidx as usize] == seed_label {
                        chunk[nidx as usize] = 0;
                        erased += 1;
                        local_queue.push_back(nidx);
                    }
                } else if bz > 0 {
                    out_neighbors.push(((bx, by, bz - 1), (63 << 12) | (ly << 6) | lx));
                }
                if lz + 1 < lim_z {
                    let nidx = cur + 4096;
                    if erased < limit && chunk[nidx as usize] == seed_label {
                        chunk[nidx as usize] = 0;
                        erased += 1;
                        local_queue.push_back(nidx);
                    }
                } else if lz == 63 && z_base + 64 < nz {
                    out_neighbors.push(((bx, by, bz + 1), (ly << 6) | lx));
                }
            }
        }

        for &(nb_chunk, nb_idx) in &out_neighbors {
            pending_seeds.entry(nb_chunk).or_default().push(nb_idx);
            if queued_chunks.insert(nb_chunk) {
                chunk_queue.push_back(nb_chunk);
            }
        }
    }

    let dirty_chunks = if erased > 0 {
        store.apply_l0_edits("Erase Component", touched)?
    } else {
        Vec::new()
    };
    Ok(FillResult {
        filled_voxels: erased,
        dirty_chunks,
        seed_rejected: false,
    })
}
