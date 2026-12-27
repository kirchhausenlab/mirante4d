use crate::error::AnnotationError;
use crate::roi_measure::empty_measurement;
use crate::roi_profile::{
    ProfileBrickCache, compute_continuous_stats_f32, sample_trilinear_calibrated,
};
use crate::roi_shape::{RoiShape, effective_spacing_along};
use crate::roi_stats::{RoiMeasurement, compute_roi_shape_metrics};
use glam::DVec3;
use m4d_format::PackageReader;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_OBLIQUE_SAMPLES: usize = 4_194_304;
const OBLIQUE_TILE: usize = 32;

#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_oblique_flat_roi(
    reader: &PackageReader,
    cache: &mut ProfileBrickCache,
    shape: RoiShape,
    fa: usize,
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
    let center = DVec3::from_array(shape.centroid());
    let h = shape.half_extents();
    let axes = shape.local_axes();
    let u_ax = (fa + 1) % 3;
    let v_ax = (fa + 2) % 3;
    let u = axes[u_ax];
    let v = axes[v_ax];
    let hu = h[u_ax];
    let hv = h[v_ax];
    if hu <= 1e-12 || hv <= 1e-12 {
        return Ok(empty_measurement(shape, spacing_um, unit_scale));
    }

    let step_u = effective_spacing_along(u, spacing_um);
    let step_v = effective_spacing_along(v, spacing_um);
    let mut nu_f = (2.0 * hu / step_u).max(1.0);
    let mut nv_f = (2.0 * hv / step_v).max(1.0);
    let prod = nu_f * nv_f;
    if !prod.is_finite() || prod > MAX_OBLIQUE_SAMPLES as f64 {
        let scale = if prod.is_finite() && prod > 0.0 {
            (MAX_OBLIQUE_SAMPLES as f64 / prod).sqrt()
        } else {
            1.0
        };
        nu_f = (nu_f * scale).max(1.0);
        nv_f = (nv_f * scale).max(1.0);
    }
    let mut nu = nu_f.round().max(1.0) as usize;
    let mut nv = nv_f.round().max(1.0) as usize;
    if nu.saturating_mul(nv) > MAX_OBLIQUE_SAMPLES {
        if nu >= nv {
            nu = (MAX_OBLIQUE_SAMPLES / nv.max(1)).max(1);
        } else {
            nv = (MAX_OBLIQUE_SAMPLES / nu.max(1)).max(1);
        }
    }

    let cell_u = (2.0 * hu) / nu as f64;
    let cell_v = (2.0 * hv) / nv as f64;
    let da_um2 = cell_u * cell_v;

    let mut samples = Vec::<f32>::new();
    let mut tile_j = 0usize;
    while tile_j < nv {
        let j_end = (tile_j + OBLIQUE_TILE).min(nv);
        let mut tile_i = 0usize;
        while tile_i < nu {
            if cancel.load(Ordering::Acquire) {
                return Err(AnnotationError::InvalidInput("measurement canceled".into()));
            }
            let i_end = (tile_i + OBLIQUE_TILE).min(nu);
            for j in tile_j..j_end {
                let sv = -hv + (j as f64 + 0.5) * cell_v;
                let nv2 = if is_ellipsoid {
                    let r = sv / hv;
                    r * r
                } else {
                    0.0
                };
                if is_ellipsoid && nv2 > 1.0 {
                    continue;
                }
                let row_p = center + v * sv;
                for i in tile_i..i_end {
                    let su = -hu + (i as f64 + 0.5) * cell_u;
                    if is_ellipsoid {
                        let ru = su / hu;
                        if ru * ru + nv2 > 1.0 {
                            continue;
                        }
                    }
                    let p = row_p + u * su;
                    if p.x < 0.0
                        || p.x > extent[0]
                        || p.y < 0.0
                        || p.y > extent[1]
                        || p.z < 0.0
                        || p.z > extent[2]
                    {
                        continue;
                    }
                    if let Some(val) = sample_trilinear_calibrated(
                        reader, cache, channel, t, dims, spacing_um, ch_info, p,
                    )? {
                        samples.push(val as f32);
                    }
                }
            }
            tile_i = i_end;
        }
        tile_j = j_end;
    }

    let mut shape_metrics = compute_roi_shape_metrics(shape, spacing_um, unit_scale);
    let da_scaled = da_um2 * unit_scale * unit_scale;
    shape_metrics.int_den_factor = da_scaled;
    let intensity = compute_continuous_stats_f32(&mut samples);
    let raw_int_den = if intensity.count == 0 {
        f64::NAN
    } else {
        intensity.count as f64 * intensity.mean
    };
    let int_den = if intensity.count == 0 {
        f64::NAN
    } else {
        intensity.count as f64 * da_scaled * intensity.mean
    };
    Ok(RoiMeasurement {
        intensity,
        shape: shape_metrics,
        int_den,
        raw_int_den,
    })
}
