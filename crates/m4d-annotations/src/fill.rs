use crate::error::AnnotationError;
use crate::fill_seed::{BrickLru, IsoSeedQuery, find_iso_seed_forward_dda};
use crate::labels::{LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore};
use m4d_format::{BrickData, BrickKey, PackageReader};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const CHUNK_WORDS: usize = (64 * 64 * 64) / 64;

#[derive(Debug, Clone)]
pub struct FillLabelBarrier {
    chunks: HashMap<(u32, u32, u32), Vec<u16>>,
    locked: HashSet<u16>,
    only_unlabeled: bool,
    target_label: u16,
}

impl FillLabelBarrier {
    pub fn from_store(
        store: &mut SegmentationStore,
        params: &ConnectedFillParams,
    ) -> Result<Self, AnnotationError> {
        let locked = store.locked_label_ids(params.seg_channel_id)?;
        let need_chunks = !locked.is_empty() || (params.only_unlabeled && params.label_id != 0);
        let mut chunks = HashMap::new();
        if need_chunks {
            for key in store.list_occupied_l0_chunks(params.seg_channel_id, params.t)? {
                let vox = store.read_chunk(key)?;
                chunks.insert((key.bx, key.by, key.bz), vox);
            }
        }
        Ok(Self {
            chunks,
            locked,
            only_unlabeled: params.only_unlabeled,
            target_label: params.label_id,
        })
    }

    pub fn is_target_locked(&self) -> bool {
        self.target_label != 0 && self.locked.contains(&self.target_label)
    }

    #[inline]
    fn chunk_slice(&self, coord: (u32, u32, u32)) -> Option<&[u16]> {
        self.chunks.get(&coord).map(Vec::as_slice)
    }

    #[inline]
    fn is_voxel_blocked(&self, label_chunk: Option<&[u16]>, local_idx: usize) -> bool {
        let Some(chunk) = label_chunk else {
            return false;
        };
        let cur = chunk[local_idx];
        if cur == 0 {
            return false;
        }
        self.locked.contains(&cur) || (self.only_unlabeled && self.target_label != 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FillCriterion {
    Relative {
        percent: f32,
        stored_min: f32,
        stored_max: f32,
        invert: bool,
    },
    RawRange {
        min: f32,
        max: f32,
    },
    Iso {
        min: f32,
        max: f32,
        max_seed_search_voxels: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillScope {
    Volume3D,
    SliceXy,
    SliceXz,
    SliceYz,
}

#[derive(Debug, Clone, Copy)]
pub struct ConnectedFillParams {
    pub seg_channel_id: u32,
    pub source_channel: u32,
    pub t: u32,
    pub label_id: u16,
    pub seed_voxel: [u32; 3],
    pub seed_ray_voxel: Option<([f64; 3], [f64; 3])>,
    pub criterion: FillCriterion,
    pub max_radius_voxels: Option<u32>,
    pub scope: FillScope,
    pub only_unlabeled: bool,
    pub max_voxels: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct FillResult {
    pub filled_voxels: usize,
    pub dirty_chunks: Vec<LabelChunkKey>,
    pub seed_rejected: bool,
}

#[derive(Debug, Clone)]
pub struct ConnectedRegion {
    pub reached_chunks: HashMap<(u32, u32, u32), Vec<u64>>,
    pub voxel_count: usize,
    pub canceled: bool,
    pub seed_rejected: bool,
}

fn integer_bounds(min_val: f32, max_val: f32) -> Option<(u16, u16)> {
    if !min_val.is_finite() || !max_val.is_finite() {
        return None;
    }
    let lo_f = min_val.min(max_val).ceil();
    let hi_f = min_val.max(max_val).floor();
    if lo_f > hi_f || hi_f < 0.0 || lo_f > f32::from(u16::MAX) {
        return None;
    }
    Some((
        lo_f.clamp(0.0, f32::from(u16::MAX)) as u16,
        hi_f.clamp(0.0, f32::from(u16::MAX)) as u16,
    ))
}

#[inline]
fn test_brick_value(brick: &BrickData, lx: u32, ly: u32, lz: u32, lo: u16, hi: u16) -> bool {
    if !brick.is_core_voxel_valid(lx, ly, lz) {
        return false;
    }
    match brick {
        BrickData::Void => false,
        BrickData::Constant(v) => *v >= lo && *v <= hi,
        BrickData::U8 { voxels, .. } => {
            let idx = (((lz as usize) + 1) * 66 + ((ly as usize) + 1)) * 66 + ((lx as usize) + 1);
            let v = u16::from(voxels[idx]);
            v >= lo && v <= hi
        }
        BrickData::U16 { voxels, .. } => {
            let idx = (((lz as usize) + 1) * 66 + ((ly as usize) + 1)) * 66 + ((lx as usize) + 1);
            let v = voxels[idx];
            v >= lo && v <= hi
        }
    }
}

#[inline]
fn within_radius(base: [u32; 3], local: [u32; 3], seed: [i64; 3], max_r2: Option<u128>) -> bool {
    let Some(r2) = max_r2 else {
        return true;
    };
    let dx = u128::from((i64::from(base[0] + local[0]) - seed[0]).unsigned_abs());
    let dy = u128::from((i64::from(base[1] + local[1]) - seed[1]).unsigned_abs());
    let dz = u128::from((i64::from(base[2] + local[2]) - seed[2]).unsigned_abs());
    dx * dx + dy * dy + dz * dz <= r2
}

pub fn find_connected_region(
    reader: &PackageReader,
    params: &ConnectedFillParams,
    barrier: Option<&FillLabelBarrier>,
    cancel: Option<&AtomicBool>,
    progress: Option<&AtomicUsize>,
) -> Result<ConnectedRegion, AnnotationError> {
    if barrier.is_some_and(FillLabelBarrier::is_target_locked) {
        return Ok(ConnectedRegion {
            reached_chunks: HashMap::new(),
            voxel_count: 0,
            canceled: false,
            seed_rejected: false,
        });
    }
    let [nx, ny, nz] = reader.manifest().dimensions_xyz;
    let [mut sx, mut sy, mut sz] = params.seed_voxel;
    if sx >= nx || sy >= ny || sz >= nz {
        return Err(AnnotationError::InvalidInput(
            "seed voxel out of bounds".into(),
        ));
    }

    let mut brick_cache = BrickLru::new(512);
    let seed_u16 = brick_cache.sample_u16(reader, params.t, params.source_channel, sx, sy, sz)?;

    let (min_val, max_val, iso_search_dist) = match params.criterion {
        FillCriterion::Relative {
            percent,
            stored_min,
            stored_max,
            invert,
        } => {
            if !percent.is_finite() || !stored_min.is_finite() || !stored_max.is_finite() {
                return Ok(ConnectedRegion {
                    reached_chunks: HashMap::new(),
                    voxel_count: 0,
                    canceled: false,
                    seed_rejected: true,
                });
            }
            let Some(sv) = seed_u16 else {
                return Ok(ConnectedRegion {
                    reached_chunks: HashMap::new(),
                    voxel_count: 0,
                    canceled: false,
                    seed_rejected: true,
                });
            };
            let seed_val = f32::from(sv);
            let frac = (percent / 100.0).clamp(0.0, 1.0);
            if !invert {
                let lo = stored_min + (seed_val - stored_min) * frac;
                (lo.min(seed_val), seed_val, None)
            } else {
                let hi = stored_max + (seed_val - stored_max) * frac;
                (seed_val, hi.max(seed_val), None)
            }
        }
        FillCriterion::RawRange { min, max } => {
            if !min.is_finite() || !max.is_finite() {
                return Ok(ConnectedRegion {
                    reached_chunks: HashMap::new(),
                    voxel_count: 0,
                    canceled: false,
                    seed_rejected: true,
                });
            }
            (min.min(max), min.max(max), None)
        }
        FillCriterion::Iso {
            min,
            max,
            max_seed_search_voxels,
        } => {
            if !min.is_finite() || !max.is_finite() {
                return Ok(ConnectedRegion {
                    reached_chunks: HashMap::new(),
                    voxel_count: 0,
                    canceled: false,
                    seed_rejected: true,
                });
            }
            (min.min(max), min.max(max), Some(max_seed_search_voxels))
        }
    };

    let Some((lo, hi)) = integer_bounds(min_val, max_val) else {
        return Ok(ConnectedRegion {
            reached_chunks: HashMap::new(),
            voxel_count: 0,
            canceled: false,
            seed_rejected: true,
        });
    };

    if seed_u16.is_none_or(|v| v < lo || v > hi) {
        let corrected = if let (Some(max_dist), Some((origin, dir))) =
            (iso_search_dist, params.seed_ray_voxel)
        {
            find_iso_seed_forward_dda(
                &mut brick_cache,
                reader,
                &IsoSeedQuery {
                    t: params.t,
                    source_channel: params.source_channel,
                    origin,
                    dir,
                    dims: [nx, ny, nz],
                    lo,
                    hi,
                    max_dist,
                },
            )?
        } else {
            None
        };
        if let Some([cx, cy, cz]) = corrected {
            sx = cx;
            sy = cy;
            sz = cz;
        } else {
            return Ok(ConnectedRegion {
                reached_chunks: HashMap::new(),
                voxel_count: 0,
                canceled: false,
                seed_rejected: true,
            });
        }
    }

    let seed_i64 = [i64::from(sx), i64::from(sy), i64::from(sz)];
    let max_r2 = params.max_radius_voxels.map(|r| {
        let r = u128::from(r);
        r * r
    });
    let limit = params.max_voxels.unwrap_or(usize::MAX);
    if limit == 0 {
        return Ok(ConnectedRegion {
            reached_chunks: HashMap::new(),
            voxel_count: 0,
            canceled: false,
            seed_rejected: false,
        });
    }

    let allow_x = !matches!(params.scope, FillScope::SliceYz);
    let allow_y = !matches!(params.scope, FillScope::SliceXz);
    let allow_z = !matches!(params.scope, FillScope::SliceXy);

    let seed_chunk = (
        sx / LABEL_CHUNK_DIM,
        sy / LABEL_CHUNK_DIM,
        sz / LABEL_CHUNK_DIM,
    );
    let seed_local =
        ((sz % LABEL_CHUNK_DIM) << 12) | ((sy % LABEL_CHUNK_DIM) << 6) | (sx % LABEL_CHUNK_DIM);

    let mut reached: HashMap<(u32, u32, u32), Vec<u64>> = HashMap::new();
    let mut pending_seeds: HashMap<(u32, u32, u32), Vec<u32>> = HashMap::new();
    let mut chunk_queue: VecDeque<(u32, u32, u32)> = VecDeque::new();
    let mut queued_chunks: HashSet<(u32, u32, u32)> = HashSet::new();
    let mut local_queue: VecDeque<u32> = VecDeque::with_capacity(4096);
    let mut out_neighbors: Vec<((u32, u32, u32), u32)> = Vec::new();
    let mut voxel_count = 0usize;
    let mut next_progress_check = 4096usize;

    pending_seeds.insert(seed_chunk, vec![seed_local]);
    chunk_queue.push_back(seed_chunk);
    queued_chunks.insert(seed_chunk);

    while let Some(chunk_coord) = chunk_queue.pop_front() {
        queued_chunks.remove(&chunk_coord);
        if voxel_count >= limit {
            break;
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Ok(ConnectedRegion {
                reached_chunks: HashMap::new(),
                voxel_count: 0,
                canceled: true,
                seed_rejected: false,
            });
        }
        let Some(seeds) = pending_seeds.remove(&chunk_coord) else {
            continue;
        };
        if seeds.is_empty() {
            continue;
        }

        let (bx, by, bz) = chunk_coord;
        let brick_key = BrickKey {
            t: params.t,
            c: params.source_channel,
            lod: 0,
            bx,
            by,
            bz,
        };
        let brick = brick_cache.get_brick(reader, brick_key)?;
        if matches!(brick, BrickData::Void) {
            continue;
        }
        if let BrickData::Constant(v) = brick
            && (*v < lo || *v > hi)
        {
            continue;
        }

        let x_base = bx * LABEL_CHUNK_DIM;
        let y_base = by * LABEL_CHUNK_DIM;
        let z_base = bz * LABEL_CHUNK_DIM;
        let lim_x = (nx - x_base).min(LABEL_CHUNK_DIM);
        let lim_y = (ny - y_base).min(LABEL_CHUNK_DIM);
        let lim_z = (nz - z_base).min(LABEL_CHUNK_DIM);

        let base = [x_base, y_base, z_base];
        let barrier_chunk = barrier.and_then(|b| b.chunk_slice(chunk_coord));
        local_queue.clear();
        out_neighbors.clear();

        let existing_bits = reached.get_mut(&chunk_coord);
        let mut accepted_any = false;
        let mut new_bits: Option<Vec<u64>> = None;

        {
            let bits_opt: Option<&mut Vec<u64>> = existing_bits;
            let mut try_accept =
                |idx: u32, bits: &mut Option<&mut Vec<u64>>, owned: &mut Option<Vec<u64>>| {
                    if voxel_count >= limit {
                        return;
                    }
                    let lx = idx & 63;
                    let ly = (idx >> 6) & 63;
                    let lz = idx >> 12;
                    let w = (idx >> 6) as usize;
                    let m = 1u64 << (idx & 63);
                    if let Some(b) = bits.as_deref() {
                        if (b[w] & m) != 0 {
                            return;
                        }
                    } else if let Some(b) = owned.as_deref()
                        && (b[w] & m) != 0
                    {
                        return;
                    }
                    if barrier.is_some_and(|b| b.is_voxel_blocked(barrier_chunk, idx as usize)) {
                        return;
                    }
                    if !within_radius(base, [lx, ly, lz], seed_i64, max_r2) {
                        return;
                    }
                    if !test_brick_value(brick, lx, ly, lz, lo, hi) {
                        return;
                    }
                    if let Some(b) = bits.as_deref_mut() {
                        b[w] |= m;
                    } else {
                        let b = owned.get_or_insert_with(|| vec![0u64; CHUNK_WORDS]);
                        b[w] |= m;
                    }
                    accepted_any = true;
                    voxel_count += 1;
                    local_queue.push_back(idx);
                };

            let mut bits_mut = bits_opt;
            for seed_idx in seeds {
                try_accept(seed_idx, &mut bits_mut, &mut new_bits);
            }

            if accepted_any {
                let bits: &mut Vec<u64> = if let Some(b) = bits_mut {
                    b
                } else {
                    new_bits.as_mut().unwrap()
                };

                while let Some(cur) = local_queue.pop_front() {
                    if voxel_count >= next_progress_check {
                        next_progress_check = voxel_count.saturating_add(4096);
                        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                            return Ok(ConnectedRegion {
                                reached_chunks: HashMap::new(),
                                voxel_count: 0,
                                canceled: true,
                                seed_rejected: false,
                            });
                        }
                        if let Some(p) = progress {
                            p.store(voxel_count, Ordering::Relaxed);
                        }
                    }

                    let lx = cur & 63;
                    let ly = (cur >> 6) & 63;
                    let lz = cur >> 12;

                    if allow_x {
                        if lx > 0 {
                            let nidx = cur - 1;
                            let w = (nidx >> 6) as usize;
                            let m = 1u64 << (nidx & 63);
                            if (bits[w] & m) == 0
                                && voxel_count < limit
                                && !barrier.is_some_and(|b| {
                                    b.is_voxel_blocked(barrier_chunk, nidx as usize)
                                })
                                && within_radius(base, [lx - 1, ly, lz], seed_i64, max_r2)
                                && test_brick_value(brick, lx - 1, ly, lz, lo, hi)
                            {
                                bits[w] |= m;
                                voxel_count += 1;
                                local_queue.push_back(nidx);
                            }
                        } else if bx > 0 {
                            out_neighbors.push(((bx - 1, by, bz), (lz << 12) | (ly << 6) | 63));
                        }

                        if lx + 1 < lim_x {
                            let nidx = cur + 1;
                            let w = (nidx >> 6) as usize;
                            let m = 1u64 << (nidx & 63);
                            if (bits[w] & m) == 0
                                && voxel_count < limit
                                && !barrier.is_some_and(|b| {
                                    b.is_voxel_blocked(barrier_chunk, nidx as usize)
                                })
                                && within_radius(base, [lx + 1, ly, lz], seed_i64, max_r2)
                                && test_brick_value(brick, lx + 1, ly, lz, lo, hi)
                            {
                                bits[w] |= m;
                                voxel_count += 1;
                                local_queue.push_back(nidx);
                            }
                        } else if lx == 63 && x_base + 64 < nx {
                            out_neighbors.push(((bx + 1, by, bz), (lz << 12) | (ly << 6)));
                        }
                    }

                    if allow_y {
                        if ly > 0 {
                            let nidx = cur - 64;
                            let w = (nidx >> 6) as usize;
                            let m = 1u64 << (nidx & 63);
                            if (bits[w] & m) == 0
                                && voxel_count < limit
                                && !barrier.is_some_and(|b| {
                                    b.is_voxel_blocked(barrier_chunk, nidx as usize)
                                })
                                && within_radius(base, [lx, ly - 1, lz], seed_i64, max_r2)
                                && test_brick_value(brick, lx, ly - 1, lz, lo, hi)
                            {
                                bits[w] |= m;
                                voxel_count += 1;
                                local_queue.push_back(nidx);
                            }
                        } else if by > 0 {
                            out_neighbors.push(((bx, by - 1, bz), (lz << 12) | (63 << 6) | lx));
                        }

                        if ly + 1 < lim_y {
                            let nidx = cur + 64;
                            let w = (nidx >> 6) as usize;
                            let m = 1u64 << (nidx & 63);
                            if (bits[w] & m) == 0
                                && voxel_count < limit
                                && !barrier.is_some_and(|b| {
                                    b.is_voxel_blocked(barrier_chunk, nidx as usize)
                                })
                                && within_radius(base, [lx, ly + 1, lz], seed_i64, max_r2)
                                && test_brick_value(brick, lx, ly + 1, lz, lo, hi)
                            {
                                bits[w] |= m;
                                voxel_count += 1;
                                local_queue.push_back(nidx);
                            }
                        } else if ly == 63 && y_base + 64 < ny {
                            out_neighbors.push(((bx, by + 1, bz), (lz << 12) | lx));
                        }
                    }

                    if allow_z {
                        if lz > 0 {
                            let nidx = cur - 4096;
                            let w = (nidx >> 6) as usize;
                            let m = 1u64 << (nidx & 63);
                            if (bits[w] & m) == 0
                                && voxel_count < limit
                                && !barrier.is_some_and(|b| {
                                    b.is_voxel_blocked(barrier_chunk, nidx as usize)
                                })
                                && within_radius(base, [lx, ly, lz - 1], seed_i64, max_r2)
                                && test_brick_value(brick, lx, ly, lz - 1, lo, hi)
                            {
                                bits[w] |= m;
                                voxel_count += 1;
                                local_queue.push_back(nidx);
                            }
                        } else if bz > 0 {
                            out_neighbors.push(((bx, by, bz - 1), (63 << 12) | (ly << 6) | lx));
                        }

                        if lz + 1 < lim_z {
                            let nidx = cur + 4096;
                            let w = (nidx >> 6) as usize;
                            let m = 1u64 << (nidx & 63);
                            if (bits[w] & m) == 0
                                && voxel_count < limit
                                && !barrier.is_some_and(|b| {
                                    b.is_voxel_blocked(barrier_chunk, nidx as usize)
                                })
                                && within_radius(base, [lx, ly, lz + 1], seed_i64, max_r2)
                                && test_brick_value(brick, lx, ly, lz + 1, lo, hi)
                            {
                                bits[w] |= m;
                                voxel_count += 1;
                                local_queue.push_back(nidx);
                            }
                        } else if lz == 63 && z_base + 64 < nz {
                            out_neighbors.push(((bx, by, bz + 1), (ly << 6) | lx));
                        }
                    }
                }
            }
        }

        if let Some(owned) = new_bits {
            reached.insert(chunk_coord, owned);
        }

        for &(nb_chunk, nb_idx) in &out_neighbors {
            let already = reached
                .get(&nb_chunk)
                .is_some_and(|b| (b[(nb_idx >> 6) as usize] & (1u64 << (nb_idx & 63))) != 0);
            if already {
                continue;
            }
            pending_seeds.entry(nb_chunk).or_default().push(nb_idx);
            if queued_chunks.insert(nb_chunk) {
                chunk_queue.push_back(nb_chunk);
            }
        }

        if let Some(p) = progress {
            p.store(voxel_count, Ordering::Relaxed);
        }
    }

    if let Some(p) = progress {
        p.store(voxel_count, Ordering::Relaxed);
    }

    Ok(ConnectedRegion {
        reached_chunks: reached,
        voxel_count,
        canceled: false,
        seed_rejected: false,
    })
}
