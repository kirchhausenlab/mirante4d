use crate::background::BrickBackgroundMask;
use crate::error::PackagingError;
use crate::source::SourceDataset;
use m4d_format::IntensityType;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy)]
pub struct ChannelCalibration {
    pub source_min: f64,
    pub source_max: f64,
    pub observed_min: f64,
    pub observed_max: f64,
    pub quant_min: f64,
    pub quant_max: f64,
    pub identity: bool,
}

impl ChannelCalibration {
    pub fn quantize_u8(self, value: f32) -> u8 {
        if !value.is_finite() {
            return 0;
        }
        if self.identity {
            return value.round().clamp(0.0, 255.0) as u8;
        }
        let span = (self.quant_max - self.quant_min).max(1e-12);
        let t = ((f64::from(value) - self.quant_min) / span).clamp(0.0, 1.0);
        (t * 255.0).round() as u8
    }

    pub fn quantize_u16(self, value: f32) -> u16 {
        if !value.is_finite() {
            return 0;
        }
        if self.identity {
            return value.round().clamp(0.0, 65535.0) as u16;
        }
        let span = (self.quant_max - self.quant_min).max(1e-12);
        let t = ((f64::from(value) - self.quant_min) / span).clamp(0.0, 1.0);
        (t * 65535.0).round() as u16
    }
}

pub fn calibrate_channels(
    source: &SourceDataset,
    target_type: IntensityType,
    native_types: &[String],
    masks: &[Option<&BrickBackgroundMask>],
    cancel: &AtomicBool,
) -> Result<Vec<ChannelCalibration>, PackagingError> {
    let dims = source.dimensions_xyz();
    let nt = source.timepoint_count();
    let nc = source.channel_count();
    let [nx, ny, nz] = dims;

    let mut out = Vec::with_capacity(nc as usize);
    for c in 0..nc {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let mask = masks.get(c as usize).copied().flatten();
        let mask_active = mask.is_some_and(|m| !m.is_empty());
        let jobs: Vec<(u32, u32)> = (0..nt).flat_map(|t| (0..nz).map(move |z| (t, z))).collect();

        let reduced = jobs
            .par_iter()
            .try_fold(
                || (f64::INFINITY, f64::NEG_INFINITY, false),
                |(mut lo, mut hi, mut any), &(t, z)| -> Result<(f64, f64, bool), PackagingError> {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(PackagingError::Cancelled);
                    }
                    if let Some(m) = mask
                        && m.slab_all_masked(0, ny, z, z + 1)
                    {
                        return Ok((lo, hi, any));
                    }
                    let plane = source.read_plane_f32(t, c, z)?;
                    if !mask_active {
                        for &v in &plane {
                            if v.is_finite() {
                                let fv = f64::from(v);
                                if fv < lo {
                                    lo = fv;
                                }
                                if fv > hi {
                                    hi = fv;
                                }
                                any = true;
                            }
                        }
                    } else {
                        let m = mask.unwrap();
                        for y in 0..ny {
                            let row = &plane[(y * nx) as usize..((y + 1) * nx) as usize];
                            for (x, &v) in row.iter().enumerate() {
                                if !v.is_finite() || m.is_masked(x as u32, y, z) {
                                    continue;
                                }
                                let fv = f64::from(v);
                                if fv < lo {
                                    lo = fv;
                                }
                                if fv > hi {
                                    hi = fv;
                                }
                                any = true;
                            }
                        }
                    }
                    Ok((lo, hi, any))
                },
            )
            .try_reduce(
                || (f64::INFINITY, f64::NEG_INFINITY, false),
                |(lo1, hi1, a1), (lo2, hi2, a2)| Ok((lo1.min(lo2), hi1.max(hi2), a1 || a2)),
            )?;

        let (src_min, src_max) = if reduced.2 {
            (reduced.0, reduced.1)
        } else {
            (0.0, 1.0)
        };
        let native = native_types
            .get(c as usize)
            .map(String::as_str)
            .unwrap_or("");
        let identity = matches!(
            (native, target_type),
            ("u8" | "i8/u8", IntensityType::U8) | ("u16", IntensityType::U16)
        ) && src_min >= 0.0
            && src_max <= f64::from(target_type.max_value());

        let (q_min, q_max) = if identity {
            (0.0, f64::from(target_type.max_value()))
        } else if (src_max - src_min).abs() < 1e-12 {
            (src_min, src_min + 1.0)
        } else {
            (src_min, src_max)
        };

        out.push(ChannelCalibration {
            source_min: src_min,
            source_max: src_max,
            observed_min: src_min,
            observed_max: src_max,
            quant_min: q_min,
            quant_max: q_max,
            identity,
        });
    }
    Ok(out)
}
