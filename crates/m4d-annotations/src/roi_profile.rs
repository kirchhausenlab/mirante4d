use crate::error::AnnotationError;
use crate::roi_measure::is_mask_valid;
use crate::roi_stats::{IntensityStats, ShapeMetrics};
use glam::DVec3;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_DIM, BrickData, BrickKey, PackageReader,
};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

const PAYLOAD_DIM: usize = BRICK_PAYLOAD_DIM as usize;
const HALO: usize = BRICK_HALO as usize;
const DEFAULT_PROFILE_CACHE_BRICKS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineSampleMode {
    Trilinear,
    Nearest,
}

#[derive(Debug, Clone)]
pub struct LineProfileSeries {
    pub channel: u32,
    pub distances: Vec<f64>,
    pub values: Vec<f64>,
    pub stats: IntensityStats,
    pub length: f64,
    pub angle_deg: f64,
    pub int_den: f64,
    pub raw_int_den: f64,
    pub shape: ShapeMetrics,
}

pub struct ProfileBrickCache {
    entries: HashMap<BrickKey, BrickData>,
    order: VecDeque<BrickKey>,
    capacity: usize,
}

impl Default for ProfileBrickCache {
    fn default() -> Self {
        Self::new(DEFAULT_PROFILE_CACHE_BRICKS)
    }
}

impl ProfileBrickCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(4),
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    fn get_or_load(
        &mut self,
        reader: &PackageReader,
        key: BrickKey,
    ) -> Result<&BrickData, AnnotationError> {
        if !self.entries.contains_key(&key) {
            let brick = reader.read_brick(key)?;
            if self.entries.len() >= self.capacity
                && let Some(oldest) = self.order.pop_front()
            {
                self.entries.remove(&oldest);
            }
            self.order.push_back(key);
            self.entries.insert(key, brick);
        }
        Ok(self.entries.get(&key).expect("just inserted"))
    }
}

pub fn line_voxel_basis(p0: DVec3, p1: DVec3, spacing_um: DVec3) -> Option<(DVec3, DVec3, DVec3)> {
    let v0 = p0 / spacing_um;
    let v1 = p1 / spacing_um;
    let delta = v1 - v0;
    let len = delta.length();
    if !len.is_finite() || len <= 1e-9 {
        return None;
    }
    let dir = delta / len;
    let ref_axis = if dir.z.abs() < 0.99 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let u_vox = dir.cross(ref_axis).normalize();
    let v_vox = dir.cross(u_vox).normalize();
    Some((dir, u_vox, v_vox))
}

pub fn line_disk_offsets(thickness_voxels: u32, dir: DVec3, dims_xyz: [u32; 3]) -> Vec<(f64, f64)> {
    let t = thickness_voxels.clamp(1, 256);
    if t == 1 {
        return vec![(0.0, 0.0)];
    }
    let r = 0.5 * f64::from(t);
    let r2 = r * r;
    let half = 0.5 * f64::from(t - 1);
    let collapse_v = dims_xyz[2] == 1 && dir.z.abs() < 1e-6;
    let mut offsets = Vec::new();
    for i in 0..t {
        let ui = f64::from(i) - half;
        if collapse_v {
            if ui * ui <= r2 + 1e-12 {
                offsets.push((ui, 0.0));
            }
        } else {
            for j in 0..t {
                let vj = f64::from(j) - half;
                if ui * ui + vj * vj <= r2 + 1e-12 {
                    offsets.push((ui, vj));
                }
            }
        }
    }
    if offsets.is_empty() {
        offsets.push((0.0, 0.0));
    }
    offsets
}

#[allow(clippy::too_many_arguments)]
pub fn sample_line_profile(
    reader: &PackageReader,
    cache: &mut ProfileBrickCache,
    p0_arr: [f64; 3],
    p1_arr: [f64; 3],
    thickness_voxels: u32,
    channel: u32,
    t: u32,
    spacing_arr: [f64; 3],
    unit_scale: f64,
    mode: LineSampleMode,
    cancel: &AtomicBool,
) -> Result<LineProfileSeries, AnnotationError> {
    let manifest = reader.manifest();
    let dims = manifest.dimensions_xyz;
    let ch_info = &manifest.channels[channel as usize];
    let sp = DVec3::from_array(spacing_arr);
    let p0 = DVec3::from_array(p0_arr);
    let p1 = DVec3::from_array(p1_arr);
    let delta_world = p1 - p0;
    let length = delta_world.length() * unit_scale;
    let angle_deg = if length <= 1e-12 {
        0.0
    } else {
        delta_world.y.atan2(delta_world.x).to_degrees()
    };
    let shape = ShapeMetrics {
        area: None,
        volume: None,
        perimeter: None,
        surface_area: None,
        aspect_ratio: None,
        sphericity: None,
        length: Some(length),
        angle_deg: Some(angle_deg),
        int_den_factor: length,
    };

    let v0 = p0 / sp;
    let v1 = p1 / sp;
    let v_len = (v1 - v0).length();

    if v_len <= 1e-9 || thickness_voxels == 0 {
        let mut val_opt = sample_voxel_pos(reader, cache, channel, t, dims, v0, mode)?;
        if let Some(ref mut v) = val_opt {
            *v = ch_info.package_to_source(*v);
        }
        let (distances, values, stats, int_den, raw_int_den) = match val_opt {
            Some(v) => (
                vec![0.0],
                vec![v],
                IntensityStats {
                    count: 1,
                    mean: v,
                    stddev: 0.0,
                    min: v,
                    max: v,
                    median: v,
                    mode: v,
                },
                length * v,
                v,
            ),
            None => (
                vec![0.0],
                vec![f64::NAN],
                IntensityStats::empty(),
                f64::NAN,
                f64::NAN,
            ),
        };
        return Ok(LineProfileSeries {
            channel,
            distances,
            values,
            stats,
            length,
            angle_deg,
            int_den,
            raw_int_den,
            shape,
        });
    }

    let (dir, u_vox, v_vox) = line_voxel_basis(p0, p1, sp).expect("non-degenerate line basis");
    let offsets = line_disk_offsets(thickness_voxels, dir, dims);
    let steps = (v_len.ceil() as usize).max(1);
    let mut distances = Vec::with_capacity(steps + 1);
    let mut values = Vec::with_capacity(steps + 1);
    let mut valid_values = Vec::with_capacity(steps + 1);

    for s in 0..=steps {
        if cancel.load(Ordering::Acquire) {
            return Err(AnnotationError::InvalidInput("profile canceled".into()));
        }
        let frac = s as f64 / steps as f64;
        let center_v = v0.lerp(v1, frac);
        let mut sum = 0.0f64;
        let mut n = 0usize;
        for &(du, dv) in &offsets {
            let sample_v = center_v + u_vox * du + v_vox * dv;
            if let Some(raw_val) =
                sample_voxel_pos(reader, cache, channel, t, dims, sample_v, mode)?
            {
                sum += ch_info.package_to_source(raw_val);
                n += 1;
            }
        }
        distances.push(frac * length);
        if n > 0 {
            let avg = sum / n as f64;
            values.push(avg);
            valid_values.push(avg);
        } else {
            values.push(f64::NAN);
        }
    }

    let stats = compute_continuous_stats(&mut valid_values);
    let raw_int_den = if stats.count == 0 {
        f64::NAN
    } else {
        stats.count as f64 * stats.mean
    };
    let int_den = if stats.count == 0 {
        f64::NAN
    } else {
        length * stats.mean
    };

    Ok(LineProfileSeries {
        channel,
        distances,
        values,
        stats,
        length,
        angle_deg,
        int_den,
        raw_int_den,
        shape,
    })
}

pub fn compute_continuous_stats(values: &mut [f64]) -> IntensityStats {
    let n = values.len();
    if n == 0 {
        return IntensityStats::empty();
    }
    let mut count = 0u64;
    let mut mean = 0.0f64;
    let mut m2 = 0.0f64;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &v in values.iter() {
        count += 1;
        let delta = v - mean;
        mean += delta / count as f64;
        let delta2 = v - mean;
        m2 += delta * delta2;
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    let stddev = if count <= 1 {
        0.0
    } else {
        (m2 / (count - 1) as f64).max(0.0).sqrt()
    };
    let median = if n.is_multiple_of(2) {
        let hi_idx = n / 2;
        values.select_nth_unstable_by(hi_idx, |a, b| a.total_cmp(b));
        let hi = values[hi_idx];
        let lo = values[..hi_idx]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        0.5 * (lo + hi)
    } else {
        let mid = n / 2;
        values.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        values[mid]
    };
    let mode = if (max_v - min_v).abs() <= f64::EPSILON {
        min_v
    } else {
        let mut bins = [0u64; 256];
        let span = max_v - min_v;
        for &v in values.iter() {
            let norm = ((v - min_v) / span).clamp(0.0, 1.0);
            let idx = (norm * 255.0).floor().min(255.0) as usize;
            bins[idx] += 1;
        }
        let mut best_idx = 0usize;
        let mut best_cnt = 0u64;
        for (idx, &c) in bins.iter().enumerate() {
            if c > best_cnt {
                best_cnt = c;
                best_idx = idx;
            }
        }
        min_v + ((best_idx as f64 + 0.5) / 256.0) * span
    };
    IntensityStats {
        count,
        mean,
        stddev,
        min: min_v,
        max: max_v,
        median,
        mode,
    }
}

pub fn compute_continuous_stats_f32(values: &mut [f32]) -> IntensityStats {
    let n = values.len();
    if n == 0 {
        return IntensityStats::empty();
    }
    let mut count = 0u64;
    let mut mean = 0.0f64;
    let mut m2 = 0.0f64;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &vf in values.iter() {
        let v = f64::from(vf);
        count += 1;
        let delta = v - mean;
        mean += delta / count as f64;
        let delta2 = v - mean;
        m2 += delta * delta2;
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    let stddev = if count <= 1 {
        0.0
    } else {
        (m2 / (count - 1) as f64).max(0.0).sqrt()
    };
    let median = if n.is_multiple_of(2) {
        let hi_idx = n / 2;
        values.select_nth_unstable_by(hi_idx, |a, b| a.total_cmp(b));
        let hi = f64::from(values[hi_idx]);
        let lo = values[..hi_idx]
            .iter()
            .copied()
            .map(f64::from)
            .fold(f64::NEG_INFINITY, f64::max);
        0.5 * (lo + hi)
    } else {
        let mid = n / 2;
        values.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        f64::from(values[mid])
    };
    let mode = if (max_v - min_v).abs() <= f64::EPSILON {
        min_v
    } else {
        let mut bins = [0u64; 256];
        let span = max_v - min_v;
        for &vf in values.iter() {
            let norm = ((f64::from(vf) - min_v) / span).clamp(0.0, 1.0);
            let idx = (norm * 255.0).floor().min(255.0) as usize;
            bins[idx] += 1;
        }
        let mut best_idx = 0usize;
        let mut best_cnt = 0u64;
        for (idx, &c) in bins.iter().enumerate() {
            if c > best_cnt {
                best_cnt = c;
                best_idx = idx;
            }
        }
        min_v + ((best_idx as f64 + 0.5) / 256.0) * span
    };
    IntensityStats {
        count,
        mean,
        stddev,
        min: min_v,
        max: max_v,
        median,
        mode,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sample_trilinear_calibrated(
    reader: &PackageReader,
    cache: &mut ProfileBrickCache,
    channel: u32,
    t: u32,
    dims: [u32; 3],
    spacing_um: [f64; 3],
    ch_info: &m4d_format::ChannelInfo,
    world_pos: DVec3,
) -> Result<Option<f64>, AnnotationError> {
    let vpos = world_pos / DVec3::from_array(spacing_um);
    Ok(sample_voxel_pos(
        reader,
        cache,
        channel,
        t,
        dims,
        vpos,
        LineSampleMode::Trilinear,
    )?
    .map(|raw| ch_info.package_to_source(raw)))
}

fn sample_voxel_pos(
    reader: &PackageReader,
    cache: &mut ProfileBrickCache,
    channel: u32,
    t: u32,
    dims: [u32; 3],
    vpos: DVec3,
    mode: LineSampleMode,
) -> Result<Option<f64>, AnnotationError> {
    if !vpos.is_finite()
        || vpos.x < 0.0
        || vpos.y < 0.0
        || vpos.z < 0.0
        || vpos.x > f64::from(dims[0])
        || vpos.y > f64::from(dims[1])
        || vpos.z > f64::from(dims[2])
    {
        return Ok(None);
    }
    match mode {
        LineSampleMode::Nearest => {
            let x = (vpos.x.floor() as i64).clamp(0, i64::from(dims[0].saturating_sub(1))) as u32;
            let y = (vpos.y.floor() as i64).clamp(0, i64::from(dims[1].saturating_sub(1))) as u32;
            let z = (vpos.z.floor() as i64).clamp(0, i64::from(dims[2].saturating_sub(1))) as u32;
            read_voxel_raw(reader, cache, channel, t, x, y, z)
        }
        LineSampleMode::Trilinear => {
            let cx = (vpos.x - 0.5).clamp(0.0, f64::from(dims[0].saturating_sub(1)));
            let cy = (vpos.y - 0.5).clamp(0.0, f64::from(dims[1].saturating_sub(1)));
            let cz = (vpos.z - 0.5).clamp(0.0, f64::from(dims[2].saturating_sub(1)));
            let x0 = cx.floor() as u32;
            let y0 = cy.floor() as u32;
            let z0 = cz.floor() as u32;
            let x1 = (x0 + 1).min(dims[0].saturating_sub(1));
            let y1 = (y0 + 1).min(dims[1].saturating_sub(1));
            let z1 = (z0 + 1).min(dims[2].saturating_sub(1));
            let fx = cx - f64::from(x0);
            let fy = cy - f64::from(y0);
            let fz = cz - f64::from(z0);

            let mut acc = 0.0f64;
            let mut w_sum = 0.0f64;
            let xs = [(x0, 1.0 - fx), (x1, fx)];
            let ys = [(y0, 1.0 - fy), (y1, fy)];
            let zs = [(z0, 1.0 - fz), (z1, fz)];
            for &(z, wz) in &zs {
                if wz <= 0.0 {
                    continue;
                }
                for &(y, wy) in &ys {
                    if wy <= 0.0 {
                        continue;
                    }
                    for &(x, wx) in &xs {
                        if wx <= 0.0 {
                            continue;
                        }
                        if let Some(v) = read_voxel_raw(reader, cache, channel, t, x, y, z)? {
                            let w = wx * wy * wz;
                            acc += w * v;
                            w_sum += w;
                        }
                    }
                }
            }
            if w_sum > 0.0 {
                Ok(Some(acc / w_sum))
            } else {
                Ok(None)
            }
        }
    }
}

fn read_voxel_raw(
    reader: &PackageReader,
    cache: &mut ProfileBrickCache,
    channel: u32,
    t: u32,
    x: u32,
    y: u32,
    z: u32,
) -> Result<Option<f64>, AnnotationError> {
    let key = BrickKey {
        c: channel,
        t,
        lod: 0,
        bx: x / BRICK_CORE_DIM,
        by: y / BRICK_CORE_DIM,
        bz: z / BRICK_CORE_DIM,
    };
    let lx = x % BRICK_CORE_DIM;
    let ly = y % BRICK_CORE_DIM;
    let lz = z % BRICK_CORE_DIM;
    let brick = cache.get_or_load(reader, key)?;
    match brick {
        BrickData::Void => Ok(None),
        BrickData::Constant(v) => Ok(Some(f64::from(*v))),
        BrickData::U8 { voxels, valid_mask } => {
            if !is_mask_valid(valid_mask.as_deref(), lx, ly, lz) {
                return Ok(None);
            }
            let idx = ((lz as usize + HALO) * PAYLOAD_DIM + (ly as usize + HALO)) * PAYLOAD_DIM
                + (lx as usize + HALO);
            Ok(Some(f64::from(voxels[idx])))
        }
        BrickData::U16 { voxels, valid_mask } => {
            if !is_mask_valid(valid_mask.as_deref(), lx, ly, lz) {
                return Ok(None);
            }
            let idx = ((lz as usize + HALO) * PAYLOAD_DIM + (ly as usize + HALO)) * PAYLOAD_DIM
                + (lx as usize + HALO);
            Ok(Some(f64::from(voxels[idx])))
        }
    }
}
