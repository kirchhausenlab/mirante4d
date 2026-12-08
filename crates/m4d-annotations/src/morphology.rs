use crate::error::AnnotationError;
use crate::label_io::ensure_channel_writable;
use crate::labels::{LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey, SegmentationStore};
use std::collections::{HashMap, HashSet};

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

pub fn apply_morphology(
    store: &mut SegmentationStore,
    params: &MorphologyParams,
) -> Result<Vec<LabelChunkKey>, AnnotationError> {
    ensure_channel_writable(&store.conn, params.channel_id)?;
    if params.target_label == 0 || !params.radius.is_finite() || params.radius <= 0.0 {
        return Ok(Vec::new());
    }
    if params.physical_radius && !params.spacing_um.iter().all(|s| s.is_finite() && *s > 0.0) {
        return Err(AnnotationError::InvalidInput(
            "morphology spacing must be finite and positive".into(),
        ));
    }
    let locked = store.locked_label_ids(params.channel_id)?;
    if locked.contains(&params.target_label) {
        return Ok(Vec::new());
    }
    let offsets =
        build_ellipsoid_offsets(params.radius, params.physical_radius, params.spacing_um)?;
    if offsets.is_empty() {
        return Ok(Vec::new());
    }

    let occupied = store.list_occupied_l0_chunks(params.channel_id, params.t)?;
    if occupied.is_empty() {
        return Ok(Vec::new());
    }

    let mut base_chunks: HashMap<[u32; 3], Vec<u16>> = HashMap::new();
    for key in &occupied {
        base_chunks.insert([key.bx, key.by, key.bz], store.read_chunk(*key)?);
    }

    let dims = store.dimensions_xyz();
    let result_chunks = match params.op {
        MorphOp::Dilate => run_dilate(
            &base_chunks,
            dims,
            params.target_label,
            &offsets,
            params.overwrite_others,
            &locked,
        ),
        MorphOp::Erode => run_erode(&base_chunks, None, dims, params.target_label, &offsets),
        MorphOp::Open => {
            let eroded = run_erode(&base_chunks, None, dims, params.target_label, &offsets);
            run_dilate(
                &eroded,
                dims,
                params.target_label,
                &offsets,
                params.overwrite_others,
                &locked,
            )
        }
        MorphOp::Close => {
            let dilated = run_dilate(
                &base_chunks,
                dims,
                params.target_label,
                &offsets,
                params.overwrite_others,
                &locked,
            );
            run_erode(
                &dilated,
                Some(&base_chunks),
                dims,
                params.target_label,
                &offsets,
            )
        }
    };

    let mut edits = HashMap::new();
    for (coord, voxels) in result_chunks {
        let key = LabelChunkKey {
            channel: params.channel_id,
            t: params.t,
            lod: 0,
            bx: coord[0],
            by: coord[1],
            bz: coord[2],
        };
        edits.insert(key, voxels);
    }
    for coord in base_chunks.keys() {
        let key = LabelChunkKey {
            channel: params.channel_id,
            t: params.t,
            lod: 0,
            bx: coord[0],
            by: coord[1],
            bz: coord[2],
        };
        edits
            .entry(key)
            .or_insert_with(|| vec![0u16; LABEL_CHUNK_VOXELS]);
    }

    let name = match params.op {
        MorphOp::Dilate => "Dilate",
        MorphOp::Erode => "Erode",
        MorphOp::Open => "Open",
        MorphOp::Close => "Close",
    };
    store.apply_l0_edits(name, edits)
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

fn build_ellipsoid_offsets(
    radius: f64,
    physical: bool,
    spacing_um: [f64; 3],
) -> Result<Vec<[i32; 3]>, AnnotationError> {
    let (rx, ry, rz) = if physical {
        (
            (radius / spacing_um[0].max(1e-6)).max(0.5),
            (radius / spacing_um[1].max(1e-6)).max(0.5),
            (radius / spacing_um[2].max(1e-6)).max(0.5),
        )
    } else {
        (radius, radius, radius)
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
    let irx = rx.ceil() as i32;
    let iry = ry.ceil() as i32;
    let irz = rz.ceil() as i32;
    let inv_rx2 = 1.0 / (rx * rx).max(1e-9);
    let inv_ry2 = 1.0 / (ry * ry).max(1e-9);
    let inv_rz2 = 1.0 / (rz * rz).max(1e-9);

    let mut offsets = Vec::new();
    for dz in -irz..=irz {
        for dy in -iry..=iry {
            for dx in -irx..=irx {
                let d = f64::from(dx * dx) * inv_rx2
                    + f64::from(dy * dy) * inv_ry2
                    + f64::from(dz * dz) * inv_rz2;
                if d <= 1.0 + 1e-9 {
                    offsets.push([dx, dy, dz]);
                }
            }
        }
    }
    Ok(offsets)
}

struct ChunkNeighborhood27<'a> {
    center: [i64; 3],
    slices: [Option<&'a [u16]>; 27],
}

impl<'a> ChunkNeighborhood27<'a> {
    fn new(src: &'a HashMap<[u32; 3], Vec<u16>>, center: [u32; 3]) -> Self {
        let mut slices = [None; 27];
        for dz in -1..=1i64 {
            for dy in -1..=1i64 {
                for dx in -1..=1i64 {
                    let cx = i64::from(center[0]) + dx;
                    let cy = i64::from(center[1]) + dy;
                    let cz = i64::from(center[2]) + dz;
                    if cx >= 0 && cy >= 0 && cz >= 0 {
                        let slot = ((dz + 1) * 9 + (dy + 1) * 3 + (dx + 1)) as usize;
                        slices[slot] = src
                            .get(&[cx as u32, cy as u32, cz as u32])
                            .map(Vec::as_slice);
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
    fn sample(&self, src: &HashMap<[u32; 3], Vec<u16>>, x: u32, y: u32, z: u32) -> u16 {
        let bx = i64::from(x / LABEL_CHUNK_DIM);
        let by = i64::from(y / LABEL_CHUNK_DIM);
        let bz = i64::from(z / LABEL_CHUNK_DIM);
        let dx = bx - self.center[0];
        let dy = by - self.center[1];
        let dz = bz - self.center[2];
        let lx = (x % LABEL_CHUNK_DIM) as usize;
        let ly = (y % LABEL_CHUNK_DIM) as usize;
        let lz = (z % LABEL_CHUNK_DIM) as usize;
        let idx = (lz * 64 + ly) * 64 + lx;
        if (-1..=1).contains(&dx) && (-1..=1).contains(&dy) && (-1..=1).contains(&dz) {
            let slot = ((dz + 1) * 9 + (dy + 1) * 3 + (dx + 1)) as usize;
            return self.slices[slot].map_or(0, |s| s[idx]);
        }
        src.get(&[bx as u32, by as u32, bz as u32])
            .map_or(0, |v| v[idx])
    }
}

fn run_dilate(
    src: &HashMap<[u32; 3], Vec<u16>>,
    dims: [u32; 3],
    target_label: u16,
    offsets: &[[i32; 3]],
    overwrite_others: bool,
    locked: &HashSet<u16>,
) -> HashMap<[u32; 3], Vec<u16>> {
    let [nx, ny, nz] = dims;
    let mut out = src.clone();

    let mut boundary_voxels: Vec<[u32; 3]> = Vec::new();
    for (&[bx, by, bz], chunk) in src {
        let hood = ChunkNeighborhood27::new(src, [bx, by, bz]);
        let x0 = bx * LABEL_CHUNK_DIM;
        let y0 = by * LABEL_CHUNK_DIM;
        let z0 = bz * LABEL_CHUNK_DIM;
        let x_lim = (x0 + LABEL_CHUNK_DIM).min(nx);
        let y_lim = (y0 + LABEL_CHUNK_DIM).min(ny);
        let z_lim = (z0 + LABEL_CHUNK_DIM).min(nz);

        for z in z0..z_lim {
            let lz = (z - z0) as usize;
            for y in y0..y_lim {
                let ly = (y - y0) as usize;
                let row = (lz * 64 + ly) * 64;
                for x in x0..x_lim {
                    let lx = (x - x0) as usize;
                    if chunk[row + lx] != target_label {
                        continue;
                    }
                    let is_boundary = x == 0
                        || y == 0
                        || z == 0
                        || x + 1 == nx
                        || y + 1 == ny
                        || z + 1 == nz
                        || hood.sample(src, x - 1, y, z) != target_label
                        || hood.sample(src, x + 1, y, z) != target_label
                        || hood.sample(src, x, y - 1, z) != target_label
                        || hood.sample(src, x, y + 1, z) != target_label
                        || hood.sample(src, x, y, z - 1) != target_label
                        || hood.sample(src, x, y, z + 1) != target_label;
                    if is_boundary {
                        boundary_voxels.push([x, y, z]);
                    }
                }
            }
        }
    }

    for [x, y, z] in boundary_voxels {
        for &[dx, dy, dz] in offsets {
            let tx = i64::from(x) + i64::from(dx);
            let ty = i64::from(y) + i64::from(dy);
            let tz = i64::from(z) + i64::from(dz);
            if tx < 0
                || ty < 0
                || tz < 0
                || tx >= i64::from(nx)
                || ty >= i64::from(ny)
                || tz >= i64::from(nz)
            {
                continue;
            }
            let ux = tx as u32;
            let uy = ty as u32;
            let uz = tz as u32;
            let ckey = [
                ux / LABEL_CHUNK_DIM,
                uy / LABEL_CHUNK_DIM,
                uz / LABEL_CHUNK_DIM,
            ];
            let chunk = out
                .entry(ckey)
                .or_insert_with(|| vec![0u16; LABEL_CHUNK_VOXELS]);
            let lx = (ux % LABEL_CHUNK_DIM) as usize;
            let ly = (uy % LABEL_CHUNK_DIM) as usize;
            let lz = (uz % LABEL_CHUNK_DIM) as usize;
            let idx = (lz * 64 + ly) * 64 + lx;
            let cur = chunk[idx];
            if cur != 0 && locked.contains(&cur) {
                continue;
            }
            if overwrite_others || cur == 0 {
                chunk[idx] = target_label;
            }
        }
    }

    out.retain(|_, v| v.iter().any(|&val| val != 0));
    out
}

fn run_erode(
    src: &HashMap<[u32; 3], Vec<u16>>,
    restore_on_erode: Option<&HashMap<[u32; 3], Vec<u16>>>,
    dims: [u32; 3],
    target_label: u16,
    offsets: &[[i32; 3]],
) -> HashMap<[u32; 3], Vec<u16>> {
    let [nx, ny, nz] = dims;
    let mut out = HashMap::new();

    for (&[bx, by, bz], chunk) in src {
        let hood = ChunkNeighborhood27::new(src, [bx, by, bz]);
        let orig_chunk = restore_on_erode.and_then(|base| base.get(&[bx, by, bz]));
        let mut dst = chunk.clone();
        let x0 = bx * LABEL_CHUNK_DIM;
        let y0 = by * LABEL_CHUNK_DIM;
        let z0 = bz * LABEL_CHUNK_DIM;
        let x_lim = (x0 + LABEL_CHUNK_DIM).min(nx);
        let y_lim = (y0 + LABEL_CHUNK_DIM).min(ny);
        let z_lim = (z0 + LABEL_CHUNK_DIM).min(nz);

        for z in z0..z_lim {
            let lz = (z - z0) as usize;
            for y in y0..y_lim {
                let ly = (y - y0) as usize;
                let row = (lz * 64 + ly) * 64;
                for x in x0..x_lim {
                    let lx = (x - x0) as usize;
                    let idx = row + lx;
                    if dst[idx] != target_label {
                        continue;
                    }
                    let mut keep = true;
                    for &[dx, dy, dz] in offsets {
                        let sx = i64::from(x) + i64::from(dx);
                        let sy = i64::from(y) + i64::from(dy);
                        let sz = i64::from(z) + i64::from(dz);
                        if sx < 0
                            || sy < 0
                            || sz < 0
                            || sx >= i64::from(nx)
                            || sy >= i64::from(ny)
                            || sz >= i64::from(nz)
                            || hood.sample(src, sx as u32, sy as u32, sz as u32) != target_label
                        {
                            keep = false;
                            break;
                        }
                    }
                    if !keep {
                        let restored = orig_chunk.map_or(0, |orig| {
                            let v = orig[idx];
                            if v != target_label { v } else { 0 }
                        });
                        dst[idx] = restored;
                    }
                }
            }
        }
        if dst.iter().any(|&v| v != 0) {
            out.insert([bx, by, bz], dst);
        }
    }
    out
}
