use crate::background::{BrickBackgroundMask, MaskBrick};
use crate::error::PackagingError;
use m4d_format::{BRICK_CORE_DIM, BRICK_MASK_WORDS};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[inline]
pub(crate) fn brick_in_bounds_lim(coord: u32, dim: u32) -> u32 {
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
pub(crate) fn normalize_mask_brick(
    words: Box<[u32; BRICK_MASK_WORDS]>,
    lim: [u32; 3],
) -> MaskBrick {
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
    let dims_i = [i64::from(nx), i64::from(ny), i64::from(nz)];
    let grid_i = [i64::from(gx), i64::from(gy), i64::from(gz)];
    let r = i64::from(radius).min(dims_i[axis]);
    let brick_r = (r as u32).div_ceil(BRICK_CORE_DIM) as i64;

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
            let db_lo = (-brick_r).max(-bcoord[axis]);
            let db_hi = brick_r.min(grid_i[axis] - 1 - bcoord[axis]);
            for db in db_lo..=db_hi {
                let nb = bcoord[axis] + db;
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
