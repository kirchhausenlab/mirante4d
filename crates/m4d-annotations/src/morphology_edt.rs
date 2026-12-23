use crate::labels::{LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub(crate) const CHUNK_MASK_WORDS: usize = LABEL_CHUNK_VOXELS / 32;
pub(crate) type ChunkMaskMap = HashMap<[u32; 3], Box<[u32; CHUNK_MASK_WORDS]>>;

#[inline]
pub(crate) fn mask_bit_index(lx: usize, ly: usize, lz: usize) -> usize {
    (lz << 12) | (ly << 6) | lx
}

#[inline]
pub(crate) fn mask_get(words: &[u32; CHUNK_MASK_WORDS], lx: usize, ly: usize, lz: usize) -> bool {
    let bit = mask_bit_index(lx, ly, lz);
    (words[bit >> 5] & (1u32 << (bit & 31))) != 0
}

#[inline]
pub(crate) fn mask_set(words: &mut [u32; CHUNK_MASK_WORDS], lx: usize, ly: usize, lz: usize) {
    let bit = mask_bit_index(lx, ly, lz);
    words[bit >> 5] |= 1u32 << (bit & 31);
}

struct MaskNeighborhood27<'a> {
    center: [i64; 3],
    slices: [Option<&'a [u32; CHUNK_MASK_WORDS]>; 27],
}

impl<'a> MaskNeighborhood27<'a> {
    fn new(src: &'a ChunkMaskMap, center: [u32; 3]) -> Self {
        let mut slices = [None; 27];
        for dz in -1..=1i64 {
            for dy in -1..=1i64 {
                for dx in -1..=1i64 {
                    let cx = i64::from(center[0]) + dx;
                    let cy = i64::from(center[1]) + dy;
                    let cz = i64::from(center[2]) + dz;
                    if cx >= 0 && cy >= 0 && cz >= 0 {
                        let slot = ((dz + 1) * 9 + (dy + 1) * 3 + (dx + 1)) as usize;
                        slices[slot] = src.get(&[cx as u32, cy as u32, cz as u32]).map(Box::as_ref);
                    }
                }
            }
        }
        Self {
            center: [
                i64::from(center[0]),
                i64::from(center[1]),
                i64::from(center[2]),
            ],
            slices,
        }
    }

    #[inline]
    fn get(&self, x: u32, y: u32, z: u32) -> bool {
        let dx = i64::from(x / LABEL_CHUNK_DIM) - self.center[0];
        let dy = i64::from(y / LABEL_CHUNK_DIM) - self.center[1];
        let dz = i64::from(z / LABEL_CHUNK_DIM) - self.center[2];
        debug_assert!((-1..=1).contains(&dx) && (-1..=1).contains(&dy) && (-1..=1).contains(&dz));
        let slot = ((dz + 1) * 9 + (dy + 1) * 3 + (dx + 1)) as usize;
        let Some(words) = self.slices[slot] else {
            return false;
        };
        mask_get(
            words,
            (x % LABEL_CHUNK_DIM) as usize,
            (y % LABEL_CHUNK_DIM) as usize,
            (z % LABEL_CHUNK_DIM) as usize,
        )
    }
}

struct EdtScratch {
    g1: Vec<f64>,
    g2: Vec<f64>,
    line_in: Vec<f64>,
    line_out: Vec<f64>,
    v: Vec<usize>,
    z: Vec<f64>,
}

impl EdtScratch {
    fn new() -> Self {
        Self {
            g1: Vec::new(),
            g2: Vec::new(),
            line_in: Vec::new(),
            line_out: Vec::new(),
            v: Vec::new(),
            z: Vec::new(),
        }
    }

    fn ensure(&mut self, max_len: usize, g1_len: usize, g2_len: usize) {
        if self.g1.len() < g1_len {
            self.g1.resize(g1_len, f64::INFINITY);
        }
        if self.g2.len() < g2_len {
            self.g2.resize(g2_len, f64::INFINITY);
        }
        if self.line_in.len() < max_len {
            self.line_in.resize(max_len, f64::INFINITY);
        }
        if self.line_out.len() < LABEL_CHUNK_DIM as usize {
            self.line_out
                .resize(LABEL_CHUNK_DIM as usize, f64::INFINITY);
        }
        if self.v.len() < max_len {
            self.v.resize(max_len, 0);
        }
        if self.z.len() < max_len + 1 {
            self.z.resize(max_len + 1, 0.0);
        }
    }
}

fn edt_1d_weighted_range(
    f: &[f64],
    out: &mut [f64],
    out_start: usize,
    w: f64,
    v: &mut [usize],
    z: &mut [f64],
) {
    let mut k = 0usize;
    let mut count = 0usize;
    for (q, &fq) in f.iter().enumerate() {
        if !fq.is_finite() {
            continue;
        }
        let qf = q as f64;
        if count == 0 {
            v[0] = q;
            z[0] = f64::NEG_INFINITY;
            z[1] = f64::INFINITY;
            count = 1;
            k = 0;
            continue;
        }
        loop {
            let r = v[k];
            let rf = r as f64;
            let s = (fq - f[r]) / (2.0 * w * (qf - rf)) + 0.5 * (qf + rf);
            if s <= z[k] {
                if k == 0 {
                    v[0] = q;
                    z[0] = f64::NEG_INFINITY;
                    z[1] = f64::INFINITY;
                    break;
                }
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f64::INFINITY;
                break;
            }
        }
    }
    if count == 0 {
        out.fill(f64::INFINITY);
        return;
    }
    let mut idx = 0usize;
    for (i, dst) in out.iter_mut().enumerate() {
        let pf = (out_start + i) as f64;
        while z[idx + 1] < pf {
            idx += 1;
        }
        let r = v[idx];
        let diff = pf - r as f64;
        *dst = f[r] + w * diff * diff;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_chunk_edt(
    mask: &ChunkMaskMap,
    coord: [u32; 3],
    dims: [u32; 3],
    hr: [u32; 3],
    weights: [f64; 3],
    invert_seed: bool,
    scratch: &mut EdtScratch,
    cancel: Option<&AtomicBool>,
) -> Result<Option<Box<[u32; CHUNK_MASK_WORDS]>>, ()> {
    let [nx, ny, nz] = dims;
    let [bx, by, bz] = coord;
    let x0 = bx * LABEL_CHUNK_DIM;
    let y0 = by * LABEL_CHUNK_DIM;
    let z0 = bz * LABEL_CHUNK_DIM;
    let x1 = x0.saturating_add(LABEL_CHUNK_DIM).min(nx);
    let y1 = y0.saturating_add(LABEL_CHUNK_DIM).min(ny);
    let z1 = z0.saturating_add(LABEL_CHUNK_DIM).min(nz);
    if x0 >= x1 || y0 >= y1 || z0 >= z1 {
        return Ok(None);
    }

    let cx = (x1 - x0) as usize;
    let cy = (y1 - y0) as usize;
    let cz = (z1 - z0) as usize;
    let tx0 = x0.saturating_sub(hr[0]);
    let tx1 = x1.saturating_add(hr[0]).min(nx);
    let ty0 = y0.saturating_sub(hr[1]);
    let ty1 = y1.saturating_add(hr[1]).min(ny);
    let tz0 = z0.saturating_sub(hr[2]);
    let tz1 = z1.saturating_add(hr[2]).min(nz);
    let tx = (tx1 - tx0) as usize;
    let ty = (ty1 - ty0) as usize;
    let tz = (tz1 - tz0) as usize;
    let ox = (x0 - tx0) as usize;
    let oy = (y0 - ty0) as usize;
    let oz = (z0 - tz0) as usize;

    let hood = MaskNeighborhood27::new(mask, coord);
    let g1_len = tz * ty * cx;
    let g2_len = tz * cy * cx;
    let max_len = tx.max(ty).max(tz);
    scratch.ensure(max_len, g1_len, g2_len);

    for tz_i in 0..tz {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(());
        }
        let gz = tz0 + tz_i as u32;
        for ty_i in 0..ty {
            let gy = ty0 + ty_i as u32;
            for tx_i in 0..tx {
                let gx = tx0 + tx_i as u32;
                let is_seed = hood.get(gx, gy, gz) ^ invert_seed;
                scratch.line_in[tx_i] = if is_seed { 0.0 } else { f64::INFINITY };
            }
            let dst_off = (tz_i * ty + ty_i) * cx;
            if hr[0] == 0 || tx == 1 {
                scratch.g1[dst_off..dst_off + cx].copy_from_slice(&scratch.line_in[ox..ox + cx]);
            } else {
                edt_1d_weighted_range(
                    &scratch.line_in[..tx],
                    &mut scratch.g1[dst_off..dst_off + cx],
                    ox,
                    weights[0],
                    &mut scratch.v[..tx],
                    &mut scratch.z[..tx + 1],
                );
            }
        }
    }

    for tz_i in 0..tz {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(());
        }
        if hr[1] == 0 || ty == 1 {
            let src_off = (tz_i * ty + oy) * cx;
            let dst_off = tz_i * cy * cx;
            let len = cy * cx;
            scratch.g2[dst_off..dst_off + len].copy_from_slice(&scratch.g1[src_off..src_off + len]);
        } else {
            for lx in 0..cx {
                for ty_i in 0..ty {
                    scratch.line_in[ty_i] = scratch.g1[(tz_i * ty + ty_i) * cx + lx];
                }
                edt_1d_weighted_range(
                    &scratch.line_in[..ty],
                    &mut scratch.line_out[..cy],
                    oy,
                    weights[1],
                    &mut scratch.v[..ty],
                    &mut scratch.z[..ty + 1],
                );
                let base = tz_i * cy * cx;
                for ly in 0..cy {
                    scratch.g2[base + ly * cx + lx] = scratch.line_out[ly];
                }
            }
        }
    }

    let threshold = 1.0 + 1e-9;
    let mut out_words: Option<Box<[u32; CHUNK_MASK_WORDS]>> = None;
    for ly in 0..cy {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(());
        }
        for lx in 0..cx {
            if hr[2] == 0 || tz == 1 {
                for lz in 0..cz {
                    let dist2 = scratch.g2[((oz + lz) * cy + ly) * cx + lx];
                    let on = if invert_seed {
                        dist2 > threshold
                    } else {
                        dist2 <= threshold
                    };
                    if on {
                        let w = out_words.get_or_insert_with(|| Box::new([0u32; CHUNK_MASK_WORDS]));
                        mask_set(w, lx, ly, lz);
                    }
                }
            } else {
                for tz_i in 0..tz {
                    scratch.line_in[tz_i] = scratch.g2[(tz_i * cy + ly) * cx + lx];
                }
                edt_1d_weighted_range(
                    &scratch.line_in[..tz],
                    &mut scratch.line_out[..cz],
                    oz,
                    weights[2],
                    &mut scratch.v[..tz],
                    &mut scratch.z[..tz + 1],
                );
                for lz in 0..cz {
                    let dist2 = scratch.line_out[lz];
                    let on = if invert_seed {
                        dist2 > threshold
                    } else {
                        dist2 <= threshold
                    };
                    if on {
                        let w = out_words.get_or_insert_with(|| Box::new([0u32; CHUNK_MASK_WORDS]));
                        mask_set(w, lx, ly, lz);
                    }
                }
            }
        }
    }

    Ok(out_words)
}

pub(crate) fn dilate_candidate_chunks(mask: &ChunkMaskMap, dims: [u32; 3]) -> Vec<[u32; 3]> {
    let gx = dims[0].div_ceil(LABEL_CHUNK_DIM);
    let gy = dims[1].div_ceil(LABEL_CHUNK_DIM);
    let gz = dims[2].div_ceil(LABEL_CHUNK_DIM);
    let mut set = HashSet::new();
    for &[bx, by, bz] in mask.keys() {
        let z0 = bz.saturating_sub(1);
        let z1 = (bz + 1).min(gz.saturating_sub(1));
        let y0 = by.saturating_sub(1);
        let y1 = (by + 1).min(gy.saturating_sub(1));
        let x0 = bx.saturating_sub(1);
        let x1 = (bx + 1).min(gx.saturating_sub(1));
        for cz in z0..=z1 {
            for cy in y0..=y1 {
                for cx in x0..=x1 {
                    set.insert([cx, cy, cz]);
                }
            }
        }
    }
    let mut list: Vec<[u32; 3]> = set.into_iter().collect();
    list.sort_unstable();
    list
}

pub(crate) fn binary_dilate_edt(
    mask: &ChunkMaskMap,
    dims: [u32; 3],
    hr: [u32; 3],
    weights: [f64; 3],
    restrict_to: Option<&HashSet<[u32; 3]>>,
    cancel: Option<&AtomicBool>,
    progress: Option<&AtomicUsize>,
) -> Option<ChunkMaskMap> {
    if mask.is_empty() {
        return Some(HashMap::new());
    }
    let candidates = match restrict_to {
        Some(set) => {
            let mut list: Vec<[u32; 3]> = set.iter().copied().collect();
            list.sort_unstable();
            list
        }
        None => dilate_candidate_chunks(mask, dims),
    };
    let mut scratch = EdtScratch::new();
    let mut out = HashMap::new();
    for coord in candidates {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        let chunk_res =
            run_chunk_edt(mask, coord, dims, hr, weights, false, &mut scratch, cancel).ok()?;
        if let Some(words) = chunk_res {
            out.insert(coord, words);
        }
        if let Some(p) = progress {
            p.fetch_add(1, Ordering::Relaxed);
        }
    }
    Some(out)
}

pub(crate) fn binary_erode_neumann_edt(
    mask: &ChunkMaskMap,
    dims: [u32; 3],
    hr: [u32; 3],
    weights: [f64; 3],
    cancel: Option<&AtomicBool>,
    progress: Option<&AtomicUsize>,
) -> Option<ChunkMaskMap> {
    if mask.is_empty() {
        return Some(HashMap::new());
    }
    let mut candidates: Vec<[u32; 3]> = mask.keys().copied().collect();
    candidates.sort_unstable();
    let mut scratch = EdtScratch::new();
    let mut out = HashMap::new();
    for coord in candidates {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        let chunk_res =
            run_chunk_edt(mask, coord, dims, hr, weights, true, &mut scratch, cancel).ok()?;
        if let Some(words) = chunk_res {
            out.insert(coord, words);
        }
        if let Some(p) = progress {
            p.fetch_add(1, Ordering::Relaxed);
        }
    }
    Some(out)
}
