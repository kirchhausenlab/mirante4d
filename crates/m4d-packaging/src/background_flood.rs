use crate::background::{
    BackgroundMaskConfig, BrickBackgroundMask, MaskBrick, resolve_background_seeds,
};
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
fn brick_in_bounds_lim(coord: u32, dim: u32) -> u32 {
    dim.saturating_sub(coord * BRICK_CORE_DIM)
        .min(BRICK_CORE_DIM)
}

#[inline]
fn count_in_bounds_ones(words: &[u32; BRICK_MASK_WORDS], lim: [u32; 3]) -> usize {
    if lim == [BRICK_CORE_DIM; 3] {
        return words.iter().map(|w| w.count_ones() as usize).sum();
    }
    let mut cnt = 0usize;
    for lz in 0..lim[2] {
        for ly in 0..lim[1] {
            let row_base = ((lz as usize) << 12) | ((ly as usize) << 6);
            for lx in 0..lim[0] {
                let bit = row_base | (lx as usize);
                if (words[bit >> 5] & (1u32 << (bit & 31))) != 0 {
                    cnt += 1;
                }
            }
        }
    }
    cnt
}

#[inline]
fn normalize_mask_brick(words: Box<[u32; BRICK_MASK_WORDS]>, lim: [u32; 3]) -> MaskBrick {
    let total = (lim[0] as usize) * (lim[1] as usize) * (lim[2] as usize);
    let ones = count_in_bounds_ones(&words, lim);
    if ones == 0 {
        MaskBrick::AllValid
    } else if ones == total {
        MaskBrick::AllMasked
    } else {
        MaskBrick::Mixed(words)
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

    let mut target_values = cfg.values.clone();
    let resolved_seeds = if !cfg.seeds.is_empty() {
        resolve_background_seeds(source, t, c, &cfg.seeds)?
    } else {
        Vec::new()
    };
    let mut remove_nonfinite = cfg.remove_nonfinite;
    for rs in &resolved_seeds {
        if rs.value.is_finite() {
            target_values.push(rs.value);
        } else {
            remove_nonfinite = true;
        }
    }
    if target_values.is_empty() && !remove_nonfinite {
        return Ok(BrickBackgroundMask::empty(dims));
    }

    let total_bricks = (gx as usize) * (gy as usize) * (gz as usize);
    let mut eligible: Vec<EligibleBrick> = Vec::with_capacity(total_bricks);

    for bz in 0..gz {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let z0 = bz * BRICK_CORE_DIM;
        let lim_z = brick_in_bounds_lim(bz, nz);
        let planes: Vec<Vec<f32>> = (0..lim_z)
            .into_par_iter()
            .map(|lz| -> Result<Vec<f32>, PackagingError> {
                if cancel.load(Ordering::Relaxed) {
                    return Err(PackagingError::Cancelled);
                }
                source.read_plane_f32(t, c, z0 + lz)
            })
            .collect::<Result<Vec<_>, _>>()?;

        let slab_bricks: Vec<EligibleBrick> = (0..(gy * gx))
            .into_par_iter()
            .map(|idx| {
                let by = idx / gx;
                let bx = idx % gx;
                let x0 = bx * BRICK_CORE_DIM;
                let y0 = by * BRICK_CORE_DIM;
                let lim_x = brick_in_bounds_lim(bx, nx);
                let lim_y = brick_in_bounds_lim(by, ny);
                let total_in = (lim_x as usize) * (lim_y as usize) * (lim_z as usize);

                let mut words: Option<Box<[u32; BRICK_MASK_WORDS]>> = None;
                let mut matched_count = 0usize;

                for lz in 0..lim_z {
                    let plane = &planes[lz as usize];
                    for ly in 0..lim_y {
                        let row_off = ((y0 + ly) as usize) * (nx as usize) + (x0 as usize);
                        let row = &plane[row_off..row_off + lim_x as usize];
                        let bit_row_base = ((lz as usize) << 12) | ((ly as usize) << 6);
                        for (lx, &v) in row.iter().enumerate() {
                            let matched = if !v.is_finite() {
                                remove_nonfinite
                            } else {
                                let fv = f64::from(v);
                                target_values.iter().any(|&tv| (fv - tv).abs() <= 1e-4)
                            };
                            if matched {
                                matched_count += 1;
                                let w =
                                    words.get_or_insert_with(|| Box::new([0u32; BRICK_MASK_WORDS]));
                                let bit = bit_row_base | lx;
                                w[bit >> 5] |= 1u32 << (bit & 31);
                            }
                        }
                    }
                }

                if matched_count == 0 {
                    EligibleBrick::None
                } else if matched_count == total_in {
                    EligibleBrick::All
                } else {
                    EligibleBrick::Mixed(words.unwrap())
                }
            })
            .collect();

        eligible.extend(slab_bricks);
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

    let seed_from_border = !cfg.values.is_empty() || cfg.remove_nonfinite || cfg.seeds.is_empty();
    if seed_from_border {
        for bz in 0..gz {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            for by in 0..gy {
                for bx in 0..gx {
                    let is_border_brick = bx == 0
                        || by == 0
                        || bz == 0
                        || bx + 1 == gx
                        || by + 1 == gy
                        || bz + 1 == gz;
                    if !is_border_brick {
                        continue;
                    }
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
                                                &mut flooded,
                                                &mut brick_queue,
                                                &mut voxel_queue,
                                            );
                                        }
                                    } else {
                                        if x0 == 0 {
                                            try_seed(
                                                0,
                                                gy_i,
                                                gz_i,
                                                &mut flooded,
                                                &mut brick_queue,
                                                &mut voxel_queue,
                                            );
                                        }
                                        if x0 + lim_x == nx {
                                            try_seed(
                                                nx - 1,
                                                gy_i,
                                                gz_i,
                                                &mut flooded,
                                                &mut brick_queue,
                                                &mut voxel_queue,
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
    }

    for &[sx, sy, sz] in &cfg.seeds {
        if sx < nx && sy < ny && sz < nz {
            try_seed(sx, sy, sz, &mut flooded, &mut brick_queue, &mut voxel_queue);
        }
    }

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
                                        &mut flooded,
                                        &mut brick_queue,
                                        &mut voxel_queue,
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
                                        &mut flooded,
                                        &mut brick_queue,
                                        &mut voxel_queue,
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
                                        &mut flooded,
                                        &mut brick_queue,
                                        &mut voxel_queue,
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
                                        &mut flooded,
                                        &mut brick_queue,
                                        &mut voxel_queue,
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
                                        &mut flooded,
                                        &mut brick_queue,
                                        &mut voxel_queue,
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
                                        &mut flooded,
                                        &mut brick_queue,
                                        &mut voxel_queue,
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
                    try_seed(
                        nx_i,
                        ny_i,
                        nz_i,
                        &mut flooded,
                        &mut brick_queue,
                        &mut voxel_queue,
                    );
                }
            }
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

pub(crate) fn dilate_separable(
    mask: &BrickBackgroundMask,
    radius: u32,
    cancel: &AtomicBool,
) -> Result<BrickBackgroundMask, PackagingError> {
    if radius == 0 || mask.is_empty() {
        return Ok(BrickBackgroundMask {
            dims: mask.dims,
            grid: mask.grid,
            bricks: mask.bricks.clone(),
            any_masked: mask.any_masked,
        });
    }
    let after_x = dilate_axis(mask, 0, radius, cancel)?;
    let after_y = dilate_axis(&after_x, 1, radius, cancel)?;
    dilate_axis(&after_y, 2, radius, cancel)
}

fn dilate_axis(
    mask: &BrickBackgroundMask,
    axis: usize,
    radius: u32,
    cancel: &AtomicBool,
) -> Result<BrickBackgroundMask, PackagingError> {
    let [nx, ny, nz] = mask.dims;
    let [gx, gy, gz] = mask.grid;
    let total = (gx as usize) * (gy as usize) * (gz as usize);
    let r = radius as i64;
    let brick_r = radius.div_ceil(BRICK_CORE_DIM) as i64;
    let dims_i = [i64::from(nx), i64::from(ny), i64::from(nz)];
    let grid_i = [i64::from(gx), i64::from(gy), i64::from(gz)];

    let out_bricks: Vec<MaskBrick> = (0..total)
        .into_par_iter()
        .map(|bi| -> Result<MaskBrick, PackagingError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let bx = (bi % gx as usize) as u32;
            let by = ((bi / gx as usize) % gy as usize) as u32;
            let bz = (bi / ((gx as usize) * (gy as usize))) as u32;
            if matches!(mask.bricks[bi], MaskBrick::AllMasked) {
                return Ok(MaskBrick::AllMasked);
            }
            let bcoord = [i64::from(bx), i64::from(by), i64::from(bz)];
            let mut any_nearby = false;
            for db in -brick_r..=brick_r {
                let nb = bcoord[axis] + db;
                if nb < 0 || nb >= grid_i[axis] {
                    continue;
                }
                let mut tc = [bx, by, bz];
                tc[axis] = nb as u32;
                let nbi = mask.brick_index(tc[0], tc[1], tc[2]);
                if !matches!(mask.bricks[nbi], MaskBrick::AllValid) {
                    any_nearby = true;
                    break;
                }
            }
            if !any_nearby {
                return Ok(MaskBrick::AllValid);
            }

            let lim = [
                brick_in_bounds_lim(bx, nx),
                brick_in_bounds_lim(by, ny),
                brick_in_bounds_lim(bz, nz),
            ];
            let base = [
                bx * BRICK_CORE_DIM,
                by * BRICK_CORE_DIM,
                bz * BRICK_CORE_DIM,
            ];
            let mut words = Box::new([0u32; BRICK_MASK_WORDS]);
            let g0 = i64::from(base[axis]);
            let g1 = g0 + i64::from(lim[axis]) - 1;
            let s_lo = (g0 - r).max(0);
            let s_hi = (g1 + r).min(dims_i[axis] - 1);
            let span = (s_hi - s_lo + 1) as usize;
            let mut strip = vec![false; span];
            let (oa, ob) = match axis {
                0 => (1usize, 2usize),
                1 => (0usize, 2usize),
                _ => (0usize, 1usize),
            };
            for lb in 0..lim[ob] {
                for la in 0..lim[oa] {
                    let mut p = base;
                    p[oa] = base[oa] + la;
                    p[ob] = base[ob] + lb;
                    let mut last_hit = i64::MIN / 4;
                    for (si, g) in (s_lo..=s_hi).enumerate() {
                        p[axis] = g as u32;
                        let m = mask.is_masked(p[0], p[1], p[2]);
                        strip[si] = m;
                        if m {
                            last_hit = g;
                        }
                        if g >= g0 && g <= g1 && g - last_hit <= r {
                            let mut lc = [0u32; 3];
                            lc[oa] = la;
                            lc[ob] = lb;
                            lc[axis] = (g - g0) as u32;
                            let bit =
                                ((lc[2] as usize) << 12) | ((lc[1] as usize) << 6) | lc[0] as usize;
                            words[bit >> 5] |= 1u32 << (bit & 31);
                        }
                    }
                    let mut next_hit = i64::MAX / 4;
                    for si in (0..span).rev() {
                        let g = s_lo + si as i64;
                        if strip[si] {
                            next_hit = g;
                        }
                        if g >= g0 && g <= g1 && next_hit - g <= r {
                            let mut lc = [0u32; 3];
                            lc[oa] = la;
                            lc[ob] = lb;
                            lc[axis] = (g - g0) as u32;
                            let bit =
                                ((lc[2] as usize) << 12) | ((lc[1] as usize) << 6) | lc[0] as usize;
                            words[bit >> 5] |= 1u32 << (bit & 31);
                        }
                    }
                }
            }
            Ok(normalize_mask_brick(words, lim))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let any_masked = out_bricks.iter().any(|b| !matches!(b, MaskBrick::AllValid));
    Ok(BrickBackgroundMask {
        dims: mask.dims,
        grid: mask.grid,
        bricks: out_bricks,
        any_masked,
    })
}
