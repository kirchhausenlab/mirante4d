use crate::roi_shape::effective_spacing_along;
use crate::rois::RoiShape;
use m4d_format::{ChannelInfo, IntensityType};
use std::f64::consts::PI;

const ADAPTIVE_PROMOTE_THRESHOLD: usize = 65_536;

#[derive(Debug, Clone, Default)]
pub struct DiscreteAccumulator {
    state: AccState,
}

#[derive(Debug, Clone)]
enum AccState {
    Compact(Vec<u16>),
    HistU8(Box<[u64; 256]>),
    HistU16(Box<[u64; 65_536]>),
}

impl Default for AccState {
    fn default() -> Self {
        Self::Compact(Vec::new())
    }
}

impl DiscreteAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn add(&mut self, raw: u16, intensity_type: IntensityType) {
        self.add_repeated(raw, 1, intensity_type);
    }

    pub fn add_repeated(&mut self, raw: u16, count: u64, intensity_type: IntensityType) {
        if count == 0 {
            return;
        }
        match &mut self.state {
            AccState::Compact(vec) => {
                if count <= 1024
                    && vec.len().saturating_add(count as usize) <= ADAPTIVE_PROMOTE_THRESHOLD
                {
                    vec.resize(vec.len() + count as usize, raw);
                    return;
                }
                let mut promoted = match intensity_type {
                    IntensityType::U8 => AccState::HistU8(Box::new([0u64; 256])),
                    IntensityType::U16 => AccState::HistU16(Box::new([0u64; 65_536])),
                };
                for &v in vec.iter() {
                    add_to_hist(&mut promoted, v, 1);
                }
                add_to_hist(&mut promoted, raw, count);
                self.state = promoted;
            }
            hist => add_to_hist(hist, raw, count),
        }
    }

    pub fn finalize(&mut self, ch: &ChannelInfo) -> IntensityStats {
        let (count, min_raw, max_raw, mean_raw, stddev_raw, median_raw, mode_raw) = match &mut self
            .state
        {
            AccState::Compact(vals) => {
                if vals.is_empty() {
                    return IntensityStats::empty();
                }
                vals.sort_unstable();
                let n = vals.len() as u64;
                let min_r = u64::from(vals[0]);
                let max_r = u64::from(vals[vals.len() - 1]);
                let sum: u128 = vals.iter().map(|&v| u128::from(v)).sum();
                let mean_r = sum as f64 / n as f64;
                let sd_r = if n <= 1 {
                    0.0
                } else {
                    let var_num: f64 = vals
                        .iter()
                        .map(|&v| {
                            let d = f64::from(v) - mean_r;
                            d * d
                        })
                        .sum();
                    (var_num / (n - 1) as f64).max(0.0).sqrt()
                };
                let median_r = if vals.len().is_multiple_of(2) {
                    0.5 * (f64::from(vals[vals.len() / 2 - 1]) + f64::from(vals[vals.len() / 2]))
                } else {
                    f64::from(vals[vals.len() / 2])
                };
                let mut mode_r = vals[0];
                let mut best_run = 0usize;
                let mut i = 0;
                while i < vals.len() {
                    let v = vals[i];
                    let mut j = i + 1;
                    while j < vals.len() && vals[j] == v {
                        j += 1;
                    }
                    if j - i > best_run {
                        best_run = j - i;
                        mode_r = v;
                    }
                    i = j;
                }
                (n, min_r, max_r, mean_r, sd_r, median_r, f64::from(mode_r))
            }
            AccState::HistU8(bins) => finalize_hist(bins.as_slice()),
            AccState::HistU16(bins) => finalize_hist(bins.as_slice()),
        };
        let p0 = f64::from(ch.package_range[0]);
        let p1 = f64::from(ch.package_range[1]);
        let scale = if (p1 - p0).abs() <= f64::EPSILON {
            0.0
        } else {
            (ch.source_range[1] - ch.source_range[0]) / (p1 - p0)
        };
        let mean = ch.package_to_source(mean_raw);
        let stddev = scale.abs() * stddev_raw;
        let s_min = ch.package_to_source(min_raw as f64);
        let s_max = ch.package_to_source(max_raw as f64);
        let min = s_min.min(s_max);
        let max = s_min.max(s_max);
        let median = ch.package_to_source(median_raw);
        let mode = ch.package_to_source(mode_raw);
        IntensityStats {
            count,
            mean,
            stddev,
            min,
            max,
            median,
            mode,
        }
    }
}

fn add_to_hist(state: &mut AccState, raw: u16, count: u64) {
    match state {
        AccState::HistU8(bins) => {
            bins[usize::from(raw.min(255))] += count;
        }
        AccState::HistU16(bins) => {
            bins[usize::from(raw)] += count;
        }
        AccState::Compact(_) => {}
    }
}

fn finalize_hist(bins: &[u64]) -> (u64, u64, u64, f64, f64, f64, f64) {
    let mut n = 0u64;
    let mut sum = 0u128;
    let mut min_r = u64::MAX;
    let mut max_r = 0u64;
    let mut mode_r = 0usize;
    let mut mode_count = 0u64;
    for (idx, &c) in bins.iter().enumerate() {
        if c == 0 {
            continue;
        }
        n += c;
        sum += u128::from(idx as u64) * u128::from(c);
        if (idx as u64) < min_r {
            min_r = idx as u64;
        }
        max_r = idx as u64;
        if c > mode_count {
            mode_count = c;
            mode_r = idx;
        }
    }
    if n == 0 {
        return (0, 0, 0, f64::NAN, f64::NAN, f64::NAN, f64::NAN);
    }
    let mean_r = sum as f64 / n as f64;
    let sd_r = if n <= 1 {
        0.0
    } else {
        let mut var_num = 0.0f64;
        for (idx, &c) in bins.iter().enumerate() {
            if c == 0 {
                continue;
            }
            let d = idx as f64 - mean_r;
            var_num += c as f64 * d * d;
        }
        (var_num / (n - 1) as f64).max(0.0).sqrt()
    };
    let median_r = histogram_median(bins, n);
    (n, min_r, max_r, mean_r, sd_r, median_r, mode_r as f64)
}

fn histogram_median(bins: &[u64], total: u64) -> f64 {
    let target_lo = (total - 1) / 2;
    let target_hi = total / 2;
    let mut acc = 0u64;
    let mut lo_val = 0usize;
    let mut found_lo = false;
    for (idx, &c) in bins.iter().enumerate() {
        if c == 0 {
            continue;
        }
        acc += c;
        if !found_lo && acc > target_lo {
            lo_val = idx;
            found_lo = true;
        }
        if acc > target_hi {
            return 0.5 * (lo_val as f64 + idx as f64);
        }
    }
    lo_val as f64
}

#[derive(Debug, Clone, Copy)]
pub struct IntensityStats {
    pub count: u64,
    pub mean: f64,
    pub stddev: f64,
    pub min: f64,
    pub max: f64,
    pub median: f64,
    pub mode: f64,
}

impl IntensityStats {
    pub fn empty() -> Self {
        Self {
            count: 0,
            mean: f64::NAN,
            stddev: f64::NAN,
            min: f64::NAN,
            max: f64::NAN,
            median: f64::NAN,
            mode: f64::NAN,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShapeMetrics {
    pub area: Option<f64>,
    pub volume: Option<f64>,
    pub perimeter: Option<f64>,
    pub surface_area: Option<f64>,
    pub aspect_ratio: Option<f64>,
    pub sphericity: Option<f64>,
    pub length: Option<f64>,
    pub angle_deg: Option<f64>,
    pub int_den_factor: f64,
}

#[derive(Debug, Clone)]
pub struct RoiMeasurement {
    pub intensity: IntensityStats,
    pub shape: ShapeMetrics,
    pub int_den: f64,
    pub raw_int_den: f64,
}

pub fn compute_roi_shape_metrics(
    shape: RoiShape,
    spacing_um: [f64; 3],
    unit_scale: f64,
) -> ShapeMetrics {
    let us = unit_scale;
    match shape.normalized() {
        RoiShape::Line { p0, p1, .. } => {
            let dx = (p1[0] - p0[0]) * us;
            let dy = (p1[1] - p0[1]) * us;
            let dz = (p1[2] - p0[2]) * us;
            let length = (dx * dx + dy * dy + dz * dz).sqrt();
            let angle_deg = if length <= 1e-12 {
                0.0
            } else {
                dy.atan2(dx).to_degrees()
            };
            ShapeMetrics {
                area: None,
                volume: None,
                perimeter: None,
                surface_area: None,
                aspect_ratio: None,
                sphericity: None,
                length: Some(length),
                angle_deg: Some(angle_deg),
                int_den_factor: length,
            }
        }
        RoiShape::Box { half_extents, .. } => {
            let norm = shape.normalized();
            if let Some(fa) = norm.flat_local_axis() {
                let axes = norm.local_axes();
                let u_ax = (fa + 1) % 3;
                let v_ax = (fa + 2) % 3;
                let du = 2.0 * half_extents[u_ax] * us;
                let dv = 2.0 * half_extents[v_ax] * us;
                let area = du * dv;
                let perimeter = 2.0 * (du + dv);
                let mn = du.min(dv);
                let ar = if mn > 0.0 { du.max(dv) / mn } else { f64::NAN };
                let pixel_area = if let Some(wa) = norm.cardinal_world_normal_axis() {
                    (0..3)
                        .filter(|&a| a != wa)
                        .map(|a| spacing_um[a] * us)
                        .product()
                } else {
                    effective_spacing_along(axes[u_ax], spacing_um)
                        * effective_spacing_along(axes[v_ax], spacing_um)
                        * us
                        * us
                };
                ShapeMetrics {
                    area: Some(area),
                    volume: None,
                    perimeter: Some(perimeter),
                    surface_area: None,
                    aspect_ratio: Some(ar),
                    sphericity: None,
                    length: None,
                    angle_deg: None,
                    int_den_factor: pixel_area,
                }
            } else {
                let dx = 2.0 * half_extents[0] * us;
                let dy = 2.0 * half_extents[1] * us;
                let dz = 2.0 * half_extents[2] * us;
                let volume = dx * dy * dz;
                let sa = 2.0 * (dx * dy + dy * dz + dz * dx);
                let voxel_vol = spacing_um[0] * spacing_um[1] * spacing_um[2] * us * us * us;
                ShapeMetrics {
                    area: None,
                    volume: Some(volume),
                    perimeter: None,
                    surface_area: Some(sa),
                    aspect_ratio: None,
                    sphericity: Some(sphericity(volume, sa)),
                    length: None,
                    angle_deg: None,
                    int_den_factor: voxel_vol,
                }
            }
        }
        RoiShape::Ellipsoid { half_extents, .. } => {
            let norm = shape.normalized();
            if let Some(fa) = norm.flat_local_axis() {
                let axes = norm.local_axes();
                let u_ax = (fa + 1) % 3;
                let v_ax = (fa + 2) % 3;
                let ru = half_extents[u_ax] * us;
                let rv = half_extents[v_ax] * us;
                let a = ru.max(rv);
                let b = ru.min(rv);
                let area = PI * a * b;
                let h = if a + b > 0.0 {
                    let diff = a - b;
                    let sum = a + b;
                    (diff * diff) / (sum * sum)
                } else {
                    0.0
                };
                let perimeter = PI * (a + b) * (1.0 + (3.0 * h) / (10.0 + (4.0 - 3.0 * h).sqrt()));
                let ar = if b > 0.0 { a / b } else { f64::NAN };
                let pixel_area = if let Some(wa) = norm.cardinal_world_normal_axis() {
                    (0..3)
                        .filter(|&ax| ax != wa)
                        .map(|ax| spacing_um[ax] * us)
                        .product()
                } else {
                    effective_spacing_along(axes[u_ax], spacing_um)
                        * effective_spacing_along(axes[v_ax], spacing_um)
                        * us
                        * us
                };
                ShapeMetrics {
                    area: Some(area),
                    volume: None,
                    perimeter: Some(perimeter),
                    surface_area: None,
                    aspect_ratio: Some(ar),
                    sphericity: None,
                    length: None,
                    angle_deg: None,
                    int_den_factor: pixel_area,
                }
            } else {
                let a = half_extents[0] * us;
                let b = half_extents[1] * us;
                let c = half_extents[2] * us;
                let volume = (4.0 / 3.0) * PI * a * b * c;
                let p = 1.6075f64;
                let sa = 4.0
                    * PI
                    * ((a.powf(p) * b.powf(p) + a.powf(p) * c.powf(p) + b.powf(p) * c.powf(p))
                        / 3.0)
                        .powf(1.0 / p);
                let voxel_vol = spacing_um[0] * spacing_um[1] * spacing_um[2] * us * us * us;
                ShapeMetrics {
                    area: None,
                    volume: Some(volume),
                    perimeter: None,
                    surface_area: Some(sa),
                    aspect_ratio: None,
                    sphericity: Some(sphericity(volume, sa)),
                    length: None,
                    angle_deg: None,
                    int_den_factor: voxel_vol,
                }
            }
        }
    }
}

pub fn sphericity(volume: f64, surface_area: f64) -> f64 {
    if surface_area > 0.0 && volume >= 0.0 {
        PI.cbrt() * (6.0 * volume).powf(2.0 / 3.0) / surface_area
    } else {
        f64::NAN
    }
}
