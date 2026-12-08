use crate::background::{BrickBackgroundMask, MaskBrickKind};
use crate::calibration::ChannelCalibration;
use crate::error::PackagingError;
use crate::source::SourceDataset;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_MASK_WORDS, BRICK_PAYLOAD_DIM, BRICK_PAYLOAD_VOXELS, BrickData, BrickKey,
    EncodedBrickKind, EncodedBrickPayload, IntensityType, LevelInfo, PackageWriter,
    encode_brick_u8, encode_brick_u16, encode_masked_brick_u8, encode_masked_brick_u16,
};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct LevelBuildStats {
    pub histogram: Vec<u64>,
    pub used_mode_b: bool,
}

pub(crate) struct HierarchyBuildParams<'a> {
    pub levels: &'a [LevelInfo],
    pub t: u32,
    pub src_c: u32,
    pub dst_c: u32,
    pub cal: ChannelCalibration,
    pub target_type: IntensityType,
    pub bg_mask: &'a BrickBackgroundMask,
    pub remove_nonfinite: bool,
    pub ram_budget_bytes: u64,
    pub force_mode_b: bool,
    pub zstd_level: i32,
    pub cancel: &'a AtomicBool,
}

pub(crate) fn build_volume_hierarchy(
    source: &SourceDataset,
    writer: &mut PackageWriter,
    params: &HierarchyBuildParams<'_>,
) -> Result<LevelBuildStats, PackagingError> {
    let [nx, ny, _nz] = source.dimensions_xyz();
    let bpp = params.target_type.bytes_per_voxel() as u64;
    let mode_a_slab_bytes = u64::from(nx) * u64::from(ny) * 66 * bpp;
    let use_mode_b = params.force_mode_b
        || mode_a_slab_bytes > (params.ram_budget_bytes / 4).max(32 * 1024 * 1024);

    let histogram = build_l0_bricks(source, writer, params, use_mode_b)?;

    writer.flush_current_shard()?;

    for lod in 1..params.levels.len() {
        if params.cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        build_coarse_level(writer, params, lod)?;
        writer.flush_current_shard()?;
    }

    Ok(LevelBuildStats {
        histogram,
        used_mode_b: use_mode_b,
    })
}

fn push_pull_fill_66(payload: &mut [u16], valid_66: &[bool]) {
    let dim = BRICK_PAYLOAD_DIM as usize;
    let dim2 = dim * dim;
    let mut pass1_vals = payload.to_vec();
    let mut pass1_valid = valid_66.to_vec();

    for z in 0..dim {
        let z0 = z.saturating_sub(1);
        let z1 = (z + 1).min(dim - 1);
        for y in 0..dim {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(dim - 1);
            for x in 0..dim {
                let idx = z * dim2 + y * dim + x;
                if valid_66[idx] {
                    continue;
                }
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(dim - 1);
                let mut sum = 0u64;
                let mut cnt = 0u64;
                for nz in z0..=z1 {
                    let nz_off = nz * dim2;
                    for ny in y0..=y1 {
                        let ny_off = nz_off + ny * dim;
                        for nx in x0..=x1 {
                            let nidx = ny_off + nx;
                            if valid_66[nidx] {
                                sum += u64::from(payload[nidx]);
                                cnt += 1;
                            }
                        }
                    }
                }
                if let Some(avg) = (sum + cnt / 2).checked_div(cnt) {
                    pass1_vals[idx] = avg as u16;
                    pass1_valid[idx] = true;
                }
            }
        }
    }

    for z in 0..dim {
        for y in 0..dim {
            for x in 0..dim {
                let idx = z * dim2 + y * dim + x;
                if pass1_valid[idx] {
                    payload[idx] = pass1_vals[idx];
                    continue;
                }
                let mut sum = 0u64;
                let mut cnt = 0u64;
                if x > 0 && pass1_valid[idx - 1] {
                    sum += u64::from(pass1_vals[idx - 1]);
                    cnt += 1;
                }
                if x + 1 < dim && pass1_valid[idx + 1] {
                    sum += u64::from(pass1_vals[idx + 1]);
                    cnt += 1;
                }
                if y > 0 && pass1_valid[idx - dim] {
                    sum += u64::from(pass1_vals[idx - dim]);
                    cnt += 1;
                }
                if y + 1 < dim && pass1_valid[idx + dim] {
                    sum += u64::from(pass1_vals[idx + dim]);
                    cnt += 1;
                }
                if z > 0 && pass1_valid[idx - dim2] {
                    sum += u64::from(pass1_vals[idx - dim2]);
                    cnt += 1;
                }
                if z + 1 < dim && pass1_valid[idx + dim2] {
                    sum += u64::from(pass1_vals[idx + dim2]);
                    cnt += 1;
                }
                payload[idx] = (sum + cnt / 2).checked_div(cnt).unwrap_or(0) as u16;
            }
        }
    }
}

fn encode_payload(
    target_type: IntensityType,
    payload: &[u16],
    valid_mask: Option<&[u32; BRICK_MASK_WORDS]>,
    zstd_level: i32,
) -> Result<EncodedBrickPayload, PackagingError> {
    let enc = match (target_type, valid_mask) {
        (IntensityType::U8, None) => {
            let p8: Vec<u8> = payload.iter().map(|&v| v as u8).collect();
            encode_brick_u8(&p8, zstd_level)?
        }
        (IntensityType::U16, None) => encode_brick_u16(payload, zstd_level)?,
        (IntensityType::U8, Some(mask)) => {
            let p8: Vec<u8> = payload.iter().map(|&v| v as u8).collect();
            encode_masked_brick_u8(&p8, mask, zstd_level)?
        }
        (IntensityType::U16, Some(mask)) => encode_masked_brick_u16(payload, mask, zstd_level)?,
    };
    Ok(enc)
}

fn build_clamped_core_mask(
    valid_66: &[bool],
    lim_x: u32,
    lim_y: u32,
    lim_z: u32,
) -> ([u32; BRICK_MASK_WORDS], usize) {
    let mut mask = [0u32; BRICK_MASK_WORDS];
    let mut valid_in_bounds = 0usize;
    let pdim = BRICK_PAYLOAD_DIM as usize;
    let pdim2 = pdim * pdim;
    for lz in 0..BRICK_CORE_DIM {
        let clz = lz.min(lim_z.saturating_sub(1)) as usize + 1;
        let in_z = lz < lim_z;
        for ly in 0..BRICK_CORE_DIM {
            let cly = ly.min(lim_y.saturating_sub(1)) as usize + 1;
            let in_y = in_z && ly < lim_y;
            let row_bit_base = ((lz as usize) << 12) | ((ly as usize) << 6);
            let src_row = clz * pdim2 + cly * pdim;
            for lx in 0..BRICK_CORE_DIM {
                let clx = lx.min(lim_x.saturating_sub(1)) as usize + 1;
                if valid_66[src_row + clx] {
                    let bit = row_bit_base | (lx as usize);
                    mask[bit >> 5] |= 1u32 << (bit & 31);
                    if in_y && lx < lim_x {
                        valid_in_bounds += 1;
                    }
                }
            }
        }
    }
    (mask, valid_in_bounds)
}

fn void_payload() -> EncodedBrickPayload {
    EncodedBrickPayload {
        kind: EncodedBrickKind::Void,
        bytes: None,
        min_val: 0,
        max_val: 0,
    }
}

fn build_l0_bricks(
    source: &SourceDataset,
    writer: &mut PackageWriter,
    params: &HierarchyBuildParams<'_>,
    use_mode_b: bool,
) -> Result<Vec<u64>, PackagingError> {
    let HierarchyBuildParams {
        t,
        src_c,
        dst_c,
        cal,
        target_type,
        bg_mask,
        remove_nonfinite,
        zstd_level,
        cancel,
        ..
    } = *params;
    let [nx, ny, nz] = source.dimensions_xyz();
    let gx = nx.div_ceil(BRICK_CORE_DIM);
    let gy = ny.div_ceil(BRICK_CORE_DIM);
    let gz = nz.div_ceil(BRICK_CORE_DIM);
    let hist_len = match target_type {
        IntensityType::U8 => 256,
        IntensityType::U16 => 65536,
    };
    let mut histogram = vec![0u64; hist_len];

    let y_band_bricks = if use_mode_b { 1u32 } else { gy.max(1) };
    let track_validity = !bg_mask.is_empty() || remove_nonfinite;

    for bz in 0..gz {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let z_core_start = bz * BRICK_CORE_DIM;
        let z_core_end = ((bz + 1) * BRICK_CORE_DIM).min(nz);
        let z_read_start = z_core_start.saturating_sub(1);
        let z_read_end = (z_core_end + 1).min(nz);
        let z_count = (z_read_end - z_read_start) as usize;

        let mut by_start = 0u32;
        while by_start < gy {
            let by_end = (by_start + y_band_bricks).min(gy);
            let y_core_start = by_start * BRICK_CORE_DIM;
            let y_core_end = (by_end * BRICK_CORE_DIM).min(ny);
            let y_read_start = y_core_start.saturating_sub(1);
            let y_read_end = (y_core_end + 1).min(ny);
            let band_h = (y_read_end - y_read_start) as usize;

            if bg_mask.slab_all_masked(y_read_start, y_read_end, z_read_start, z_read_end) {
                for by in by_start..by_end {
                    for bx in 0..gx {
                        writer.write_encoded_brick(
                            BrickKey {
                                t,
                                c: dst_c,
                                lod: 0,
                                bx,
                                by,
                                bz,
                            },
                            &void_payload(),
                        )?;
                    }
                }
                by_start = by_end;
                continue;
            }

            struct QuantizedPlane {
                voxels: Vec<u16>,
                valid: Option<Vec<bool>>,
                any_invalid: bool,
            }

            let planes_q: Vec<QuantizedPlane> = (0..z_count)
                .into_par_iter()
                .map(|zi| -> Result<QuantizedPlane, PackagingError> {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(PackagingError::Cancelled);
                    }
                    let gz_i = z_read_start + zi as u32;
                    let band = source.read_band_f32(t, src_c, gz_i, y_read_start, y_read_end)?;
                    let mut q = Vec::with_capacity(band.len());
                    let mut valid_buf = track_validity.then(|| Vec::with_capacity(band.len()));
                    let mut any_invalid = false;
                    let bg_active = !bg_mask.is_empty();
                    for ly in 0..band_h {
                        let gy_i = y_read_start + ly as u32;
                        let row = &band[ly * (nx as usize)..(ly + 1) * (nx as usize)];
                        for (gx_i, &v) in row.iter().enumerate() {
                            let is_masked = (bg_active
                                && bg_mask.is_masked(gx_i as u32, gy_i, gz_i))
                                || (remove_nonfinite && !v.is_finite());
                            if let Some(ref mut vb) = valid_buf {
                                vb.push(!is_masked);
                            }
                            if is_masked {
                                any_invalid = true;
                                q.push(0);
                            } else {
                                let val = match target_type {
                                    IntensityType::U8 => u16::from(cal.quantize_u8(v)),
                                    IntensityType::U16 => cal.quantize_u16(v),
                                };
                                q.push(val);
                            }
                        }
                    }
                    Ok(QuantizedPlane {
                        voxels: q,
                        valid: valid_buf,
                        any_invalid,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;

            let band_has_any_invalid = planes_q.iter().any(|p| p.any_invalid);

            for gz_i in z_core_start..z_core_end {
                let pq = &planes_q[(gz_i - z_read_start) as usize];
                let plane = &pq.voxels;
                let vbuf = &pq.valid;
                for gy_i in y_core_start..y_core_end {
                    let ly = (gy_i - y_read_start) as usize;
                    let start = ly * (nx as usize);
                    let end = start + (nx as usize);
                    let row = &plane[start..end];
                    if let Some(vb) = vbuf {
                        let vrow = &vb[start..end];
                        for (&v, &ok) in row.iter().zip(vrow.iter()) {
                            if ok {
                                histogram[usize::from(v)] += 1;
                            }
                        }
                    } else {
                        for &v in row {
                            histogram[usize::from(v)] += 1;
                        }
                    }
                }
            }

            let coords: Vec<(u32, u32)> = (by_start..by_end)
                .flat_map(|by| (0..gx).map(move |bx| (bx, by)))
                .collect();

            let encoded_bricks: Vec<(BrickKey, EncodedBrickPayload)> = coords
                .par_iter()
                .map(|&(bx, by)| -> Result<_, PackagingError> {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(PackagingError::Cancelled);
                    }
                    let key = BrickKey {
                        t,
                        c: dst_c,
                        lod: 0,
                        bx,
                        by,
                        bz,
                    };
                    if bg_mask.brick_state(bx, by, bz) == MaskBrickKind::AllMasked {
                        return Ok((key, void_payload()));
                    }
                    let need_mask_path = band_has_any_invalid
                        && (remove_nonfinite || bg_mask.brick_has_masked_halo_26(bx, by, bz));

                    let mut payload = vec![0u16; BRICK_PAYLOAD_VOXELS];
                    if !need_mask_path {
                        for lz in 0..BRICK_PAYLOAD_DIM {
                            let gz_i = ((bz * BRICK_CORE_DIM) as i64 + i64::from(lz) - 1)
                                .clamp(0, i64::from(nz - 1))
                                as u32;
                            let plane = &planes_q[(gz_i - z_read_start) as usize].voxels;
                            for ly in 0..BRICK_PAYLOAD_DIM {
                                let gy_i = ((by * BRICK_CORE_DIM) as i64 + i64::from(ly) - 1)
                                    .clamp(0, i64::from(ny - 1))
                                    as u32;
                                let row = &plane[(gy_i - y_read_start) as usize * (nx as usize)..];
                                let dst_row =
                                    ((lz * BRICK_PAYLOAD_DIM + ly) * BRICK_PAYLOAD_DIM) as usize;
                                for lx in 0..BRICK_PAYLOAD_DIM {
                                    let gx_i = ((bx * BRICK_CORE_DIM) as i64 + i64::from(lx) - 1)
                                        .clamp(0, i64::from(nx - 1))
                                        as usize;
                                    payload[dst_row + lx as usize] = row[gx_i];
                                }
                            }
                        }
                        let enc = encode_payload(target_type, &payload, None, zstd_level)?;
                        return Ok((key, enc));
                    }

                    let mut valid_66 = vec![true; BRICK_PAYLOAD_VOXELS];
                    let mut any_invalid_66 = false;
                    for lz in 0..BRICK_PAYLOAD_DIM {
                        let gz_i = ((bz * BRICK_CORE_DIM) as i64 + i64::from(lz) - 1)
                            .clamp(0, i64::from(nz - 1)) as u32;
                        let pq = &planes_q[(gz_i - z_read_start) as usize];
                        let plane = &pq.voxels;
                        let vbuf = &pq.valid;
                        for ly in 0..BRICK_PAYLOAD_DIM {
                            let gy_i = ((by * BRICK_CORE_DIM) as i64 + i64::from(ly) - 1)
                                .clamp(0, i64::from(ny - 1))
                                as u32;
                            let row_off = (gy_i - y_read_start) as usize * (nx as usize);
                            let dst_row =
                                ((lz * BRICK_PAYLOAD_DIM + ly) * BRICK_PAYLOAD_DIM) as usize;
                            for lx in 0..BRICK_PAYLOAD_DIM {
                                let gx_i = ((bx * BRICK_CORE_DIM) as i64 + i64::from(lx) - 1)
                                    .clamp(0, i64::from(nx - 1))
                                    as usize;
                                payload[dst_row + lx as usize] = plane[row_off + gx_i];
                                let ok = vbuf.as_ref().is_none_or(|vb| vb[row_off + gx_i]);
                                valid_66[dst_row + lx as usize] = ok;
                                if !ok {
                                    any_invalid_66 = true;
                                }
                            }
                        }
                    }

                    let lim_x = nx.saturating_sub(bx * BRICK_CORE_DIM).min(BRICK_CORE_DIM);
                    let lim_y = ny.saturating_sub(by * BRICK_CORE_DIM).min(BRICK_CORE_DIM);
                    let lim_z = nz.saturating_sub(bz * BRICK_CORE_DIM).min(BRICK_CORE_DIM);
                    let (core_mask, valid_in_bounds) =
                        build_clamped_core_mask(&valid_66, lim_x, lim_y, lim_z);
                    if valid_in_bounds == 0 {
                        return Ok((key, void_payload()));
                    }
                    if any_invalid_66 {
                        push_pull_fill_66(&mut payload, &valid_66);
                    }
                    let enc = encode_payload(target_type, &payload, Some(&core_mask), zstd_level)?;
                    Ok((key, enc))
                })
                .collect::<Result<Vec<_>, _>>()?;

            for (key, enc) in encoded_bricks {
                writer.write_encoded_brick(key, &enc)?;
            }

            by_start = by_end;
        }
    }

    Ok(histogram)
}

fn build_coarse_level(
    writer: &mut PackageWriter,
    params: &HierarchyBuildParams<'_>,
    lod: usize,
) -> Result<(), PackagingError> {
    let HierarchyBuildParams {
        levels,
        t,
        dst_c: c,
        target_type,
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

    let coords: Vec<(u32, u32, u32)> = (0..cur_grid[2])
        .flat_map(|bz| {
            (0..cur_grid[1]).flat_map(move |by| (0..cur_grid[0]).map(move |bx| (bx, by, bz)))
        })
        .collect();

    let encoded: Vec<(BrickKey, EncodedBrickPayload)> = coords
        .par_iter()
        .map(|&(bx, by, bz)| -> Result<_, PackagingError> {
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
            let mut local_cache: HashMap<[u32; 3], BrickData> = HashMap::new();
            let cx_lo = (bx * BRICK_CORE_DIM).saturating_sub(1);
            let cx_hi = (bx * BRICK_CORE_DIM + BRICK_CORE_DIM).min(cnx - 1);
            let cy_lo = (by * BRICK_CORE_DIM).saturating_sub(1);
            let cy_hi = (by * BRICK_CORE_DIM + BRICK_CORE_DIM).min(cny - 1);
            let cz_lo = (bz * BRICK_CORE_DIM).saturating_sub(1);
            let cz_hi = (bz * BRICK_CORE_DIM + BRICK_CORE_DIM).min(cnz - 1);
            let pbx0 = ((cx_lo * ratio[0]) / BRICK_CORE_DIM).min(prev_grid[0] - 1);
            let pbx1 = (((cx_hi * ratio[0] + ratio[0] - 1).min(pnx - 1)) / BRICK_CORE_DIM)
                .min(prev_grid[0] - 1);
            let pby0 = ((cy_lo * ratio[1]) / BRICK_CORE_DIM).min(prev_grid[1] - 1);
            let pby1 = (((cy_hi * ratio[1] + ratio[1] - 1).min(pny - 1)) / BRICK_CORE_DIM)
                .min(prev_grid[1] - 1);
            let pbz0 = ((cz_lo * ratio[2]) / BRICK_CORE_DIM).min(prev_grid[2] - 1);
            let pbz1 = (((cz_hi * ratio[2] + ratio[2] - 1).min(pnz - 1)) / BRICK_CORE_DIM)
                .min(prev_grid[2] - 1);
            let mut any_non_void_child = false;
            for pbz in pbz0..=pbz1 {
                for pby in pby0..=pby1 {
                    for pbx in pbx0..=pbx1 {
                        let data = writer.read_written_brick(BrickKey {
                            t,
                            c,
                            lod: prev_lod,
                            bx: pbx,
                            by: pby,
                            bz: pbz,
                        })?;
                        if !matches!(data, BrickData::Void) {
                            any_non_void_child = true;
                        }
                        local_cache.insert([pbx, pby, pbz], data);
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
                    .clamp(0, i64::from(cnz - 1)) as u32;
                let pz0 = cz * ratio[2];
                let pz1 = (pz0 + ratio[2]).min(pnz);
                for ly in 0..BRICK_PAYLOAD_DIM {
                    let cy = ((by * BRICK_CORE_DIM) as i64 + i64::from(ly) - 1)
                        .clamp(0, i64::from(cny - 1)) as u32;
                    let py0 = cy * ratio[1];
                    let py1 = (py0 + ratio[1]).min(pny);
                    let dst_row = ((lz * BRICK_PAYLOAD_DIM + ly) * BRICK_PAYLOAD_DIM) as usize;
                    for lx in 0..BRICK_PAYLOAD_DIM {
                        let cx = ((bx * BRICK_CORE_DIM) as i64 + i64::from(lx) - 1)
                            .clamp(0, i64::from(cnx - 1)) as u32;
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
                                    let pbx = (px / BRICK_CORE_DIM).min(prev_grid[0] - 1);
                                    let pc_x = px % BRICK_CORE_DIM;
                                    let plx = pc_x as usize + 1;
                                    total_count += 1;
                                    let bdata = match local_cache.entry([pbx, pby, pbz]) {
                                        std::collections::hash_map::Entry::Occupied(o) => {
                                            o.into_mut()
                                        }
                                        std::collections::hash_map::Entry::Vacant(v) => {
                                            let data = writer.read_written_brick(BrickKey {
                                                t,
                                                c,
                                                lod: prev_lod,
                                                bx: pbx,
                                                by: pby,
                                                bz: pbz,
                                            })?;
                                            v.insert(data)
                                        }
                                    };
                                    if !bdata.is_core_voxel_valid(pc_x, pc_y, pc_z) {
                                        continue;
                                    }
                                    let idx = (plz * 66 + ply) * 66 + plx;
                                    let sample = match bdata {
                                        BrickData::Void => continue,
                                        BrickData::Constant(v) => u64::from(*v),
                                        BrickData::U8 { voxels, .. } => u64::from(voxels[idx]),
                                        BrickData::U16 { voxels, .. } => u64::from(voxels[idx]),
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
            let enc = encode_payload(target_type, &payload, Some(&core_mask), zstd_level)?;
            Ok((key, enc))
        })
        .collect::<Result<Vec<_>, _>>()?;

    for (key, enc) in encoded {
        writer.write_encoded_brick(key, &enc)?;
    }

    Ok(())
}
