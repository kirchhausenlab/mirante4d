use crate::background::{
    BackgroundMaskConfig, BrickBackgroundMask, MaskBrick, resolve_background_seeds,
};
use crate::background_dilate::{brick_in_bounds_lim, normalize_mask_brick};
use crate::error::PackagingError;
use crate::source::SourceDataset;
use m4d_format::{BRICK_CORE_DIM, BRICK_MASK_WORDS};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

enum EligibleBrick {
    None,
    All,
    Mixed(Box<[u32; BRICK_MASK_WORDS]>),
}

impl EligibleBrick {
    #[inline]
    fn get(&self, lx: u32, ly: u32, lz: u32) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Mixed(words) => {
                let bit = ((lz as usize) << 12) | ((ly as usize) << 6) | (lx as usize);
                (words[bit >> 5] & (1u32 << (bit & 31))) != 0
            }
        }
    }
}

#[inline]
pub(crate) fn matches_target_value(fv: f64, tv: f64) -> bool {
    (fv - tv).abs() <= (tv.abs() * 1e-6).max(1e-12)
}

#[inline]
fn merge_mask_brick(dst: &mut MaskBrick, src: MaskBrick) {
    match (&mut *dst, src) {
        (MaskBrick::AllMasked, _) | (_, MaskBrick::AllValid) => {}
        (_, MaskBrick::AllMasked) => *dst = MaskBrick::AllMasked,
        (MaskBrick::AllValid, other) => *dst = other,
        (MaskBrick::Mixed(dw), MaskBrick::Mixed(sw)) => {
            for (d, s) in dw.iter_mut().zip(sw.iter()) {
                *d |= *s;
            }
        }
    }
}

struct BrickAccum {
    eligible_words: Option<Box<[u32; BRICK_MASK_WORDS]>>,
    eligible_count: usize,
    nf_words: Option<Box<[u32; BRICK_MASK_WORDS]>>,
    nf_count: usize,
}

impl BrickAccum {
    fn new() -> Self {
        Self {
            eligible_words: None,
            eligible_count: 0,
            nf_words: None,
            nf_count: 0,
        }
    }

    fn finish(self, total_in: usize, track_nonfinite: bool) -> (EligibleBrick, Option<MaskBrick>) {
        let elig = if self.eligible_count == 0 {
            EligibleBrick::None
        } else if self.eligible_count == total_in {
            EligibleBrick::All
        } else {
            EligibleBrick::Mixed(self.eligible_words.unwrap())
        };
        let nf = track_nonfinite.then(|| {
            if self.nf_count == 0 {
                MaskBrick::AllValid
            } else if self.nf_count == total_in {
                MaskBrick::AllMasked
            } else {
                MaskBrick::Mixed(self.nf_words.unwrap())
            }
        });
        (elig, nf)
    }
}

pub(crate) fn build_mask_for_volume(
    source: &SourceDataset,
    t: u32,
    c: u32,
    cfg: &BackgroundMaskConfig,
    cancel: &AtomicBool,
) -> Result<BrickBackgroundMask, PackagingError> {
    let dims = source.dimensions_xyz();
    if !cfg.is_active() || dims.contains(&0) {
        return Ok(BrickBackgroundMask::empty(dims));
    }

    let [nx, ny, nz] = dims;
    let gx = nx.div_ceil(BRICK_CORE_DIM);
    let gy = ny.div_ceil(BRICK_CORE_DIM);
    let gz = nz.div_ceil(BRICK_CORE_DIM);

    let mut finite_targets: Vec<f64> = cfg
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let resolved_seeds = if !cfg.seeds.is_empty() {
        resolve_background_seeds(source, t, c, &cfg.seeds)?
    } else {
        Vec::new()
    };
    let mut seed_has_nonfinite = false;
    for rs in &resolved_seeds {
        if rs.value.is_finite() {
            finite_targets.push(rs.value);
        } else {
            seed_has_nonfinite = true;
        }
    }
    let flood_matches_nonfinite = cfg.remove_nonfinite || seed_has_nonfinite;
    if finite_targets.is_empty() && !flood_matches_nonfinite {
        return Ok(BrickBackgroundMask::empty(dims));
    }

    let plane_bytes = u64::from(nx)
        .saturating_mul(u64::from(ny))
        .saturating_mul(4)
        .max(1);
    let batch_z = ((64 * 1024 * 1024u64) / plane_bytes).clamp(1, 8) as u32;

    let total_bricks = (gx as usize) * (gy as usize) * (gz as usize);
    let mut eligible: Vec<EligibleBrick> = Vec::with_capacity(total_bricks);
    let mut nonfinite_bricks: Vec<MaskBrick> = if cfg.remove_nonfinite {
        Vec::with_capacity(total_bricks)
    } else {
        Vec::new()
    };

    for bz in 0..gz {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let z0 = bz * BRICK_CORE_DIM;
        let lim_z = brick_in_bounds_lim(bz, nz);
        let slab_len = (gy as usize) * (gx as usize);
        let mut accums: Vec<BrickAccum> = (0..slab_len).map(|_| BrickAccum::new()).collect();

        let mut lz_start = 0u32;
        while lz_start < lim_z {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let lz_end = (lz_start + batch_z).min(lim_z);
            let planes: Vec<Vec<f32>> = (lz_start..lz_end)
                .into_par_iter()
                .map(|lz| -> Result<Vec<f32>, PackagingError> {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(PackagingError::Cancelled);
                    }
                    source.read_plane_f32(t, c, z0 + lz)
                })
                .collect::<Result<Vec<_>, _>>()?;

            accums.par_iter_mut().enumerate().for_each(|(idx, acc)| {
                let by = (idx as u32) / gx;
                let bx = (idx as u32) % gx;
                let x0 = bx * BRICK_CORE_DIM;
                let y0 = by * BRICK_CORE_DIM;
                let lim_x = brick_in_bounds_lim(bx, nx);
                let lim_y = brick_in_bounds_lim(by, ny);

                for (pi, plane) in planes.iter().enumerate() {
                    let lz = lz_start + pi as u32;
                    for ly in 0..lim_y {
                        let row_off = ((y0 + ly) as usize) * (nx as usize) + (x0 as usize);
                        let row = &plane[row_off..row_off + lim_x as usize];
                        let bit_row_base = ((lz as usize) << 12) | ((ly as usize) << 6);
                        for (lx, &v) in row.iter().enumerate() {
                            let is_nf = !v.is_finite();
                            let matched = if is_nf {
                                flood_matches_nonfinite
                            } else {
                                let fv = f64::from(v);
                                finite_targets
                                    .iter()
                                    .any(|&tv| matches_target_value(fv, tv))
                            };
                            if matched {
                                acc.eligible_count += 1;
                                let w = acc
                                    .eligible_words
                                    .get_or_insert_with(|| Box::new([0u32; BRICK_MASK_WORDS]));
                                let bit = bit_row_base | lx;
                                w[bit >> 5] |= 1u32 << (bit & 31);
                            }
                            if cfg.remove_nonfinite && is_nf {
                                acc.nf_count += 1;
                                let w = acc
                                    .nf_words
                                    .get_or_insert_with(|| Box::new([0u32; BRICK_MASK_WORDS]));
                                let bit = bit_row_base | lx;
                                w[bit >> 5] |= 1u32 << (bit & 31);
                            }
                        }
                    }
                }
            });

            lz_start = lz_end;
        }

        for (idx, acc) in accums.into_iter().enumerate() {
            let by = (idx as u32) / gx;
            let bx = (idx as u32) % gx;
            let lim_x = brick_in_bounds_lim(bx, nx);
            let lim_y = brick_in_bounds_lim(by, ny);
            let total_in = (lim_x as usize) * (lim_y as usize) * (lim_z as usize);
            let (elig, nf) = acc.finish(total_in, cfg.remove_nonfinite);
            eligible.push(elig);
            if let Some(nb) = nf {
                nonfinite_bricks.push(nb);
            }
        }
    }

    if eligible.iter().all(|b| matches!(b, EligibleBrick::None)) {
        return Ok(BrickBackgroundMask::empty(dims));
    }

    let grid = [gx, gy, gz];
    let mut flooded: Vec<MaskBrick> = (0..total_bricks).map(|_| MaskBrick::AllValid).collect();
    let mut brick_queue: VecDeque<[u32; 3]> = VecDeque::new();
    let mut voxel_queue: VecDeque<[u32; 3]> = VecDeque::new();

    let bidx = |bx: u32, by: u32, bz: u32| -> usize {
        ((bz as usize * gy as usize) + by as usize) * gx as usize + bx as usize
    };

    let try_seed = |x: u32,
                    y: u32,
                    z: u32,
                    flooded: &mut [MaskBrick],
                    brick_queue: &mut VecDeque<[u32; 3]>,
                    voxel_queue: &mut VecDeque<[u32; 3]>| {
        let bx = x / BRICK_CORE_DIM;
        let by = y / BRICK_CORE_DIM;
        let bz = z / BRICK_CORE_DIM;
        let bi = bidx(bx, by, bz);
        match &eligible[bi] {
            EligibleBrick::None => {}
            EligibleBrick::All => {
                if !matches!(flooded[bi], MaskBrick::AllMasked) {
                    flooded[bi] = MaskBrick::AllMasked;
                    brick_queue.push_back([bx, by, bz]);
                }
            }
            EligibleBrick::Mixed(_) => {
                let lx = x % BRICK_CORE_DIM;
                let ly = y % BRICK_CORE_DIM;
                let lz = z % BRICK_CORE_DIM;
                if !eligible[bi].get(lx, ly, lz) {
                    return;
                }
                if set_flood_voxel(&mut flooded[bi], lx, ly, lz) {
                    voxel_queue.push_back([x, y, z]);
                }
            }
        }
    };

    let seed_from_border = cfg.values.iter().any(|v| v.is_finite());
    if seed_from_border {
        seed_border_voxels(
            dims,
            grid,
            &eligible,
            &mut flooded,
            &mut brick_queue,
            &mut voxel_queue,
            &try_seed,
            cancel,
        )?;
    }

    for &[sx, sy, sz] in &cfg.seeds {
        if sx < nx && sy < ny && sz < nz {
            try_seed(sx, sy, sz, &mut flooded, &mut brick_queue, &mut voxel_queue);
        }
    }

    run_flood_bfs(
        dims,
        grid,
        &eligible,
        &mut flooded,
        &mut brick_queue,
        &mut voxel_queue,
        &try_seed,
        cancel,
    )?;

    if cfg.remove_nonfinite {
        for (dst, src) in flooded.iter_mut().zip(nonfinite_bricks) {
            merge_mask_brick(dst, src);
        }
    }

    let mut any_masked = false;
    for bz in 0..gz {
        for by in 0..gy {
            for bx in 0..gx {
                let bi = bidx(bx, by, bz);
                let lim = [
                    brick_in_bounds_lim(bx, nx),
                    brick_in_bounds_lim(by, ny),
                    brick_in_bounds_lim(bz, nz),
                ];
                let slot = std::mem::replace(&mut flooded[bi], MaskBrick::AllValid);
                flooded[bi] = match slot {
                    MaskBrick::Mixed(words) => normalize_mask_brick(words, lim),
                    other => other,
                };
                if !matches!(flooded[bi], MaskBrick::AllValid) {
                    any_masked = true;
                }
            }
        }
    }

    if !any_masked {
        return Ok(BrickBackgroundMask::empty(dims));
    }

    Ok(BrickBackgroundMask {
        dims,
        grid,
        bricks: flooded,
        any_masked,
    })
}

#[allow(clippy::too_many_arguments)]
fn seed_border_voxels<F>(
    dims: [u32; 3],
    grid: [u32; 3],
    eligible: &[EligibleBrick],
    flooded: &mut [MaskBrick],
    brick_queue: &mut VecDeque<[u32; 3]>,
    voxel_queue: &mut VecDeque<[u32; 3]>,
    try_seed: &F,
    cancel: &AtomicBool,
) -> Result<(), PackagingError>
where
    F: Fn(u32, u32, u32, &mut [MaskBrick], &mut VecDeque<[u32; 3]>, &mut VecDeque<[u32; 3]>),
{
    let [nx, ny, nz] = dims;
    let [gx, gy, gz] = grid;
    for bz in 0..gz {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        for by in 0..gy {
            for bx in 0..gx {
                let is_border_brick =
                    bx == 0 || by == 0 || bz == 0 || bx + 1 == gx || by + 1 == gy || bz + 1 == gz;
                if !is_border_brick {
                    continue;
                }
                let bi = ((bz as usize * gy as usize) + by as usize) * gx as usize + bx as usize;
                match &eligible[bi] {
                    EligibleBrick::None => {}
                    EligibleBrick::All => {
                        if !matches!(flooded[bi], MaskBrick::AllMasked) {
                            flooded[bi] = MaskBrick::AllMasked;
                            brick_queue.push_back([bx, by, bz]);
                        }
                    }
                    EligibleBrick::Mixed(_) => {
                        let x0 = bx * BRICK_CORE_DIM;
                        let y0 = by * BRICK_CORE_DIM;
                        let z0 = bz * BRICK_CORE_DIM;
                        let lim_x = brick_in_bounds_lim(bx, nx);
                        let lim_y = brick_in_bounds_lim(by, ny);
                        let lim_z = brick_in_bounds_lim(bz, nz);
                        for lz in 0..lim_z {
                            let gz_i = z0 + lz;
                            let z_edge = gz_i == 0 || gz_i + 1 == nz;
                            for ly in 0..lim_y {
                                let gy_i = y0 + ly;
                                let y_edge = gy_i == 0 || gy_i + 1 == ny;
                                if z_edge || y_edge {
                                    for lx in 0..lim_x {
                                        try_seed(
                                            x0 + lx,
                                            gy_i,
                                            gz_i,
                                            flooded,
                                            brick_queue,
                                            voxel_queue,
                                        );
                                    }
                                } else {
                                    if x0 == 0 {
                                        try_seed(0, gy_i, gz_i, flooded, brick_queue, voxel_queue);
                                    }
                                    if x0 + lim_x == nx {
                                        try_seed(
                                            nx - 1,
                                            gy_i,
                                            gz_i,
                                            flooded,
                                            brick_queue,
                                            voxel_queue,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_flood_bfs<F>(
    dims: [u32; 3],
    grid: [u32; 3],
    eligible: &[EligibleBrick],
    flooded: &mut [MaskBrick],
    brick_queue: &mut VecDeque<[u32; 3]>,
    voxel_queue: &mut VecDeque<[u32; 3]>,
    try_seed: &F,
    cancel: &AtomicBool,
) -> Result<(), PackagingError>
where
    F: Fn(u32, u32, u32, &mut [MaskBrick], &mut VecDeque<[u32; 3]>, &mut VecDeque<[u32; 3]>),
{
    let [nx, ny, nz] = dims;
    let [gx, gy, gz] = grid;
    let bidx = |bx: u32, by: u32, bz: u32| -> usize {
        ((bz as usize * gy as usize) + by as usize) * gx as usize + bx as usize
    };
    let mut pops = 0u64;
    while !brick_queue.is_empty() || !voxel_queue.is_empty() {
        while let Some([bx, by, bz]) = brick_queue.pop_front() {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let x0 = bx * BRICK_CORE_DIM;
            let y0 = by * BRICK_CORE_DIM;
            let z0 = bz * BRICK_CORE_DIM;
            let lim_x = brick_in_bounds_lim(bx, nx);
            let lim_y = brick_in_bounds_lim(by, ny);
            let lim_z = brick_in_bounds_lim(bz, nz);

            let faces: [([i64; 3], u8); 6] = [
                ([-1, 0, 0], 0),
                ([1, 0, 0], 1),
                ([0, -1, 0], 2),
                ([0, 1, 0], 3),
                ([0, 0, -1], 4),
                ([0, 0, 1], 5),
            ];
            for ([dx, dy, dz], face) in faces {
                let nbx = i64::from(bx) + dx;
                let nby = i64::from(by) + dy;
                let nbz = i64::from(bz) + dz;
                if nbx < 0
                    || nby < 0
                    || nbz < 0
                    || nbx >= i64::from(gx)
                    || nby >= i64::from(gy)
                    || nbz >= i64::from(gz)
                {
                    continue;
                }
                let nbx = nbx as u32;
                let nby = nby as u32;
                let nbz = nbz as u32;
                let nbi = bidx(nbx, nby, nbz);
                match &eligible[nbi] {
                    EligibleBrick::None => {}
                    EligibleBrick::All => {
                        if !matches!(flooded[nbi], MaskBrick::AllMasked) {
                            flooded[nbi] = MaskBrick::AllMasked;
                            brick_queue.push_back([nbx, nby, nbz]);
                        }
                    }
                    EligibleBrick::Mixed(_) => match face {
                        0 => {
                            let tx = nbx * BRICK_CORE_DIM + brick_in_bounds_lim(nbx, nx) - 1;
                            for lz in 0..lim_z {
                                for ly in 0..lim_y {
                                    try_seed(
                                        tx,
                                        y0 + ly,
                                        z0 + lz,
                                        flooded,
                                        brick_queue,
                                        voxel_queue,
                                    );
                                }
                            }
                        }
                        1 => {
                            let tx = nbx * BRICK_CORE_DIM;
                            for lz in 0..lim_z {
                                for ly in 0..lim_y {
                                    try_seed(
                                        tx,
                                        y0 + ly,
                                        z0 + lz,
                                        flooded,
                                        brick_queue,
                                        voxel_queue,
                                    );
                                }
                            }
                        }
                        2 => {
                            let ty = nby * BRICK_CORE_DIM + brick_in_bounds_lim(nby, ny) - 1;
                            for lz in 0..lim_z {
                                for lx in 0..lim_x {
                                    try_seed(
                                        x0 + lx,
                                        ty,
                                        z0 + lz,
                                        flooded,
                                        brick_queue,
                                        voxel_queue,
                                    );
                                }
                            }
                        }
                        3 => {
                            let ty = nby * BRICK_CORE_DIM;
                            for lz in 0..lim_z {
                                for lx in 0..lim_x {
                                    try_seed(
                                        x0 + lx,
                                        ty,
                                        z0 + lz,
                                        flooded,
                                        brick_queue,
                                        voxel_queue,
                                    );
                                }
                            }
                        }
                        4 => {
                            let tz = nbz * BRICK_CORE_DIM + brick_in_bounds_lim(nbz, nz) - 1;
                            for ly in 0..lim_y {
                                for lx in 0..lim_x {
                                    try_seed(
                                        x0 + lx,
                                        y0 + ly,
                                        tz,
                                        flooded,
                                        brick_queue,
                                        voxel_queue,
                                    );
                                }
                            }
                        }
                        _ => {
                            let tz = nbz * BRICK_CORE_DIM;
                            for ly in 0..lim_y {
                                for lx in 0..lim_x {
                                    try_seed(
                                        x0 + lx,
                                        y0 + ly,
                                        tz,
                                        flooded,
                                        brick_queue,
                                        voxel_queue,
                                    );
                                }
                            }
                        }
                    },
                }
            }
        }

        while let Some([x, y, z]) = voxel_queue.pop_front() {
            pops += 1;
            if pops.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let neighbors = [
                (x.wrapping_sub(1), y, z, x > 0),
                (x + 1, y, z, x + 1 < nx),
                (x, y.wrapping_sub(1), z, y > 0),
                (x, y + 1, z, y + 1 < ny),
                (x, y, z.wrapping_sub(1), z > 0),
                (x, y, z + 1, z + 1 < nz),
            ];
            for (nx_i, ny_i, nz_i, valid) in neighbors {
                if valid {
                    try_seed(nx_i, ny_i, nz_i, flooded, brick_queue, voxel_queue);
                }
            }
        }
    }
    Ok(())
}

#[inline]
fn set_flood_voxel(brick: &mut MaskBrick, lx: u32, ly: u32, lz: u32) -> bool {
    match brick {
        MaskBrick::AllMasked => false,
        MaskBrick::AllValid => {
            let mut words = Box::new([0u32; BRICK_MASK_WORDS]);
            let bit = ((lz as usize) << 12) | ((ly as usize) << 6) | (lx as usize);
            words[bit >> 5] |= 1u32 << (bit & 31);
            *brick = MaskBrick::Mixed(words);
            true
        }
        MaskBrick::Mixed(words) => {
            let bit = ((lz as usize) << 12) | ((ly as usize) << 6) | (lx as usize);
            let m = 1u32 << (bit & 31);
            let was = (words[bit >> 5] & m) != 0;
            words[bit >> 5] |= m;
            !was
        }
    }
}
