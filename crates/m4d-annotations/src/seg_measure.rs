use crate::error::AnnotationError;
use crate::label_io::decode_label_chunk;
use crate::labels::LABEL_CHUNK_DIM;
use crate::roi_measure::is_mask_valid;
use crate::roi_stats::{DiscreteAccumulator, IntensityStats, sphericity};
use crate::sqlite_util::open_sqlite_readonly;
use m4d_format::{BRICK_HALO, BRICK_PAYLOAD_DIM, BrickData, BrickKey, PackageReader};
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const PAYLOAD_DIM: usize = BRICK_PAYLOAD_DIM as usize;
const HALO: usize = BRICK_HALO as usize;
const SLAB_LEN: usize = 64 * 64;

#[derive(Debug, Clone)]
pub struct SegLabelMeasurement {
    pub label_id: u16,
    pub channel: u32,
    pub t: u32,
    pub label_voxel_count: u64,
    pub volume: f64,
    pub surface_area: f64,
    pub sphericity: f64,
    pub intensity: IntensityStats,
    pub int_den: f64,
    pub raw_int_den: f64,
}

#[allow(clippy::too_many_arguments)]
pub fn measure_seg_labels_readonly(
    seg_db_path: &Path,
    seg_channel_id: u32,
    target_labels: Option<&HashSet<u16>>,
    reader: &PackageReader,
    intensity_channels: &[u32],
    timepoints: &[u32],
    spacing_um: [f64; 3],
    unit_scale: f64,
    cancel: &AtomicBool,
) -> Result<Vec<SegLabelMeasurement>, AnnotationError> {
    if intensity_channels.is_empty() || timepoints.is_empty() {
        return Ok(Vec::new());
    }
    let conn = open_sqlite_readonly(seg_db_path)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    let tx = conn.unchecked_transaction()?;

    let manifest = reader.manifest();
    let dims = manifest.dimensions_xyz;
    let intensity_type = manifest.intensity_type;
    let dx = spacing_um[0] * unit_scale;
    let dy = spacing_um[1] * unit_scale;
    let dz = spacing_um[2] * unit_scale;
    let face_x = dy * dz;
    let face_y = dx * dz;
    let face_z = dx * dy;
    let full_voxel_sa = 2.0 * (face_x + face_y + face_z);
    let voxel_vol = dx * dy * dz;

    let mut out = Vec::new();
    let mut stmt = tx.prepare(
        "SELECT bx, by, bz, data FROM chunks
         WHERE channel_id = ?1 AND t = ?2 AND lod = 0
         ORDER BY bz, by, bx",
    )?;

    for &t in timepoints {
        if cancel.load(Ordering::Acquire) {
            return Err(AnnotationError::InvalidInput("measurement canceled".into()));
        }
        let mut geom_counts: HashMap<u16, u64> = HashMap::new();
        let mut geom_sa: HashMap<u16, f64> = HashMap::new();
        let mut accs: HashMap<(u16, u32), DiscreteAccumulator> = HashMap::new();

        let mut cur_bz: Option<u32> = None;
        let mut cur_by: Option<u32> = None;
        let mut prev_z_plane: HashMap<(u32, u32), Box<[u16; SLAB_LEN]>> = HashMap::new();
        let mut cur_z_plane: HashMap<(u32, u32), Box<[u16; SLAB_LEN]>> = HashMap::new();
        let mut prev_y_row: HashMap<u32, Box<[u16; SLAB_LEN]>> = HashMap::new();
        let mut cur_y_row: HashMap<u32, Box<[u16; SLAB_LEN]>> = HashMap::new();
        let mut prev_x: Option<(u32, u32, u32, Box<[u16; SLAB_LEN]>)> = None;

        let mut rows = stmt.query(params![seg_channel_id, t])?;
        while let Some(row) = rows.next()? {
            if cancel.load(Ordering::Acquire) {
                return Err(AnnotationError::InvalidInput("measurement canceled".into()));
            }
            let bx: u32 = row.get(0)?;
            let by: u32 = row.get(1)?;
            let bz: u32 = row.get(2)?;
            let blob: Vec<u8> = row.get(3)?;
            let labels = decode_label_chunk(&blob)?;

            match cur_bz {
                Some(prev_bz) if bz == prev_bz => {}
                Some(prev_bz) if bz == prev_bz + 1 => {
                    prev_z_plane = std::mem::take(&mut cur_z_plane);
                    cur_y_row.clear();
                    prev_y_row.clear();
                    cur_by = None;
                    cur_bz = Some(bz);
                }
                _ => {
                    prev_z_plane.clear();
                    cur_z_plane.clear();
                    cur_y_row.clear();
                    prev_y_row.clear();
                    cur_by = None;
                    cur_bz = Some(bz);
                }
            }

            match cur_by {
                Some(prev_by) if by == prev_by => {}
                Some(prev_by) if by == prev_by + 1 => {
                    prev_y_row = std::mem::take(&mut cur_y_row);
                    cur_by = Some(by);
                }
                _ => {
                    prev_y_row.clear();
                    cur_y_row.clear();
                    cur_by = Some(by);
                }
            }

            let ox = bx * LABEL_CHUNK_DIM;
            let oy = by * LABEL_CHUNK_DIM;
            let oz = bz * LABEL_CHUNK_DIM;
            if ox >= dims[0] || oy >= dims[1] || oz >= dims[2] {
                continue;
            }
            let sx_len = (dims[0] - ox).min(LABEL_CHUNK_DIM) as usize;
            let sy_len = (dims[1] - oy).min(LABEL_CHUNK_DIM) as usize;
            let sz_len = (dims[2] - oz).min(LABEL_CHUNK_DIM) as usize;

            let neg_x_slab = prev_x
                .as_ref()
                .filter(|(pbz, pby, pbx, _)| *pbz == bz && *pby == by && *pbx + 1 == bx)
                .map(|(_, _, _, s)| s.as_ref());
            let neg_y_slab = prev_y_row.get(&bx).map(|s| s.as_ref());
            let neg_z_slab = prev_z_plane.get(&(by, bx)).map(|s| s.as_ref());

            let mut brick_cache = Vec::with_capacity(intensity_channels.len());
            for &ch in intensity_channels {
                let key = BrickKey {
                    c: ch,
                    t,
                    lod: 0,
                    bx,
                    by,
                    bz,
                };
                brick_cache.push((ch, reader.read_brick(key)?));
            }

            for lz in 0..sz_len {
                let z_off = lz * SLAB_LEN;
                for ly in 0..sy_len {
                    let y_off = z_off + ly * 64;
                    for lx in 0..sx_len {
                        let lbl = labels[y_off + lx];
                        if lbl == 0 {
                            continue;
                        }
                        if target_labels.is_some_and(|set| !set.contains(&lbl)) {
                            continue;
                        }
                        *geom_counts.entry(lbl).or_insert(0) += 1;
                        let sa_entry = geom_sa.entry(lbl).or_insert(0.0);
                        *sa_entry += full_voxel_sa;

                        if lx + 1 < sx_len && labels[y_off + lx + 1] == lbl {
                            *sa_entry -= 2.0 * face_x;
                        }
                        if ly + 1 < sy_len && labels[y_off + 64 + lx] == lbl {
                            *sa_entry -= 2.0 * face_y;
                        }
                        if lz + 1 < sz_len && labels[y_off + SLAB_LEN + lx] == lbl {
                            *sa_entry -= 2.0 * face_z;
                        }
                        if lx == 0
                            && let Some(slab) = neg_x_slab
                            && slab[lz * 64 + ly] == lbl
                        {
                            *sa_entry -= 2.0 * face_x;
                        }
                        if ly == 0
                            && let Some(slab) = neg_y_slab
                            && slab[lz * 64 + lx] == lbl
                        {
                            *sa_entry -= 2.0 * face_y;
                        }
                        if lz == 0
                            && let Some(slab) = neg_z_slab
                            && slab[ly * 64 + lx] == lbl
                        {
                            *sa_entry -= 2.0 * face_z;
                        }

                        for (ch, brick) in &brick_cache {
                            match brick {
                                BrickData::Void => {}
                                BrickData::Constant(v) => {
                                    accs.entry((lbl, *ch)).or_default().add(*v, intensity_type);
                                }
                                BrickData::U8 { voxels, valid_mask } => {
                                    if is_mask_valid(
                                        valid_mask.as_deref(),
                                        lx as u32,
                                        ly as u32,
                                        lz as u32,
                                    ) {
                                        let idx = ((lz + HALO) * PAYLOAD_DIM + (ly + HALO))
                                            * PAYLOAD_DIM
                                            + (lx + HALO);
                                        accs.entry((lbl, *ch))
                                            .or_default()
                                            .add(u16::from(voxels[idx]), intensity_type);
                                    }
                                }
                                BrickData::U16 { voxels, valid_mask } => {
                                    if is_mask_valid(
                                        valid_mask.as_deref(),
                                        lx as u32,
                                        ly as u32,
                                        lz as u32,
                                    ) {
                                        let idx = ((lz + HALO) * PAYLOAD_DIM + (ly + HALO))
                                            * PAYLOAD_DIM
                                            + (lx + HALO);
                                        accs.entry((lbl, *ch))
                                            .or_default()
                                            .add(voxels[idx], intensity_type);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if ox + 64 < dims[0] && sx_len == 64 {
                let mut slab = Box::new([0u16; SLAB_LEN]);
                for lz in 0..sz_len {
                    for ly in 0..sy_len {
                        slab[lz * 64 + ly] = labels[lz * SLAB_LEN + ly * 64 + 63];
                    }
                }
                prev_x = Some((bz, by, bx, slab));
            } else {
                prev_x = None;
            }
            if oy + 64 < dims[1] && sy_len == 64 {
                let mut slab = Box::new([0u16; SLAB_LEN]);
                for lz in 0..sz_len {
                    for lx in 0..sx_len {
                        slab[lz * 64 + lx] = labels[lz * SLAB_LEN + 63 * 64 + lx];
                    }
                }
                cur_y_row.insert(bx, slab);
            }
            if oz + 64 < dims[2] && sz_len == 64 {
                let mut slab = Box::new([0u16; SLAB_LEN]);
                for ly in 0..sy_len {
                    for lx in 0..sx_len {
                        slab[ly * 64 + lx] = labels[63 * SLAB_LEN + ly * 64 + lx];
                    }
                }
                cur_z_plane.insert((by, bx), slab);
            }
        }

        let mut label_ids: Vec<u16> = geom_counts.keys().copied().collect();
        label_ids.sort_unstable();
        for lbl in label_ids {
            let vox_count = geom_counts[&lbl];
            let volume = vox_count as f64 * voxel_vol;
            let sa = geom_sa.get(&lbl).copied().unwrap_or(0.0).max(0.0);
            let sph = sphericity(volume, sa);
            for &ch in intensity_channels {
                let ch_info = &manifest.channels[ch as usize];
                let stats = match accs.get_mut(&(lbl, ch)) {
                    Some(acc) => acc.finalize(ch_info),
                    None => IntensityStats::empty(),
                };
                let raw_int_den = if stats.count == 0 {
                    f64::NAN
                } else {
                    stats.count as f64 * stats.mean
                };
                let int_den = if stats.count == 0 {
                    f64::NAN
                } else {
                    stats.count as f64 * voxel_vol * stats.mean
                };
                out.push(SegLabelMeasurement {
                    label_id: lbl,
                    channel: ch,
                    t,
                    label_voxel_count: vox_count,
                    volume,
                    surface_area: sa,
                    sphericity: sph,
                    intensity: stats,
                    int_den,
                    raw_int_den,
                });
            }
        }
    }

    drop(stmt);
    tx.commit()?;
    Ok(out)
}
