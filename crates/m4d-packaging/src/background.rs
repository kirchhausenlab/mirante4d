use crate::calibration::ChannelCalibration;
use crate::error::PackagingError;
use crate::source::SourceDataset;
use m4d_format::IntensityType;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

const MASK_CHUNK_DIM: u32 = 64;
const MASK_CHUNK_BITS: usize = 64 * 64 * 64;
const MASK_CHUNK_BYTES: usize = MASK_CHUNK_BITS / 8;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResolvedSeed {
    pub xyz: [u32; 3],
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackgroundReplacementConfig {
    pub enabled: bool,
    pub values: Vec<f64>,
    pub seeds: Vec<[u32; 3]>,
    pub threshold: f32,
    pub replacement_value: u16,
    pub dilation_radius: u32,
    pub share_with_other_channels: bool,
}

impl Default for BackgroundReplacementConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            values: Vec::new(),
            seeds: Vec::new(),
            threshold: 0.0,
            replacement_value: 0,
            dilation_radius: 0,
            share_with_other_channels: false,
        }
    }
}

impl BackgroundReplacementConfig {
    pub fn is_active(&self) -> bool {
        self.enabled || !self.values.is_empty() || !self.seeds.is_empty()
    }
}

pub fn resolve_background_seeds(
    source: &SourceDataset,
    t: u32,
    c: u32,
    seeds: &[[u32; 3]],
) -> Result<Vec<ResolvedSeed>, PackagingError> {
    let [nx, ny, nz] = source.dimensions_xyz();
    let mut out = Vec::with_capacity(seeds.len());
    for &[x, y, z] in seeds {
        if x >= nx || y >= ny || z >= nz {
            return Err(PackagingError::InvalidConfig(format!(
                "background seed ({x},{y},{z}) out of bounds ({nx},{ny},{nz})"
            )));
        }
        let row = source.read_band_f32(t, c, z, y, y + 1)?;
        let val = f64::from(row[x as usize]);
        out.push(ResolvedSeed {
            xyz: [x, y, z],
            value: val,
        });
    }
    Ok(out)
}

pub struct SparseBackgroundMask {
    dims: [u32; 3],
    chunks: HashMap<[u32; 3], Vec<u8>>,
    replacement_value: u16,
}

impl SparseBackgroundMask {
    pub fn empty(dims: [u32; 3], replacement_value: u16) -> Self {
        Self {
            dims,
            chunks: HashMap::new(),
            replacement_value,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn replacement_value(&self) -> u16 {
        self.replacement_value
    }

    pub fn get(&self, x: u32, y: u32, z: u32) -> bool {
        let key = [x / MASK_CHUNK_DIM, y / MASK_CHUNK_DIM, z / MASK_CHUNK_DIM];
        let Some(chunk) = self.chunks.get(&key) else {
            return false;
        };
        let lx = (x % MASK_CHUNK_DIM) as usize;
        let ly = (y % MASK_CHUNK_DIM) as usize;
        let lz = (z % MASK_CHUNK_DIM) as usize;
        let bit = (lz * 64 + ly) * 64 + lx;
        (chunk[bit >> 3] & (1u8 << (bit & 7))) != 0
    }

    pub fn set(&mut self, x: u32, y: u32, z: u32) -> bool {
        let key = [x / MASK_CHUNK_DIM, y / MASK_CHUNK_DIM, z / MASK_CHUNK_DIM];
        let chunk = self
            .chunks
            .entry(key)
            .or_insert_with(|| vec![0u8; MASK_CHUNK_BYTES]);
        let lx = (x % MASK_CHUNK_DIM) as usize;
        let ly = (y % MASK_CHUNK_DIM) as usize;
        let lz = (z % MASK_CHUNK_DIM) as usize;
        let bit = (lz * 64 + ly) * 64 + lx;
        let mask = 1u8 << (bit & 7);
        let was_set = (chunk[bit >> 3] & mask) != 0;
        chunk[bit >> 3] |= mask;
        !was_set
    }

    pub fn build_for_volume(
        source: &SourceDataset,
        t: u32,
        c: u32,
        cal: ChannelCalibration,
        target_type: IntensityType,
        cfg: &BackgroundReplacementConfig,
        cancel: &AtomicBool,
    ) -> Result<Self, PackagingError> {
        let dims = source.dimensions_xyz();
        if !cfg.is_active() {
            return Ok(Self::empty(dims, cfg.replacement_value));
        }

        let [nx, ny, nz] = dims;
        let mut target_values: Vec<f64> = cfg.values.clone();
        let resolved_seeds = if !cfg.seeds.is_empty() {
            resolve_background_seeds(source, t, c, &cfg.seeds)?
        } else {
            Vec::new()
        };
        for rs in &resolved_seeds {
            if rs.value.is_finite() {
                target_values.push(rs.value);
            }
        }
        let use_value_match = !target_values.is_empty();

        let mut eligible = Self::empty(dims, cfg.replacement_value);
        let mut any_eligible = false;

        for z in 0..nz {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let plane = source.read_plane_f32(t, c, z)?;
            for y in 0..ny {
                let row = &plane[(y * nx) as usize..((y + 1) * nx) as usize];
                for (x, &v) in row.iter().enumerate() {
                    let matched = if use_value_match {
                        let fv = f64::from(v);
                        target_values.iter().any(|&tv| (fv - tv).abs() <= 1e-4)
                    } else {
                        let q = match target_type {
                            IntensityType::U8 => f32::from(cal.quantize_u8(v)),
                            IntensityType::U16 => f32::from(cal.quantize_u16(v)),
                        };
                        q <= cfg.threshold
                    };
                    if matched {
                        eligible.set(x as u32, y, z);
                        any_eligible = true;
                    }
                }
            }
        }

        if !any_eligible {
            return Ok(Self::empty(dims, cfg.replacement_value));
        }

        let mut flooded = Self::empty(dims, cfg.replacement_value);
        let mut queue = VecDeque::new();
        if !cfg.seeds.is_empty() {
            for &[sx, sy, sz] in &cfg.seeds {
                if sx < nx
                    && sy < ny
                    && sz < nz
                    && eligible.get(sx, sy, sz)
                    && flooded.set(sx, sy, sz)
                {
                    queue.push_back([sx, sy, sz]);
                }
            }
        } else {
            for z in 0..nz {
                for y in 0..ny {
                    for x in 0..nx {
                        let is_border =
                            x == 0 || y == 0 || z == 0 || x + 1 == nx || y + 1 == ny || z + 1 == nz;
                        if is_border && eligible.get(x, y, z) && flooded.set(x, y, z) {
                            queue.push_back([x, y, z]);
                        }
                    }
                }
            }
        }

        while let Some([x, y, z]) = queue.pop_front() {
            let neighbors = [
                (x.wrapping_sub(1), y, z, x > 0),
                (x + 1, y, z, x + 1 < nx),
                (x, y.wrapping_sub(1), z, y > 0),
                (x, y + 1, z, y + 1 < ny),
                (x, y, z.wrapping_sub(1), z > 0),
                (x, y, z + 1, z + 1 < nz),
            ];
            for (nx_i, ny_i, nz_i, valid) in neighbors {
                if valid && eligible.get(nx_i, ny_i, nz_i) && flooded.set(nx_i, ny_i, nz_i) {
                    queue.push_back([nx_i, ny_i, nz_i]);
                }
            }
        }

        if flooded.is_empty() || cfg.dilation_radius == 0 {
            return Ok(flooded);
        }

        Ok(flooded.dilate_parallel(cfg.dilation_radius))
    }

    fn dilate_parallel(&self, radius: u32) -> Self {
        let [nx, ny, nz] = self.dims;
        let gx = nx.div_ceil(MASK_CHUNK_DIM);
        let gy = ny.div_ceil(MASK_CHUNK_DIM);
        let gz = nz.div_ceil(MASK_CHUNK_DIM);
        let chunk_r = radius.div_ceil(MASK_CHUNK_DIM) as i64;
        let r_i = radius as i64;
        let r2 = r_i * r_i;

        let mut candidate_keys = std::collections::HashSet::new();
        for &[cx, cy, cz] in self.chunks.keys() {
            for dz in -chunk_r..=chunk_r {
                for dy in -chunk_r..=chunk_r {
                    for dx in -chunk_r..=chunk_r {
                        let tx = i64::from(cx) + dx;
                        let ty = i64::from(cy) + dy;
                        let tz = i64::from(cz) + dz;
                        if tx >= 0
                            && ty >= 0
                            && tz >= 0
                            && tx < i64::from(gx)
                            && ty < i64::from(gy)
                            && tz < i64::from(gz)
                        {
                            candidate_keys.insert([tx as u32, ty as u32, tz as u32]);
                        }
                    }
                }
            }
        }
        let keys: Vec<[u32; 3]> = candidate_keys.into_iter().collect();

        let new_chunks: Vec<([u32; 3], Vec<u8>)> = keys
            .par_iter()
            .filter_map(|&[cx, cy, cz]| {
                let mut out = vec![0u8; MASK_CHUNK_BYTES];
                let mut any = false;
                let x0 = cx * MASK_CHUNK_DIM;
                let y0 = cy * MASK_CHUNK_DIM;
                let z0 = cz * MASK_CHUNK_DIM;
                let x_lim = (x0 + MASK_CHUNK_DIM).min(nx);
                let y_lim = (y0 + MASK_CHUNK_DIM).min(ny);
                let z_lim = (z0 + MASK_CHUNK_DIM).min(nz);

                for z in z0..z_lim {
                    for y in y0..y_lim {
                        for x in x0..x_lim {
                            let mut hit = self.get(x, y, z);
                            if !hit {
                                'search: for dz in -r_i..=r_i {
                                    let sz = i64::from(z) + dz;
                                    if sz < 0 || sz >= i64::from(nz) {
                                        continue;
                                    }
                                    for dy in -r_i..=r_i {
                                        if dz * dz + dy * dy > r2 {
                                            continue;
                                        }
                                        let sy = i64::from(y) + dy;
                                        if sy < 0 || sy >= i64::from(ny) {
                                            continue;
                                        }
                                        for dx in -r_i..=r_i {
                                            if dx * dx + dy * dy + dz * dz > r2 {
                                                continue;
                                            }
                                            let sx = i64::from(x) + dx;
                                            if sx < 0 || sx >= i64::from(nx) {
                                                continue;
                                            }
                                            if self.get(sx as u32, sy as u32, sz as u32) {
                                                hit = true;
                                                break 'search;
                                            }
                                        }
                                    }
                                }
                            }
                            if hit {
                                let lx = (x - x0) as usize;
                                let ly = (y - y0) as usize;
                                let lz = (z - z0) as usize;
                                let bit = (lz * 64 + ly) * 64 + lx;
                                out[bit >> 3] |= 1u8 << (bit & 7);
                                any = true;
                            }
                        }
                    }
                }
                any.then_some(([cx, cy, cz], out))
            })
            .collect();

        Self {
            dims: self.dims,
            chunks: new_chunks.into_iter().collect(),
            replacement_value: self.replacement_value,
        }
    }
}
