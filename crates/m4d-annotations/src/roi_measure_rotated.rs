use crate::error::AnnotationError;
use crate::roi_measure::{empty_measurement, finalize_discrete, is_mask_valid};
use crate::roi_stats::{DiscreteAccumulator, RoiMeasurement};
use crate::rois::RoiShape;
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_DIM, BrickData, BrickKey, IntensityType,
    PackageReader,
};
use std::sync::atomic::{AtomicBool, Ordering};

const PAYLOAD_DIM: usize = BRICK_PAYLOAD_DIM as usize;
const HALO: usize = BRICK_HALO as usize;
const CONST_INWARD_MARGIN: f64 = 1e-11;

#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_rotated_roi(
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
    let center = DVec3::from_array(shape.centroid());
    let h = shape.half_extents();
    let fa = shape.flat_local_axis();
    let card_wa = shape.cardinal_world_normal_axis();
    let q_inv = shape.quat().inverse();

    let mut roi_lo = [0u32; 3];
    let mut roi_hi = [0u32; 3];
    for a in 0..3 {
        if card_wa == Some(a) {
            if center[a] < -1e-9 || center[a] > extent[a] + 1e-9 {
                return Ok(empty_measurement(shape, spacing_um, unit_scale));
            }
            let iz = (center[a] / spacing_um[a])
                .floor()
                .clamp(0.0, (dims[a] - 1) as f64) as u32;
            roi_lo[a] = iz;
            roi_hi[a] = iz + 1;
        } else {
            let c_mn = mn[a].clamp(0.0, extent[a]);
            let c_mx = mx[a].clamp(0.0, extent[a]);
            if mn[a] > extent[a] + 1e-9 || mx[a] < -1e-9 {
                return Ok(empty_measurement(shape, spacing_um, unit_scale));
            }
            let lo = (c_mn / spacing_um[a] - 0.5)
                .floor()
                .clamp(0.0, dims[a] as f64) as u32;
            let hi = ((c_mx / spacing_um[a] - 0.5).ceil() + 1.0).clamp(0.0, dims[a] as f64) as u32;
            if lo >= hi {
                return Ok(empty_measurement(shape, spacing_um, unit_scale));
            }
            roi_lo[a] = lo;
            roi_hi[a] = hi;
        }
    }

    let dq_dx = q_inv * DVec3::new(spacing_um[0], 0.0, 0.0);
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
                        if rotated_subbrick_all_inside(
                            [ix0, iy0, iz0],
                            [ix1, iy1, iz1],
                            spacing_um,
                            center,
                            q_inv,
                            h,
                            fa,
                            card_wa,
                            is_ellipsoid,
                        ) {
                            let cnt =
                                u64::from(ix1 - ix0) * u64::from(iy1 - iy0) * u64::from(iz1 - iz0);
                            acc.add_repeated(val, cnt, intensity_type);
                        } else {
                            let mut hits = 0u64;
                            for z in iz0..iz1 {
                                let pz = if card_wa == Some(2) {
                                    center.z
                                } else {
                                    (f64::from(z) + 0.5) * spacing_um[2]
                                };
                                for y in iy0..iy1 {
                                    let py = if card_wa == Some(1) {
                                        center.y
                                    } else {
                                        (f64::from(y) + 0.5) * spacing_um[1]
                                    };
                                    let px0 = if card_wa == Some(0) {
                                        center.x
                                    } else {
                                        (f64::from(ix0) + 0.5) * spacing_um[0]
                                    };
                                    let q_row = q_inv * (DVec3::new(px0, py, pz) - center);
                                    for x in ix0..ix1 {
                                        let q = if card_wa == Some(0) {
                                            q_row
                                        } else {
                                            q_row + dq_dx * f64::from(x - ix0)
                                        };
                                        if rotated_contains(q, h, fa, is_ellipsoid) {
                                            hits += 1;
                                        }
                                    }
                                }
                            }
                            acc.add_repeated(val, hits, intensity_type);
                        }
                    }
                    BrickData::U8 { voxels, valid_mask } => {
                        accumulate_rotated_brick(
                            &mut acc,
                            [ox, oy, oz],
                            [ix0, iy0, iz0],
                            [ix1, iy1, iz1],
                            spacing_um,
                            center,
                            q_inv,
                            dq_dx,
                            h,
                            fa,
                            card_wa,
                            is_ellipsoid,
                            valid_mask.as_deref(),
                            intensity_type,
                            |idx| u16::from(voxels[idx]),
                        );
                    }
                    BrickData::U16 { voxels, valid_mask } => {
                        accumulate_rotated_brick(
                            &mut acc,
                            [ox, oy, oz],
                            [ix0, iy0, iz0],
                            [ix1, iy1, iz1],
                            spacing_um,
                            center,
                            q_inv,
                            dq_dx,
                            h,
                            fa,
                            card_wa,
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
fn accumulate_rotated_brick(
    acc: &mut DiscreteAccumulator,
    origin: [u32; 3],
    lo: [u32; 3],
    hi: [u32; 3],
    spacing_um: [f64; 3],
    center: DVec3,
    q_inv: DQuat,
    dq_dx: DVec3,
    h: [f64; 3],
    fa: Option<usize>,
    card_wa: Option<usize>,
    is_ellipsoid: bool,
    valid_mask: Option<&[u32]>,
    intensity_type: IntensityType,
    read_val: impl Fn(usize) -> u16,
) {
    let [ox, oy, oz] = origin;
    for z in lo[2]..hi[2] {
        let wz = if card_wa == Some(2) {
            center.z
        } else {
            (f64::from(z) + 0.5) * spacing_um[2]
        };
        let lz = z - oz;
        let pz = lz as usize + HALO;
        for y in lo[1]..hi[1] {
            let wy = if card_wa == Some(1) {
                center.y
            } else {
                (f64::from(y) + 0.5) * spacing_um[1]
            };
            let wx0 = if card_wa == Some(0) {
                center.x
            } else {
                (f64::from(lo[0]) + 0.5) * spacing_um[0]
            };
            let q_row = q_inv * (DVec3::new(wx0, wy, wz) - center);
            let ly = y - oy;
            let py = ly as usize + HALO;
            let row_off = (pz * PAYLOAD_DIM + py) * PAYLOAD_DIM;
            for x in lo[0]..hi[0] {
                let q = if card_wa == Some(0) {
                    q_row
                } else {
                    q_row + dq_dx * f64::from(x - lo[0])
                };
                if !rotated_contains(q, h, fa, is_ellipsoid) {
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

#[inline]
fn rotated_contains(q: DVec3, h: [f64; 3], fa: Option<usize>, is_ellipsoid: bool) -> bool {
    if is_ellipsoid {
        let mut sum = 0.0;
        for a in 0..3 {
            if fa == Some(a) {
                continue;
            }
            if h[a] <= 1e-12 {
                return false;
            }
            let d = q[a] / h[a];
            sum += d * d;
        }
        sum <= 1.0
    } else {
        for a in 0..3 {
            if fa == Some(a) {
                continue;
            }
            if q[a] < -h[a] || q[a] >= h[a] {
                return false;
            }
        }
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn rotated_subbrick_all_inside(
    lo: [u32; 3],
    hi: [u32; 3],
    sp: [f64; 3],
    center: DVec3,
    q_inv: DQuat,
    h: [f64; 3],
    fa: Option<usize>,
    card_wa: Option<usize>,
    is_ellipsoid: bool,
) -> bool {
    let xs = if card_wa == Some(0) || hi[0] - lo[0] <= 1 {
        [lo[0], lo[0]]
    } else {
        [lo[0], hi[0] - 1]
    };
    let ys = if card_wa == Some(1) || hi[1] - lo[1] <= 1 {
        [lo[1], lo[1]]
    } else {
        [lo[1], hi[1] - 1]
    };
    let zs = if card_wa == Some(2) || hi[2] - lo[2] <= 1 {
        [lo[2], lo[2]]
    } else {
        [lo[2], hi[2] - 1]
    };
    for &z in &zs {
        let wz = if card_wa == Some(2) {
            center.z
        } else {
            (f64::from(z) + 0.5) * sp[2]
        };
        for &y in &ys {
            let wy = if card_wa == Some(1) {
                center.y
            } else {
                (f64::from(y) + 0.5) * sp[1]
            };
            for &x in &xs {
                let wx = if card_wa == Some(0) {
                    center.x
                } else {
                    (f64::from(x) + 0.5) * sp[0]
                };
                let q = q_inv * (DVec3::new(wx, wy, wz) - center);
                if is_ellipsoid {
                    let mut sum = 0.0;
                    for a in 0..3 {
                        if fa == Some(a) {
                            continue;
                        }
                        if h[a] <= 1e-12 {
                            return false;
                        }
                        let d = q[a] / h[a];
                        sum += d * d;
                    }
                    if sum > 1.0 - CONST_INWARD_MARGIN {
                        return false;
                    }
                } else {
                    for a in 0..3 {
                        if fa == Some(a) {
                            continue;
                        }
                        if q[a] < -h[a] + CONST_INWARD_MARGIN || q[a] >= h[a] - CONST_INWARD_MARGIN
                        {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}
