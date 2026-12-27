use crate::error::AnnotationError;
use crate::roi_measure_oblique::measure_oblique_flat_roi;
use crate::roi_measure_rotated::measure_rotated_roi;
use crate::roi_profile::ProfileBrickCache;
use crate::roi_stats::{
    DiscreteAccumulator, IntensityStats, RoiMeasurement, compute_roi_shape_metrics,
};
use crate::rois::RoiShape;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_DIM, BrickData, BrickKey, PackageReader,
};
use std::sync::atomic::{AtomicBool, Ordering};

const PAYLOAD_DIM: usize = BRICK_PAYLOAD_DIM as usize;
const HALO: usize = BRICK_HALO as usize;

#[allow(clippy::too_many_arguments)]
pub fn measure_discrete_roi(
    reader: &PackageReader,
    cache: &mut ProfileBrickCache,
    shape: RoiShape,
    channel: u32,
    t: u32,
    spacing_um: [f64; 3],
    unit_scale: f64,
    cancel: &AtomicBool,
) -> Result<RoiMeasurement, AnnotationError> {
    if !shape.is_finite() {
        return Err(AnnotationError::InvalidInput("non-finite ROI shape".into()));
    }
    let shape = shape.normalized();
    let is_ellipsoid = match shape {
        RoiShape::Box { .. } => false,
        RoiShape::Ellipsoid { .. } => true,
        RoiShape::Line { .. } => {
            return Err(AnnotationError::InvalidInput(
                "measure_discrete_roi requires Box or Ellipsoid".into(),
            ));
        }
    };
    let manifest = reader.manifest();
    let dims = manifest.dimensions_xyz;
    if dims.contains(&0) || !shape.is_valid_shape() {
        return Ok(empty_measurement(shape, spacing_um, unit_scale));
    }

    if let Some(fa) = shape.flat_local_axis()
        && shape.cardinal_world_normal_axis().is_none()
    {
        return measure_oblique_flat_roi(
            reader,
            cache,
            shape,
            fa,
            is_ellipsoid,
            channel,
            t,
            spacing_um,
            unit_scale,
            cancel,
        );
    }

    if shape.is_axis_aligned_box_frame() {
        return measure_axis_aligned_roi(
            reader,
            shape,
            is_ellipsoid,
            channel,
            t,
            spacing_um,
            unit_scale,
            cancel,
        );
    }

    measure_rotated_roi(
        reader,
        shape,
        is_ellipsoid,
        channel,
        t,
        spacing_um,
        unit_scale,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn measure_axis_aligned_roi(
    reader: &PackageReader,
    shape: RoiShape,
    is_ellipsoid: bool,
    channel: u32,
    t: u32,
    spacing_um: [f64; 3],
    unit_scale: f64,
    cancel: &AtomicBool,
) -> Result<RoiMeasurement, AnnotationError> {
    let manifest = reader.manifest();
    let dims = manifest.dimensions_xyz;
    let extent = [
        f64::from(dims[0]) * spacing_um[0],
        f64::from(dims[1]) * spacing_um[1],
        f64::from(dims[2]) * spacing_um[2],
    ];
    let ch_info = &manifest.channels[channel as usize];
    let intensity_type = manifest.intensity_type;
    let (mn, mx) = shape.aabb();
    let center = shape.centroid();
    let card_flat = shape.cardinal_world_normal_axis();

    let mut roi_lo = [0u32; 3];
    let mut roi_hi = [0u32; 3];
    let mut flat = [false; 3];
    let mut mid = [0.0f64; 3];
    let mut rad = [0.0f64; 3];

    for a in 0..3 {
        if card_flat == Some(a) {
            if center[a] < -1e-9 || center[a] > extent[a] + 1e-9 {
                return Ok(empty_measurement(shape, spacing_um, unit_scale));
            }
            let iz = (center[a] / spacing_um[a])
                .floor()
                .clamp(0.0, (dims[a] - 1) as f64) as u32;
            roi_lo[a] = iz;
            roi_hi[a] = iz + 1;
            flat[a] = true;
        } else {
            if mn[a] > extent[a] + 1e-9 || mx[a] < -1e-9 {
                return Ok(empty_measurement(shape, spacing_um, unit_scale));
            }
            let mut lo = (mn[a] / spacing_um[a] - 0.5)
                .floor()
                .clamp(0.0, dims[a] as f64) as u32;
            let mut hi =
                ((mx[a] / spacing_um[a] - 0.5).ceil() + 1.0).clamp(0.0, dims[a] as f64) as u32;
            while lo < hi && !box_axis_includes(lo, mn[a], mx[a], extent[a], spacing_um[a]) {
                lo += 1;
            }
            while hi > lo && !box_axis_includes(hi - 1, mn[a], mx[a], extent[a], spacing_um[a]) {
                hi -= 1;
            }
            if lo >= hi {
                return Ok(empty_measurement(shape, spacing_um, unit_scale));
            }
            roi_lo[a] = lo;
            roi_hi[a] = hi;
            mid[a] = 0.5 * (mn[a] + mx[a]);
            rad[a] = 0.5 * (mx[a] - mn[a]);
        }
    }

    let b0 = [
        roi_lo[0] / BRICK_CORE_DIM,
        roi_lo[1] / BRICK_CORE_DIM,
        roi_lo[2] / BRICK_CORE_DIM,
    ];
    let b1 = [
        (roi_hi[0] - 1) / BRICK_CORE_DIM,
        (roi_hi[1] - 1) / BRICK_CORE_DIM,
        (roi_hi[2] - 1) / BRICK_CORE_DIM,
    ];

    let mut acc = DiscreteAccumulator::new();
    for bz in b0[2]..=b1[2] {
        if cancel.load(Ordering::Acquire) {
            return Err(AnnotationError::InvalidInput("measurement canceled".into()));
        }
        for by in b0[1]..=b1[1] {
            for bx in b0[0]..=b1[0] {
                let ox = bx * BRICK_CORE_DIM;
                let oy = by * BRICK_CORE_DIM;
                let oz = bz * BRICK_CORE_DIM;
                let ix0 = roi_lo[0].max(ox);
                let ix1 = roi_hi[0].min(ox + BRICK_CORE_DIM).min(dims[0]);
                let iy0 = roi_lo[1].max(oy);
                let iy1 = roi_hi[1].min(oy + BRICK_CORE_DIM).min(dims[1]);
                let iz0 = roi_lo[2].max(oz);
                let iz1 = roi_hi[2].min(oz + BRICK_CORE_DIM).min(dims[2]);
                if ix0 >= ix1 || iy0 >= iy1 || iz0 >= iz1 {
                    continue;
                }
                let key = BrickKey {
                    c: channel,
                    t,
                    lod: 0,
                    bx,
                    by,
                    bz,
                };
                let brick = reader.read_brick(key)?;
                match brick {
                    BrickData::Void => {}
                    BrickData::Constant(val) => {
                        if !is_ellipsoid
                            || ellipsoid_subbrick_all_inside(
                                [ix0, iy0, iz0],
                                [ix1, iy1, iz1],
                                spacing_um,
                                mid,
                                rad,
                                flat,
                            )
                        {
                            let cnt =
                                u64::from(ix1 - ix0) * u64::from(iy1 - iy0) * u64::from(iz1 - iz0);
                            acc.add_repeated(val, cnt, intensity_type);
                        } else {
                            let mut hits = 0u64;
                            for z in iz0..iz1 {
                                let dz2 = ellip_term(z, spacing_um[2], mid[2], rad[2], flat[2]);
                                if dz2 > 1.0 {
                                    continue;
                                }
                                for y in iy0..iy1 {
                                    let dyz2 =
                                        dz2 + ellip_term(y, spacing_um[1], mid[1], rad[1], flat[1]);
                                    if dyz2 > 1.0 {
                                        continue;
                                    }
                                    for x in ix0..ix1 {
                                        if dyz2
                                            + ellip_term(x, spacing_um[0], mid[0], rad[0], flat[0])
                                            <= 1.0
                                        {
                                            hits += 1;
                                        }
                                    }
                                }
                            }
                            acc.add_repeated(val, hits, intensity_type);
                        }
                    }
                    BrickData::U8 { voxels, valid_mask } => {
                        accumulate_aabb_brick(
                            &mut acc,
                            [ox, oy, oz],
                            [ix0, iy0, iz0],
                            [ix1, iy1, iz1],
                            spacing_um,
                            mid,
                            rad,
                            flat,
                            is_ellipsoid,
                            valid_mask.as_deref(),
                            intensity_type,
                            |idx| u16::from(voxels[idx]),
                        );
                    }
                    BrickData::U16 { voxels, valid_mask } => {
                        accumulate_aabb_brick(
                            &mut acc,
                            [ox, oy, oz],
                            [ix0, iy0, iz0],
                            [ix1, iy1, iz1],
                            spacing_um,
                            mid,
                            rad,
                            flat,
                            is_ellipsoid,
                            valid_mask.as_deref(),
                            intensity_type,
                            |idx| voxels[idx],
                        );
                    }
                }
            }
        }
    }

    finalize_discrete(shape, spacing_um, unit_scale, ch_info, &mut acc)
}

#[allow(clippy::too_many_arguments)]
fn accumulate_aabb_brick(
    acc: &mut DiscreteAccumulator,
    origin: [u32; 3],
    lo: [u32; 3],
    hi: [u32; 3],
    spacing_um: [f64; 3],
    mid: [f64; 3],
    rad: [f64; 3],
    flat: [bool; 3],
    is_ellipsoid: bool,
    valid_mask: Option<&[u32]>,
    intensity_type: m4d_format::IntensityType,
    read_val: impl Fn(usize) -> u16,
) {
    let [ox, oy, oz] = origin;
    for z in lo[2]..hi[2] {
        let dz2 = if is_ellipsoid {
            ellip_term(z, spacing_um[2], mid[2], rad[2], flat[2])
        } else {
            0.0
        };
        if dz2 > 1.0 {
            continue;
        }
        let lz = z - oz;
        let pz = lz as usize + HALO;
        for y in lo[1]..hi[1] {
            let dyz2 = if is_ellipsoid {
                dz2 + ellip_term(y, spacing_um[1], mid[1], rad[1], flat[1])
            } else {
                0.0
            };
            if dyz2 > 1.0 {
                continue;
            }
            let ly = y - oy;
            let py = ly as usize + HALO;
            let row_off = (pz * PAYLOAD_DIM + py) * PAYLOAD_DIM;
            for x in lo[0]..hi[0] {
                if is_ellipsoid
                    && dyz2 + ellip_term(x, spacing_um[0], mid[0], rad[0], flat[0]) > 1.0
                {
                    continue;
                }
                let lx = x - ox;
                if is_mask_valid(valid_mask, lx, ly, lz) {
                    acc.add(read_val(row_off + lx as usize + HALO), intensity_type);
                }
            }
        }
    }
}

pub(crate) fn finalize_discrete(
    shape: RoiShape,
    spacing_um: [f64; 3],
    unit_scale: f64,
    ch_info: &m4d_format::ChannelInfo,
    acc: &mut DiscreteAccumulator,
) -> Result<RoiMeasurement, AnnotationError> {
    let shape_metrics = compute_roi_shape_metrics(shape, spacing_um, unit_scale);
    let intensity = acc.finalize(ch_info);
    let raw_int_den = if intensity.count == 0 {
        f64::NAN
    } else {
        intensity.count as f64 * intensity.mean
    };
    let int_den = if intensity.count == 0 {
        f64::NAN
    } else {
        intensity.count as f64 * shape_metrics.int_den_factor * intensity.mean
    };
    Ok(RoiMeasurement {
        intensity,
        shape: shape_metrics,
        int_den,
        raw_int_den,
    })
}

pub(crate) fn empty_measurement(
    shape: RoiShape,
    spacing_um: [f64; 3],
    unit_scale: f64,
) -> RoiMeasurement {
    RoiMeasurement {
        intensity: IntensityStats::empty(),
        shape: compute_roi_shape_metrics(shape, spacing_um, unit_scale),
        int_den: f64::NAN,
        raw_int_den: f64::NAN,
    }
}

#[inline]
fn box_axis_includes(idx: u32, lo: f64, hi: f64, extent: f64, sp: f64) -> bool {
    let c = (f64::from(idx) + 0.5) * sp;
    if (hi - extent).abs() <= 1e-12 {
        c >= lo && c <= hi
    } else {
        c >= lo && c < hi
    }
}

#[inline]
fn ellip_term(idx: u32, sp: f64, mid: f64, rad: f64, is_flat: bool) -> f64 {
    if is_flat || rad <= 0.0 {
        0.0
    } else {
        let d = ((f64::from(idx) + 0.5) * sp - mid) / rad;
        d * d
    }
}

fn ellipsoid_subbrick_all_inside(
    lo: [u32; 3],
    hi: [u32; 3],
    sp: [f64; 3],
    mid: [f64; 3],
    rad: [f64; 3],
    flat: [bool; 3],
) -> bool {
    let xs = if flat[0] || hi[0] - lo[0] <= 1 {
        [lo[0], lo[0]]
    } else {
        [lo[0], hi[0] - 1]
    };
    let ys = if flat[1] || hi[1] - lo[1] <= 1 {
        [lo[1], lo[1]]
    } else {
        [lo[1], hi[1] - 1]
    };
    let zs = if flat[2] || hi[2] - lo[2] <= 1 {
        [lo[2], lo[2]]
    } else {
        [lo[2], hi[2] - 1]
    };
    for &z in &zs {
        let dz2 = ellip_term(z, sp[2], mid[2], rad[2], flat[2]);
        for &y in &ys {
            let dy2 = ellip_term(y, sp[1], mid[1], rad[1], flat[1]);
            for &x in &xs {
                let dx2 = ellip_term(x, sp[0], mid[0], rad[0], flat[0]);
                if dx2 + dy2 + dz2 > 1.0 {
                    return false;
                }
            }
        }
    }
    true
}

#[inline]
pub(crate) fn is_mask_valid(valid_mask: Option<&[u32]>, lx: u32, ly: u32, lz: u32) -> bool {
    match valid_mask {
        None => true,
        Some(mask) => {
            let bit = ((lz.min(63) as usize) << 12)
                | ((ly.min(63) as usize) << 6)
                | (lx.min(63) as usize);
            (mask[bit >> 5] & (1u32 << (bit & 31))) != 0
        }
    }
}
