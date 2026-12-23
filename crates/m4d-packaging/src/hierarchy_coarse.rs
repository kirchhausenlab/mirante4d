use crate::error::PackagingError;
use crate::hierarchy::{
    HierarchyBuildParams, build_clamped_core_mask, encode_payload, push_pull_fill_66, void_payload,
};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_PAYLOAD_DIM, BRICK_PAYLOAD_VOXELS, BrickData, BrickKey,
    EncodedBrickPayload, PackageWriter,
};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::Ordering;

pub(crate) fn build_coarse_level(
    writer: &mut PackageWriter,
    params: &HierarchyBuildParams<'_>,
    lod: usize,
) -> Result<(), PackagingError> {
    let HierarchyBuildParams {
        levels,
        t,
        dst_c: c,
        target_type,
        ram_budget_bytes,
        zstd_level,
        cancel,
        ..
    } = *params;
    let prev = &levels[lod - 1];
    let cur = &levels[lod];
    let ratio = [
        (cur.scale_xyz[0] / prev.scale_xyz[0]).max(1),
        (cur.scale_xyz[1] / prev.scale_xyz[1]).max(1),
        (cur.scale_xyz[2] / prev.scale_xyz[2]).max(1),
    ];
    let [pnx, pny, pnz] = prev.dimensions_xyz;
    let [cnx, cny, cnz] = cur.dimensions_xyz;
    let prev_grid = prev.brick_grid_xyz();
    let cur_grid = cur.brick_grid_xyz();
    let prev_lod = (lod - 1) as u32;
    let tile_budget = (ram_budget_bytes / 8).clamp(32 * 1024 * 1024, 256 * 1024 * 1024);
    let brick_bytes = (BRICK_PAYLOAD_VOXELS * target_type.bytes_per_voxel()) as u64;

    for bz in 0..cur_grid[2] {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let cz_lo = (bz * BRICK_CORE_DIM).saturating_sub(1);
        let cz_hi = (bz * BRICK_CORE_DIM + BRICK_CORE_DIM).min(cnz - 1);
        let pbz0 = ((cz_lo * ratio[2]) / BRICK_CORE_DIM).min(prev_grid[2] - 1);
        let pbz1 = (((cz_hi * ratio[2] + ratio[2] - 1).min(pnz - 1)) / BRICK_CORE_DIM)
            .min(prev_grid[2] - 1);
        let child_z_span = u64::from(pbz1 - pbz0 + 1).max(1);
        let max_cached_children = (tile_budget / brick_bytes).max(27);
        let max_xy_children = (max_cached_children / child_z_span).max(9);
        let side_child = (max_xy_children as f64).sqrt().floor() as u32;
        let tile_x = (side_child.saturating_sub(2) / ratio[0]).clamp(1, cur_grid[0].max(1));
        let tile_y = (side_child.saturating_sub(2) / ratio[1]).clamp(1, cur_grid[1].max(1));

        let mut by_start = 0u32;
        while by_start < cur_grid[1] {
            let by_end = (by_start + tile_y).min(cur_grid[1]);
            let ty_lo = (by_start * BRICK_CORE_DIM).saturating_sub(1);
            let ty_hi = (by_end * BRICK_CORE_DIM).min(cny - 1);
            let pby0 = ((ty_lo * ratio[1]) / BRICK_CORE_DIM).min(prev_grid[1] - 1);
            let pby1 = (((ty_hi * ratio[1] + ratio[1] - 1).min(pny - 1)) / BRICK_CORE_DIM)
                .min(prev_grid[1] - 1);

            let mut bx_start = 0u32;
            while bx_start < cur_grid[0] {
                if cancel.load(Ordering::Relaxed) {
                    return Err(PackagingError::Cancelled);
                }
                let bx_end = (bx_start + tile_x).min(cur_grid[0]);
                let tx_lo = (bx_start * BRICK_CORE_DIM).saturating_sub(1);
                let tx_hi = (bx_end * BRICK_CORE_DIM).min(cnx - 1);
                let pbx0 = ((tx_lo * ratio[0]) / BRICK_CORE_DIM).min(prev_grid[0] - 1);
                let pbx1 = (((tx_hi * ratio[0] + ratio[0] - 1).min(pnx - 1)) / BRICK_CORE_DIM)
                    .min(prev_grid[0] - 1);

                let child_coords: Vec<[u32; 3]> = (pbz0..=pbz1)
                    .flat_map(|pbz| {
                        (pby0..=pby1)
                            .flat_map(move |pby| (pbx0..=pbx1).map(move |pbx| [pbx, pby, pbz]))
                    })
                    .collect();
                let loaded_children: Vec<([u32; 3], BrickData)> = child_coords
                    .par_iter()
                    .map(|&coord| -> Result<([u32; 3], BrickData), PackagingError> {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(PackagingError::Cancelled);
                        }
                        let data = writer.read_written_brick(BrickKey {
                            t,
                            c,
                            lod: prev_lod,
                            bx: coord[0],
                            by: coord[1],
                            bz: coord[2],
                        })?;
                        Ok((coord, data))
                    })
                    .collect::<Result<Vec<_>, _>>()?;

                let tile_has_non_void = loaded_children
                    .iter()
                    .any(|(_, d)| !matches!(d, BrickData::Void));
                if !tile_has_non_void {
                    for by in by_start..by_end {
                        for bx in bx_start..bx_end {
                            writer.write_encoded_brick(
                                BrickKey {
                                    t,
                                    c,
                                    lod: lod as u32,
                                    bx,
                                    by,
                                    bz,
                                },
                                &void_payload(),
                            )?;
                        }
                    }
                    bx_start = bx_end;
                    continue;
                }

                let tile_cache: HashMap<[u32; 3], BrickData> =
                    loaded_children.into_iter().collect();

                let coords: Vec<(u32, u32)> = (by_start..by_end)
                    .flat_map(|by| (bx_start..bx_end).map(move |bx| (bx, by)))
                    .collect();

                let encoded: Vec<(BrickKey, EncodedBrickPayload)> = coords
                    .par_iter()
                    .map(|&(bx, by)| -> Result<_, PackagingError> {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(PackagingError::Cancelled);
                        }
                        let key = BrickKey {
                            t,
                            c,
                            lod: lod as u32,
                            bx,
                            by,
                            bz,
                        };
                        let cx_lo = (bx * BRICK_CORE_DIM).saturating_sub(1);
                        let cx_hi = (bx * BRICK_CORE_DIM + BRICK_CORE_DIM).min(cnx - 1);
                        let cy_lo = (by * BRICK_CORE_DIM).saturating_sub(1);
                        let cy_hi = (by * BRICK_CORE_DIM + BRICK_CORE_DIM).min(cny - 1);
                        let bpx0 = ((cx_lo * ratio[0]) / BRICK_CORE_DIM).min(prev_grid[0] - 1);
                        let bpx1 = (((cx_hi * ratio[0] + ratio[0] - 1).min(pnx - 1))
                            / BRICK_CORE_DIM)
                            .min(prev_grid[0] - 1);
                        let bpy0 = ((cy_lo * ratio[1]) / BRICK_CORE_DIM).min(prev_grid[1] - 1);
                        let bpy1 = (((cy_hi * ratio[1] + ratio[1] - 1).min(pny - 1))
                            / BRICK_CORE_DIM)
                            .min(prev_grid[1] - 1);

                        let mut any_non_void_child = false;
                        'scan: for pbz in pbz0..=pbz1 {
                            for pby in bpy0..=bpy1 {
                                for pbx in bpx0..=bpx1 {
                                    let bdata = tile_cache
                                        .get(&[pbx, pby, pbz])
                                        .expect("tile child preloaded");
                                    if !matches!(bdata, BrickData::Void) {
                                        any_non_void_child = true;
                                        break 'scan;
                                    }
                                }
                            }
                        }
                        if !any_non_void_child {
                            return Ok((key, void_payload()));
                        }

                        let mut payload = vec![0u16; BRICK_PAYLOAD_VOXELS];
                        let mut valid_66 = vec![true; BRICK_PAYLOAD_VOXELS];
                        let mut any_invalid_66 = false;

                        for lz in 0..BRICK_PAYLOAD_DIM {
                            let cz = ((bz * BRICK_CORE_DIM) as i64 + i64::from(lz) - 1)
                                .clamp(0, i64::from(cnz - 1))
                                as u32;
                            let pz0 = cz * ratio[2];
                            let pz1 = (pz0 + ratio[2]).min(pnz);
                            for ly in 0..BRICK_PAYLOAD_DIM {
                                let cy = ((by * BRICK_CORE_DIM) as i64 + i64::from(ly) - 1)
                                    .clamp(0, i64::from(cny - 1))
                                    as u32;
                                let py0 = cy * ratio[1];
                                let py1 = (py0 + ratio[1]).min(pny);
                                let dst_row =
                                    ((lz * BRICK_PAYLOAD_DIM + ly) * BRICK_PAYLOAD_DIM) as usize;
                                for lx in 0..BRICK_PAYLOAD_DIM {
                                    let cx = ((bx * BRICK_CORE_DIM) as i64 + i64::from(lx) - 1)
                                        .clamp(0, i64::from(cnx - 1))
                                        as u32;
                                    let px0 = cx * ratio[0];
                                    let px1 = (px0 + ratio[0]).min(pnx);
                                    let mut sum = 0u64;
                                    let mut valid_count = 0u64;
                                    let mut total_count = 0u64;
                                    for pz in pz0..pz1 {
                                        let pbz = (pz / BRICK_CORE_DIM).min(prev_grid[2] - 1);
                                        let pc_z = pz % BRICK_CORE_DIM;
                                        let plz = pc_z as usize + 1;
                                        for py in py0..py1 {
                                            let pby = (py / BRICK_CORE_DIM).min(prev_grid[1] - 1);
                                            let pc_y = py % BRICK_CORE_DIM;
                                            let ply = pc_y as usize + 1;
                                            for px in px0..px1 {
                                                let pbx =
                                                    (px / BRICK_CORE_DIM).min(prev_grid[0] - 1);
                                                let pc_x = px % BRICK_CORE_DIM;
                                                let plx = pc_x as usize + 1;
                                                total_count += 1;
                                                let bdata = tile_cache
                                                    .get(&[pbx, pby, pbz])
                                                    .expect("tile child preloaded");
                                                if !bdata.is_core_voxel_valid(pc_x, pc_y, pc_z) {
                                                    continue;
                                                }
                                                let idx = (plz * 66 + ply) * 66 + plx;
                                                let sample = match bdata {
                                                    BrickData::Void => continue,
                                                    BrickData::Constant(v) => u64::from(*v),
                                                    BrickData::U8 { voxels, .. } => {
                                                        u64::from(voxels[idx])
                                                    }
                                                    BrickData::U16 { voxels, .. } => {
                                                        u64::from(voxels[idx])
                                                    }
                                                };
                                                sum += sample;
                                                valid_count += 1;
                                            }
                                        }
                                    }
                                    if valid_count > 0 && valid_count * 2 >= total_count {
                                        payload[dst_row + lx as usize] =
                                            ((sum + valid_count / 2) / valid_count) as u16;
                                    } else {
                                        payload[dst_row + lx as usize] = 0;
                                        valid_66[dst_row + lx as usize] = false;
                                        any_invalid_66 = true;
                                    }
                                }
                            }
                        }

                        if !any_invalid_66 {
                            let enc = encode_payload(target_type, &payload, None, zstd_level)?;
                            return Ok((key, enc));
                        }
                        let lim_x = cnx.saturating_sub(bx * BRICK_CORE_DIM).min(BRICK_CORE_DIM);
                        let lim_y = cny.saturating_sub(by * BRICK_CORE_DIM).min(BRICK_CORE_DIM);
                        let lim_z = cnz.saturating_sub(bz * BRICK_CORE_DIM).min(BRICK_CORE_DIM);
                        let (core_mask, valid_in_bounds) =
                            build_clamped_core_mask(&valid_66, lim_x, lim_y, lim_z);
                        if valid_in_bounds == 0 {
                            return Ok((key, void_payload()));
                        }
                        push_pull_fill_66(&mut payload, &valid_66);
                        let enc =
                            encode_payload(target_type, &payload, Some(&core_mask), zstd_level)?;
                        Ok((key, enc))
                    })
                    .collect::<Result<Vec<_>, _>>()?;

                for (key, enc) in encoded {
                    writer.write_encoded_brick(key, &enc)?;
                }

                bx_start = bx_end;
            }
            by_start = by_end;
        }
    }

    Ok(())
}
