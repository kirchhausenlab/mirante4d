use crate::error::AnnotationError;
use crate::label_io::ensure_channel_writable;
use crate::labels::{LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BrushShape {
    Sphere3D,
    DiskXy,
    DiskXz,
    DiskYz,
    DiskNormal([f64; 3]),
}

#[derive(Debug, Clone, Copy)]
pub struct BrushParams {
    pub channel_id: u32,
    pub t: u32,
    pub label_id: u16,
    pub shape: BrushShape,
    pub radius_voxels: f64,
    pub spacing_um: [f64; 3],
    pub physical_radius: bool,
    pub only_unlabeled: bool,
    pub erase_only_label: Option<u16>,
}

pub fn stamp_brush_into_chunks(
    store: &mut SegmentationStore,
    params: &BrushParams,
    points_voxel: &[[f64; 3]],
    locked: &HashSet<u16>,
    touched: &mut HashMap<LabelChunkKey, Vec<u16>>,
) -> Result<Vec<LabelChunkKey>, AnnotationError> {
    if points_voxel.is_empty() || !params.radius_voxels.is_finite() || params.radius_voxels <= 0.0 {
        return Ok(Vec::new());
    }
    if params.physical_radius && !params.spacing_um.iter().all(|s| s.is_finite() && *s > 0.0) {
        return Ok(Vec::new());
    }
    if params.label_id != 0 && locked.contains(&params.label_id) {
        return Ok(Vec::new());
    }
    let [nx, ny, nz] = store.dimensions_xyz();
    if nx == 0 || ny == 0 || nz == 0 {
        return Ok(Vec::new());
    }
    let (rx, ry, rz) = if params.physical_radius {
        let r = params.radius_voxels;
        (
            (r / params.spacing_um[0].max(1e-6)).max(0.5),
            (r / params.spacing_um[1].max(1e-6)).max(0.5),
            (r / params.spacing_um[2].max(1e-6)).max(0.5),
        )
    } else {
        (
            params.radius_voxels,
            params.radius_voxels,
            params.radius_voxels,
        )
    };
    if !rx.is_finite() || !ry.is_finite() || !rz.is_finite() {
        return Ok(Vec::new());
    }
    let inv_rx2 = 1.0 / (rx * rx).max(1e-9);
    let inv_ry2 = 1.0 / (ry * ry).max(1e-9);
    let inv_rz2 = 1.0 / (rz * rz).max(1e-9);
    let irx = rx.ceil().min(f64::from(nx)) as i64;
    let iry = ry.ceil().min(f64::from(ny)) as i64;
    let irz = rz.ceil().min(f64::from(nz)) as i64;

    let norm_vec = match params.shape {
        BrushShape::DiskNormal(n) => {
            if !n.iter().all(|v| v.is_finite()) {
                return Ok(Vec::new());
            }
            let max_abs = n[0].abs().max(n[1].abs()).max(n[2].abs());
            if max_abs > 1e-12 {
                let s = [n[0] / max_abs, n[1] / max_abs, n[2] / max_abs];
                let len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
                Some([s[0] / len, s[1] / len, s[2] / len])
            } else {
                Some([0.0, 0.0, 1.0])
            }
        }
        _ => None,
    };

    let mut dirty_set: HashSet<LabelChunkKey> = HashSet::new();

    for &[cx, cy, cz] in points_voxel {
        if !cx.is_finite() || !cy.is_finite() || !cz.is_finite() {
            continue;
        }
        let icx = cx.floor() as i64;
        let icy = cy.floor() as i64;
        let icz = cz.floor() as i64;

        let (x0, x1, y0, y1, z0, z1) = match params.shape {
            BrushShape::Sphere3D | BrushShape::DiskNormal(_) => (
                icx.saturating_sub(irx).max(0),
                icx.saturating_add(irx).min(i64::from(nx) - 1),
                icy.saturating_sub(iry).max(0),
                icy.saturating_add(iry).min(i64::from(ny) - 1),
                icz.saturating_sub(irz).max(0),
                icz.saturating_add(irz).min(i64::from(nz) - 1),
            ),
            BrushShape::DiskXy => {
                if icz < 0 || icz >= i64::from(nz) {
                    continue;
                }
                (
                    icx.saturating_sub(irx).max(0),
                    icx.saturating_add(irx).min(i64::from(nx) - 1),
                    icy.saturating_sub(iry).max(0),
                    icy.saturating_add(iry).min(i64::from(ny) - 1),
                    icz,
                    icz,
                )
            }
            BrushShape::DiskXz => {
                if icy < 0 || icy >= i64::from(ny) {
                    continue;
                }
                (
                    icx.saturating_sub(irx).max(0),
                    icx.saturating_add(irx).min(i64::from(nx) - 1),
                    icy,
                    icy,
                    icz.saturating_sub(irz).max(0),
                    icz.saturating_add(irz).min(i64::from(nz) - 1),
                )
            }
            BrushShape::DiskYz => {
                if icx < 0 || icx >= i64::from(nx) {
                    continue;
                }
                (
                    icx,
                    icx,
                    icy.saturating_sub(iry).max(0),
                    icy.saturating_add(iry).min(i64::from(ny) - 1),
                    icz.saturating_sub(irz).max(0),
                    icz.saturating_add(irz).min(i64::from(nz) - 1),
                )
            }
        };

        for vz in z0..=z1 {
            let dz = (vz as f64 + 0.5) - cz;
            let dz_term = if matches!(params.shape, BrushShape::DiskXy) {
                0.0
            } else {
                dz * dz * inv_rz2
            };
            if dz_term > 1.0 {
                continue;
            }
            let bz = (vz as u32) / LABEL_CHUNK_DIM;
            let lz = ((vz as u32) % LABEL_CHUNK_DIM) as usize;
            for vy in y0..=y1 {
                let dy = (vy as f64 + 0.5) - cy;
                let dy_term = if matches!(params.shape, BrushShape::DiskXz) {
                    0.0
                } else {
                    dy * dy * inv_ry2
                };
                if dz_term + dy_term > 1.0 {
                    continue;
                }
                let by = (vy as u32) / LABEL_CHUNK_DIM;
                let ly = ((vy as u32) % LABEL_CHUNK_DIM) as usize;
                for vx in x0..=x1 {
                    let dx = (vx as f64 + 0.5) - cx;
                    if let Some(nv) = norm_vec {
                        let plane_dist = (dx * nv[0] + dy * nv[1] + dz * nv[2]).abs();
                        if plane_dist > 0.65 {
                            continue;
                        }
                    }
                    let dx_term = if matches!(params.shape, BrushShape::DiskYz) {
                        0.0
                    } else {
                        dx * dx * inv_rx2
                    };
                    if dx_term + dy_term + dz_term > 1.0 {
                        continue;
                    }
                    let bx = (vx as u32) / LABEL_CHUNK_DIM;
                    let lx = ((vx as u32) % LABEL_CHUNK_DIM) as usize;
                    let key = LabelChunkKey {
                        channel: params.channel_id,
                        t: params.t,
                        lod: 0,
                        bx,
                        by,
                        bz,
                    };
                    let chunk = match touched.entry(key) {
                        std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
                        std::collections::hash_map::Entry::Vacant(v) => {
                            v.insert(store.read_chunk(key)?)
                        }
                    };
                    let idx = (lz * 64 + ly) * 64 + lx;
                    let cur = chunk[idx];
                    if cur != 0 && locked.contains(&cur) {
                        continue;
                    }
                    let next_val = if params.label_id == 0 {
                        if params.erase_only_label.is_none_or(|target| cur == target) {
                            0
                        } else {
                            cur
                        }
                    } else if !params.only_unlabeled || cur == 0 {
                        params.label_id
                    } else {
                        cur
                    };
                    if next_val != cur {
                        chunk[idx] = next_val;
                        dirty_set.insert(key);
                    }
                }
            }
        }
    }

    Ok(dirty_set.into_iter().collect())
}

pub fn apply_brush_stroke(
    store: &mut SegmentationStore,
    params: &BrushParams,
    points_voxel: &[[f64; 3]],
) -> Result<Vec<LabelChunkKey>, AnnotationError> {
    ensure_channel_writable(&store.conn, params.channel_id)?;
    if points_voxel.is_empty() || !params.radius_voxels.is_finite() || params.radius_voxels <= 0.0 {
        return Ok(Vec::new());
    }
    let locked = store.locked_label_ids(params.channel_id)?;
    let mut touched: HashMap<LabelChunkKey, Vec<u16>> = HashMap::new();
    let changed = stamp_brush_into_chunks(store, params, points_voxel, &locked, &mut touched)?;
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    let changed_set: HashSet<LabelChunkKey> = changed.into_iter().collect();
    touched.retain(|k, _| changed_set.contains(k));
    let step_name = if params.label_id == 0 {
        "Erase"
    } else {
        "Brush"
    };
    store.apply_l0_edits(step_name, touched)
}
