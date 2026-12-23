use crate::error::AnnotationError;
use crate::label_io::ensure_channel_writable;
use crate::labels::{LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore};
use crate::morphology_edt::{
    CHUNK_MASK_WORDS, ChunkMaskMap, binary_dilate_edt, binary_erode_neumann_edt,
    dilate_candidate_chunks, mask_set,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MorphOp {
    Dilate,
    Erode,
    Open,
    Close,
}

#[derive(Debug, Clone, Copy)]
pub struct MorphologyParams {
    pub channel_id: u32,
    pub t: u32,
    pub target_label: u16,
    pub op: MorphOp,
    pub radius: f64,
    pub physical_radius: bool,
    pub spacing_um: [f64; 3],
    pub overwrite_others: bool,
}

const MAX_MORPH_RADIUS_VOXELS: i32 = 64;

pub struct MorphologySnapshot {
    dims: [u32; 3],
    target_mask: ChunkMaskMap,
    estimated_work_chunks: usize,
}

impl MorphologySnapshot {
    fn empty(dims: [u32; 3]) -> Self {
        Self {
            dims,
            target_mask: HashMap::new(),
            estimated_work_chunks: 0,
        }
    }

    pub fn from_store(
        store: &mut SegmentationStore,
        params: &MorphologyParams,
    ) -> Result<Self, AnnotationError> {
        ensure_channel_writable(&store.conn, params.channel_id)?;
        let dims = store.dimensions_xyz();
        if params.target_label == 0 || !params.radius.is_finite() || params.radius <= 0.0 {
            return Ok(Self::empty(dims));
        }
        let (hr, _) = resolve_radii(params)?;
        if hr == [0, 0, 0] {
            return Ok(Self::empty(dims));
        }
        let locked = store.locked_label_ids(params.channel_id)?;
        if locked.contains(&params.target_label) {
            return Ok(Self::empty(dims));
        }
        let occupied = store.list_occupied_l0_chunks(params.channel_id, params.t)?;
        if occupied.is_empty() {
            return Ok(Self::empty(dims));
        }

        let [nx, ny, nz] = dims;
        let mut target_mask: ChunkMaskMap = HashMap::new();
        for key in occupied {
            let chunk = store.read_chunk(key)?;
            let x0 = key.bx * LABEL_CHUNK_DIM;
            let y0 = key.by * LABEL_CHUNK_DIM;
            let z0 = key.bz * LABEL_CHUNK_DIM;
            let x_lim = x0
                .saturating_add(LABEL_CHUNK_DIM)
                .min(nx)
                .saturating_sub(x0) as usize;
            let y_lim = y0
                .saturating_add(LABEL_CHUNK_DIM)
                .min(ny)
                .saturating_sub(y0) as usize;
            let z_lim = z0
                .saturating_add(LABEL_CHUNK_DIM)
                .min(nz)
                .saturating_sub(z0) as usize;
            let mut words: Option<Box<[u32; CHUNK_MASK_WORDS]>> = None;
            for lz in 0..z_lim {
                for ly in 0..y_lim {
                    let row = (lz * 64 + ly) * 64;
                    for lx in 0..x_lim {
                        if chunk[row + lx] == params.target_label {
                            let w = words.get_or_insert_with(|| Box::new([0u32; CHUNK_MASK_WORDS]));
                            mask_set(w, lx, ly, lz);
                        }
                    }
                }
            }
            if let Some(w) = words {
                target_mask.insert([key.bx, key.by, key.bz], w);
            }
        }
        if target_mask.is_empty() {
            return Ok(Self::empty(dims));
        }

        let estimated_work_chunks = match params.op {
            MorphOp::Dilate => dilate_candidate_chunks(&target_mask, dims).len(),
            MorphOp::Erode => target_mask.len(),
            MorphOp::Open => target_mask.len().saturating_mul(2),
            MorphOp::Close => dilate_candidate_chunks(&target_mask, dims)
                .len()
                .saturating_mul(2),
        };
        Ok(Self {
            dims,
            target_mask,
            estimated_work_chunks,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.target_mask.is_empty()
    }

    pub fn estimated_work_chunks(&self) -> usize {
        self.estimated_work_chunks
    }
}

pub struct MorphologyDelta {
    pub added_chunks: HashMap<[u32; 3], Box<[u32; CHUNK_MASK_WORDS]>>,
    pub removed_chunks: HashMap<[u32; 3], Box<[u32; CHUNK_MASK_WORDS]>>,
    pub canceled: bool,
}

impl MorphologyDelta {
    fn empty(canceled: bool) -> Self {
        Self {
            added_chunks: HashMap::new(),
            removed_chunks: HashMap::new(),
            canceled,
        }
    }
}

pub struct MorphologyApplyResult {
    pub dirty_chunks: Vec<LabelChunkKey>,
    pub changed_voxels: usize,
}

pub fn compute_morphology(
    snapshot: &MorphologySnapshot,
    params: &MorphologyParams,
    cancel: Option<&AtomicBool>,
    progress: Option<&AtomicUsize>,
) -> Result<MorphologyDelta, AnnotationError> {
    let (hr, weights) = resolve_radii(params)?;
    if snapshot.target_mask.is_empty() || hr == [0, 0, 0] {
        return Ok(MorphologyDelta::empty(false));
    }
    let dims = snapshot.dims;
    match params.op {
        MorphOp::Dilate => {
            let Some(dilated) = binary_dilate_edt(
                &snapshot.target_mask,
                dims,
                hr,
                weights,
                None,
                cancel,
                progress,
            ) else {
                return Ok(MorphologyDelta::empty(true));
            };
            Ok(MorphologyDelta {
                added_chunks: mask_diff(&dilated, &snapshot.target_mask),
                removed_chunks: HashMap::new(),
                canceled: false,
            })
        }
        MorphOp::Erode => {
            let Some(eroded) = binary_erode_neumann_edt(
                &snapshot.target_mask,
                dims,
                hr,
                weights,
                cancel,
                progress,
            ) else {
                return Ok(MorphologyDelta::empty(true));
            };
            Ok(MorphologyDelta {
                added_chunks: HashMap::new(),
                removed_chunks: mask_diff(&snapshot.target_mask, &eroded),
                canceled: false,
            })
        }
        MorphOp::Open => {
            let Some(eroded) = binary_erode_neumann_edt(
                &snapshot.target_mask,
                dims,
                hr,
                weights,
                cancel,
                progress,
            ) else {
                return Ok(MorphologyDelta::empty(true));
            };
            let target_keys: HashSet<[u32; 3]> = snapshot.target_mask.keys().copied().collect();
            let Some(opened) = binary_dilate_edt(
                &eroded,
                dims,
                hr,
                weights,
                Some(&target_keys),
                cancel,
                progress,
            ) else {
                return Ok(MorphologyDelta::empty(true));
            };
            Ok(MorphologyDelta {
                added_chunks: HashMap::new(),
                removed_chunks: mask_diff(&snapshot.target_mask, &opened),
                canceled: false,
            })
        }
        MorphOp::Close => {
            let Some(dilated) = binary_dilate_edt(
                &snapshot.target_mask,
                dims,
                hr,
                weights,
                None,
                cancel,
                progress,
            ) else {
                return Ok(MorphologyDelta::empty(true));
            };
            let Some(closed) =
                binary_erode_neumann_edt(&dilated, dims, hr, weights, cancel, progress)
            else {
                return Ok(MorphologyDelta::empty(true));
            };
            Ok(MorphologyDelta {
                added_chunks: mask_diff(&closed, &snapshot.target_mask),
                removed_chunks: HashMap::new(),
                canceled: false,
            })
        }
    }
}

pub fn apply_morphology_result(
    store: &mut SegmentationStore,
    params: &MorphologyParams,
    delta: &MorphologyDelta,
) -> Result<MorphologyApplyResult, AnnotationError> {
    ensure_channel_writable(&store.conn, params.channel_id)?;
    if delta.canceled || (delta.added_chunks.is_empty() && delta.removed_chunks.is_empty()) {
        return Ok(MorphologyApplyResult {
            dirty_chunks: Vec::new(),
            changed_voxels: 0,
        });
    }
    let locked = store.locked_label_ids(params.channel_id)?;
    if locked.contains(&params.target_label) {
        return Ok(MorphologyApplyResult {
            dirty_chunks: Vec::new(),
            changed_voxels: 0,
        });
    }

    let mut edits: HashMap<LabelChunkKey, Vec<u16>> = HashMap::new();
    let mut changed_voxels = 0usize;

    for (&[bx, by, bz], bits) in &delta.removed_chunks {
        let key = LabelChunkKey {
            channel: params.channel_id,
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
                let idx = (word_idx << 5) | bit;
                if chunk[idx] == params.target_label {
                    chunk[idx] = 0;
                    changed_voxels += 1;
                    modified = true;
                }
            }
        }
        if modified {
            edits.insert(key, chunk);
        }
    }

    for (&[bx, by, bz], bits) in &delta.added_chunks {
        let key = LabelChunkKey {
            channel: params.channel_id,
            t: params.t,
            lod: 0,
            bx,
            by,
            bz,
        };
        let mut chunk = if let Some(existing) = edits.remove(&key) {
            existing
        } else {
            store.read_chunk(key)?
        };
        let mut modified = false;
        for (word_idx, &word_val) in bits.iter().enumerate() {
            let mut w = word_val;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                w &= w - 1;
                let idx = (word_idx << 5) | bit;
                let cur = chunk[idx];
                if cur != params.target_label
                    && (cur == 0 || !locked.contains(&cur))
                    && (cur == 0 || params.overwrite_others)
                {
                    chunk[idx] = params.target_label;
                    changed_voxels += 1;
                    modified = true;
                }
            }
        }
        if modified {
            edits.insert(key, chunk);
        }
    }

    if edits.is_empty() {
        return Ok(MorphologyApplyResult {
            dirty_chunks: Vec::new(),
            changed_voxels: 0,
        });
    }
    let name = match params.op {
        MorphOp::Dilate => "Dilate",
        MorphOp::Erode => "Erode",
        MorphOp::Open => "Open",
        MorphOp::Close => "Close",
    };
    let dirty_chunks = store.apply_l0_edits(name, edits)?;
    Ok(MorphologyApplyResult {
        dirty_chunks,
        changed_voxels,
    })
}

pub fn apply_morphology(
    store: &mut SegmentationStore,
    params: &MorphologyParams,
) -> Result<Vec<LabelChunkKey>, AnnotationError> {
    let snapshot = MorphologySnapshot::from_store(store, params)?;
    if snapshot.is_empty() {
        return Ok(Vec::new());
    }
    let delta = compute_morphology(&snapshot, params, None, None)?;
    Ok(apply_morphology_result(store, params, &delta)?.dirty_chunks)
}

pub fn expand_or_shrink_label(
    store: &mut SegmentationStore,
    channel_id: u32,
    t: u32,
    target_label: u16,
    delta_voxels: i32,
    overwrite_others: bool,
) -> Result<Vec<LabelChunkKey>, AnnotationError> {
    if delta_voxels == 0 || target_label == 0 {
        return Ok(Vec::new());
    }
    let op = if delta_voxels > 0 {
        MorphOp::Dilate
    } else {
        MorphOp::Erode
    };
    apply_morphology(
        store,
        &MorphologyParams {
            channel_id,
            t,
            target_label,
            op,
            radius: f64::from(delta_voxels.unsigned_abs()),
            physical_radius: false,
            spacing_um: [1.0, 1.0, 1.0],
            overwrite_others,
        },
    )
}

fn resolve_radii(params: &MorphologyParams) -> Result<([u32; 3], [f64; 3]), AnnotationError> {
    if !params.radius.is_finite() || params.radius <= 0.0 {
        return Ok(([0, 0, 0], [1.0, 1.0, 1.0]));
    }
    if params.physical_radius && !params.spacing_um.iter().all(|s| s.is_finite() && *s > 0.0) {
        return Err(AnnotationError::InvalidInput(
            "morphology spacing must be finite and positive".into(),
        ));
    }
    let (rx, ry, rz) = if params.physical_radius {
        (
            (params.radius / params.spacing_um[0].max(1e-6)).max(0.5),
            (params.radius / params.spacing_um[1].max(1e-6)).max(0.5),
            (params.radius / params.spacing_um[2].max(1e-6)).max(0.5),
        )
    } else {
        (params.radius, params.radius, params.radius)
    };
    if !rx.is_finite()
        || !ry.is_finite()
        || !rz.is_finite()
        || rx.ceil() > f64::from(MAX_MORPH_RADIUS_VOXELS)
        || ry.ceil() > f64::from(MAX_MORPH_RADIUS_VOXELS)
        || rz.ceil() > f64::from(MAX_MORPH_RADIUS_VOXELS)
    {
        return Err(AnnotationError::InvalidInput(format!(
            "morphology radius exceeds maximum of {MAX_MORPH_RADIUS_VOXELS} voxels"
        )));
    }
    let hr = [
        if rx >= 1.0 - 1e-6 {
            rx.ceil() as u32
        } else {
            0
        },
        if ry >= 1.0 - 1e-6 {
            ry.ceil() as u32
        } else {
            0
        },
        if rz >= 1.0 - 1e-6 {
            rz.ceil() as u32
        } else {
            0
        },
    ];
    let weights = [
        1.0 / (rx * rx).max(1e-9),
        1.0 / (ry * ry).max(1e-9),
        1.0 / (rz * rz).max(1e-9),
    ];
    Ok((hr, weights))
}

fn mask_diff(a: &ChunkMaskMap, b: &ChunkMaskMap) -> ChunkMaskMap {
    let mut out = HashMap::new();
    for (&coord, aw) in a {
        let mut diff = Box::new([0u32; CHUNK_MASK_WORDS]);
        let mut any = false;
        if let Some(bw) = b.get(&coord) {
            for i in 0..CHUNK_MASK_WORDS {
                let d = aw[i] & !bw[i];
                if d != 0 {
                    diff[i] = d;
                    any = true;
                }
            }
        } else {
            for i in 0..CHUNK_MASK_WORDS {
                if aw[i] != 0 {
                    diff[i] = aw[i];
                    any = true;
                }
            }
        }
        if any {
            out.insert(coord, diff);
        }
    }
    out
}
