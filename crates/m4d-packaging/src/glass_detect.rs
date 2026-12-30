use crate::background::{BackgroundMaskConfig, resolve_background_seeds};
use crate::background_flood::matches_target_value;
use crate::error::PackagingError;
use crate::glass_detect_line::aggregate_plane_slices;
use crate::source::SourceDataset;
use m4d_format::{GlassReference, ReferenceAxis};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_Z_SAMPLES: u32 = 48;
const MAX_IN_PLANE_SAMPLES: u32 = 256;
const FLAG_ELIGIBLE: u8 = 1;
const FLAG_FORCE_NONFINITE: u8 = 2;

pub(crate) struct SampledSlice {
    pub(crate) u_vox: Vec<u32>,
    pub(crate) v_vox: Vec<u32>,
    pub(crate) dim_u: u32,
    pub(crate) dim_v: u32,
    pub(crate) su: f64,
    pub(crate) sv: f64,
    flags: Vec<u8>,
    seed_cells: Vec<(usize, usize)>,
    flooded: Vec<bool>,
}

impl SampledSlice {
    fn new(u_vox: Vec<u32>, v_vox: Vec<u32>, dim_u: u32, dim_v: u32, su: f64, sv: f64) -> Self {
        let len = u_vox.len() * v_vox.len();
        Self {
            u_vox,
            v_vox,
            dim_u,
            dim_v,
            su,
            sv,
            flags: vec![0u8; len],
            seed_cells: Vec::new(),
            flooded: vec![false; len],
        }
    }

    fn flood_from_seeds(&mut self) -> bool {
        let nu = self.u_vox.len();
        let nv = self.v_vox.len();
        let mut queue = VecDeque::new();
        for &(ui, vi) in &self.seed_cells {
            let idx = vi * nu + ui;
            if (self.flags[idx] & FLAG_ELIGIBLE) != 0 && !self.flooded[idx] {
                self.flooded[idx] = true;
                queue.push_back((ui, vi));
            }
        }
        run_bfs_2d(&self.flags, &mut self.flooded, nu, nv, &mut queue)
    }

    fn flood_from_borders_and_seeds(&mut self) {
        let nu = self.u_vox.len();
        let nv = self.v_vox.len();
        if nu == 0 || nv == 0 {
            return;
        }
        let mut queue = VecDeque::new();
        for ui in 0..nu {
            for vi in [0, nv - 1] {
                let idx = vi * nu + ui;
                if (self.flags[idx] & FLAG_ELIGIBLE) != 0 && !self.flooded[idx] {
                    self.flooded[idx] = true;
                    queue.push_back((ui, vi));
                }
            }
        }
        for vi in 1..nv.saturating_sub(1) {
            for ui in [0, nu - 1] {
                let idx = vi * nu + ui;
                if (self.flags[idx] & FLAG_ELIGIBLE) != 0 && !self.flooded[idx] {
                    self.flooded[idx] = true;
                    queue.push_back((ui, vi));
                }
            }
        }
        for &(ui, vi) in &self.seed_cells {
            let idx = vi * nu + ui;
            if (self.flags[idx] & FLAG_ELIGIBLE) != 0 && !self.flooded[idx] {
                self.flooded[idx] = true;
                queue.push_back((ui, vi));
            }
        }
        run_bfs_2d(&self.flags, &mut self.flooded, nu, nv, &mut queue);
    }

    pub(crate) fn valid_mask(&self) -> Vec<bool> {
        self.flags
            .iter()
            .zip(&self.flooded)
            .map(|(&f, &fl)| !fl && (f & FLAG_FORCE_NONFINITE) == 0)
            .collect()
    }
}

fn run_bfs_2d(
    flags: &[u8],
    flooded: &mut [bool],
    nu: usize,
    nv: usize,
    queue: &mut VecDeque<(usize, usize)>,
) -> bool {
    let mut hit_border = false;
    while let Some((ui, vi)) = queue.pop_front() {
        if ui == 0 || ui + 1 == nu || vi == 0 || vi + 1 == nv {
            hit_border = true;
        }
        let neighbors = [
            (ui.wrapping_sub(1), vi, ui > 0),
            (ui + 1, vi, ui + 1 < nu),
            (ui, vi.wrapping_sub(1), vi > 0),
            (ui, vi + 1, vi + 1 < nv),
        ];
        for (nui, nvi, ok) in neighbors {
            if !ok {
                continue;
            }
            let nidx = nvi * nu + nui;
            if (flags[nidx] & FLAG_ELIGIBLE) != 0 && !flooded[nidx] {
                flooded[nidx] = true;
                queue.push_back((nui, nvi));
            }
        }
    }
    hit_border
}

fn sample_axis_coords(dim: u32, max_samples: u32) -> Vec<u32> {
    if dim == 0 {
        return Vec::new();
    }
    if dim <= max_samples {
        return (0..dim).collect();
    }
    let n = max_samples.max(2);
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        let v = ((u64::from(i) * u64::from(dim - 1)) / u64::from(n - 1)) as u32;
        out.push(v);
    }
    out.dedup();
    out
}

fn interior_slice_coords(dim: u32) -> Vec<u32> {
    if dim == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(5);
    for i in 0..5u64 {
        let v = (((i + 1) * u64::from(dim)) / 6).min(u64::from(dim - 1)) as u32;
        out.push(v);
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn insert_sorted_unique(coords: &mut Vec<u32>, value: u32) {
    if let Err(pos) = coords.binary_search(&value) {
        coords.insert(pos, value);
    }
}

pub fn detect_glass_reference(
    source: &SourceDataset,
    c: u32,
    bg_cfg: &BackgroundMaskConfig,
    voxel_spacing_micrometers: Option<[f64; 3]>,
    cancel: &AtomicBool,
) -> Result<Option<GlassReference>, PackagingError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(PackagingError::Cancelled);
    }
    let spacing = voxel_spacing_micrometers.unwrap_or([1.0, 1.0, 1.0]);
    if spacing.iter().any(|&s| !s.is_finite() || s <= 0.0) {
        return Err(PackagingError::InvalidConfig(
            "voxel spacing must be finite and positive".into(),
        ));
    }
    if source.timepoint_count() == 0 {
        return Err(PackagingError::InvalidConfig(
            "source has zero timepoints".into(),
        ));
    }
    if c >= source.channel_count() {
        return Err(PackagingError::InvalidConfig(format!(
            "channel {c} out of range ({})",
            source.channel_count()
        )));
    }
    let [nx, ny, nz] = source.dimensions_xyz();
    if !bg_cfg.is_active() || nx == 0 || ny == 0 || nz == 0 {
        return Ok(None);
    }
    let can_xz = nx >= 8 && nz >= 8;
    let can_yz = ny >= 8 && nz >= 8;
    let can_xy = nx >= 8 && ny >= 8;
    if !can_xz && !can_yz && !can_xy {
        return Ok(None);
    }

    let mut finite_targets: Vec<f64> = bg_cfg
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let resolved_seeds = if !bg_cfg.seeds.is_empty() {
        resolve_background_seeds(source, 0, c, &bg_cfg.seeds)?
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
    let flood_matches_nonfinite = bg_cfg.remove_nonfinite || seed_has_nonfinite;
    if finite_targets.is_empty() && !flood_matches_nonfinite {
        return Ok(None);
    }
    let force_mask_nonfinite = bg_cfg.remove_nonfinite;
    let seed_from_border = bg_cfg.values.iter().any(|v| v.is_finite());

    let mut sampled_zs = sample_axis_coords(nz, MAX_Z_SAMPLES);
    let mut xz_xs = sample_axis_coords(nx, MAX_IN_PLANE_SAMPLES);
    let mut yz_ys = sample_axis_coords(ny, MAX_IN_PLANE_SAMPLES);
    let mut xz_ys = if can_xz {
        interior_slice_coords(ny)
    } else {
        Vec::new()
    };
    let mut yz_xs = if can_yz {
        interior_slice_coords(nx)
    } else {
        Vec::new()
    };

    if !seed_from_border {
        for &[sx, sy, sz] in &bg_cfg.seeds {
            insert_sorted_unique(&mut sampled_zs, sz);
            insert_sorted_unique(&mut xz_xs, sx);
            insert_sorted_unique(&mut yz_ys, sy);
            if can_xz {
                insert_sorted_unique(&mut xz_ys, sy);
            }
            if can_yz {
                insert_sorted_unique(&mut yz_xs, sx);
            }
        }
    }

    let mut xy_z_indices: Vec<usize> = if can_xy {
        interior_slice_coords(sampled_zs.len() as u32)
            .into_iter()
            .map(|i| i as usize)
            .collect()
    } else {
        Vec::new()
    };
    if can_xy && !seed_from_border {
        for &[_, _, sz] in &bg_cfg.seeds {
            if let Ok(zi) = sampled_zs.binary_search(&sz)
                && let Err(pos) = xy_z_indices.binary_search(&zi)
            {
                xy_z_indices.insert(pos, zi);
            }
        }
    }

    let mut xz_slices: Vec<SampledSlice> = xz_ys
        .iter()
        .map(|_| {
            SampledSlice::new(
                xz_xs.clone(),
                sampled_zs.clone(),
                nx,
                nz,
                spacing[0],
                spacing[2],
            )
        })
        .collect();
    let mut yz_slices: Vec<SampledSlice> = yz_xs
        .iter()
        .map(|_| {
            SampledSlice::new(
                yz_ys.clone(),
                sampled_zs.clone(),
                ny,
                nz,
                spacing[1],
                spacing[2],
            )
        })
        .collect();
    let mut xy_slices: Vec<SampledSlice> = xy_z_indices
        .iter()
        .map(|_| SampledSlice::new(xz_xs.clone(), yz_ys.clone(), nx, ny, spacing[0], spacing[1]))
        .collect();

    for &[sx, sy, sz] in &bg_cfg.seeds {
        if let (Ok(si), Ok(ui), Ok(vi)) = (
            xz_ys.binary_search(&sy),
            xz_xs.binary_search(&sx),
            sampled_zs.binary_search(&sz),
        ) {
            xz_slices[si].seed_cells.push((ui, vi));
        }
        if let (Ok(si), Ok(ui), Ok(vi)) = (
            yz_xs.binary_search(&sx),
            yz_ys.binary_search(&sy),
            sampled_zs.binary_search(&sz),
        ) {
            yz_slices[si].seed_cells.push((ui, vi));
        }
        if let Ok(zi) = sampled_zs.binary_search(&sz)
            && let (Ok(si), Ok(ui), Ok(vi)) = (
                xy_z_indices.binary_search(&zi),
                xz_xs.binary_search(&sx),
                yz_ys.binary_search(&sy),
            )
        {
            xy_slices[si].seed_cells.push((ui, vi));
        }
    }

    let pixel_flag = |v: f32| -> u8 {
        let mut f = 0u8;
        if !v.is_finite() {
            if flood_matches_nonfinite {
                f |= FLAG_ELIGIBLE;
            }
            if force_mask_nonfinite {
                f |= FLAG_FORCE_NONFINITE;
            }
        } else {
            let fv = f64::from(v);
            if finite_targets
                .iter()
                .any(|&tv| matches_target_value(fv, tv))
            {
                f |= FLAG_ELIGIBLE;
            }
        }
        f
    };

    let plane_bytes = u64::from(nx)
        .saturating_mul(u64::from(ny))
        .saturating_mul(4)
        .max(1);
    let batch_z = ((64 * 1024 * 1024u64) / plane_bytes).clamp(1, 8) as usize;
    let nx_usize = nx as usize;
    let xz_nu = xz_xs.len();
    let yz_nu = yz_ys.len();

    struct ExtractedPlane {
        zi: usize,
        xz_rows: Vec<Vec<u8>>,
        yz_cols: Vec<Vec<u8>>,
        xy_grid: Option<(usize, Vec<u8>)>,
    }

    for (chunk_idx, z_chunk) in sampled_zs.chunks(batch_z).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let base_zi = chunk_idx * batch_z;
        let extracted: Vec<ExtractedPlane> = z_chunk
            .par_iter()
            .enumerate()
            .map(|(off, &z)| -> Result<ExtractedPlane, PackagingError> {
                if cancel.load(Ordering::Relaxed) {
                    return Err(PackagingError::Cancelled);
                }
                let zi = base_zi + off;
                let plane = source.read_plane_f32(0, c, z)?;
                let mut xz_rows = Vec::with_capacity(xz_ys.len());
                for &y in &xz_ys {
                    let row_off = (y as usize) * nx_usize;
                    let mut row_flags = Vec::with_capacity(xz_nu);
                    for &x in &xz_xs {
                        row_flags.push(pixel_flag(plane[row_off + x as usize]));
                    }
                    xz_rows.push(row_flags);
                }
                let mut yz_cols = Vec::with_capacity(yz_xs.len());
                for &x in &yz_xs {
                    let x_u = x as usize;
                    let mut col_flags = Vec::with_capacity(yz_nu);
                    for &y in &yz_ys {
                        col_flags.push(pixel_flag(plane[(y as usize) * nx_usize + x_u]));
                    }
                    yz_cols.push(col_flags);
                }
                let xy_grid = xy_z_indices.binary_search(&zi).ok().map(|si| {
                    let mut grid = Vec::with_capacity(xz_nu * yz_nu);
                    for &y in &yz_ys {
                        let row_off = (y as usize) * nx_usize;
                        for &x in &xz_xs {
                            grid.push(pixel_flag(plane[row_off + x as usize]));
                        }
                    }
                    (si, grid)
                });
                Ok(ExtractedPlane {
                    zi,
                    xz_rows,
                    yz_cols,
                    xy_grid,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        for ExtractedPlane {
            zi,
            xz_rows,
            yz_cols,
            xy_grid,
        } in extracted
        {
            for (si, row_flags) in xz_rows.into_iter().enumerate() {
                let dst_off = zi * xz_nu;
                xz_slices[si].flags[dst_off..dst_off + xz_nu].copy_from_slice(&row_flags);
            }
            for (si, col_flags) in yz_cols.into_iter().enumerate() {
                let dst_off = zi * yz_nu;
                yz_slices[si].flags[dst_off..dst_off + yz_nu].copy_from_slice(&col_flags);
            }
            if let Some((si, grid)) = xy_grid {
                xy_slices[si].flags = grid;
            }
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(PackagingError::Cancelled);
    }

    if seed_from_border {
        for s in xz_slices
            .iter_mut()
            .chain(yz_slices.iter_mut())
            .chain(xy_slices.iter_mut())
        {
            s.flood_from_borders_and_seeds();
        }
    } else {
        let mut any_seed_reached_border = false;
        for s in xz_slices
            .iter_mut()
            .chain(yz_slices.iter_mut())
            .chain(xy_slices.iter_mut())
        {
            if !s.seed_cells.is_empty() && s.flood_from_seeds() {
                any_seed_reached_border = true;
            }
        }
        if any_seed_reached_border {
            for s in xz_slices
                .iter_mut()
                .chain(yz_slices.iter_mut())
                .chain(xy_slices.iter_mut())
            {
                s.flood_from_borders_and_seeds();
            }
        }
    }

    let mut best: Option<(ReferenceAxis, f64, f64)> = None;
    let candidates = [
        (
            ReferenceAxis::Y,
            aggregate_plane_slices(&xz_slices).map(|(phi, sc)| (-phi, sc)),
        ),
        (ReferenceAxis::X, aggregate_plane_slices(&yz_slices)),
        (ReferenceAxis::Z, aggregate_plane_slices(&xy_slices)),
    ];
    for (axis, res) in candidates {
        if let Some((angle_deg, score)) = res
            && best.is_none_or(|(_, _, b_score)| score > b_score)
        {
            best = Some((axis, angle_deg, score));
        }
    }
    Ok(best.map(|(axis, angle_deg, _)| {
        let rounded = (angle_deg * 100.0).round() / 100.0;
        GlassReference {
            axis,
            angle_deg: rounded,
            flip_z: false,
        }
        .normalized()
    }))
}
