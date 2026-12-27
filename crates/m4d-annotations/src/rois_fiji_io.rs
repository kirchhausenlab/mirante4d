use crate::error::AnnotationError;
use crate::roi_shape::RoiShape;
use crate::rois::RoiRecord;
use crate::rois_fiji::{
    FijiDatasetContext, FijiExportResult, FijiImportResult, decode_fiji_roi, encode_fiji_roi_xy,
    slice_rotated_3d_z,
};
use crate::rois_fiji_poly::encode_fiji_polygon_xy;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_ZIP_ENTRIES: usize = 50_000;
const MAX_ROI_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

pub fn import_fiji_path(
    path: &Path,
    ctx: FijiDatasetContext,
) -> Result<FijiImportResult, AnnotationError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "zip" {
        import_fiji_zip(path, ctx)
    } else {
        let bytes = std::fs::read(path).map_err(|e| AnnotationError::io(path, e))?;
        let fallback = path.file_stem().and_then(|s| s.to_str()).unwrap_or("ROI");
        let mut res = FijiImportResult::default();
        match decode_fiji_roi(&bytes, fallback, ctx) {
            Ok(Some(item)) => res.items.push(item),
            Ok(None) => res.skipped.push(fallback.to_string()),
            Err(err) => return Err(AnnotationError::InvalidInput(err)),
        }
        Ok(res)
    }
}

fn import_fiji_zip(
    path: &Path,
    ctx: FijiDatasetContext,
) -> Result<FijiImportResult, AnnotationError> {
    let file = File::open(path).map_err(|e| AnnotationError::io(path, e))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| AnnotationError::InvalidInput(format!("invalid zip archive: {e}")))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(AnnotationError::InvalidInput(format!(
            "zip archive exceeds {MAX_ZIP_ENTRIES} entries"
        )));
    }
    let mut res = FijiImportResult::default();
    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| AnnotationError::InvalidInput(format!("zip entry error: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().to_string();
        if raw_name.starts_with("__MACOSX/")
            || raw_name
                .rsplit('/')
                .next()
                .is_some_and(|f| f.starts_with("._"))
        {
            continue;
        }
        if !raw_name.to_ascii_lowercase().ends_with(".roi") {
            continue;
        }
        let mut limited = entry.take(MAX_ROI_BYTES + 1);
        let mut buf = Vec::new();
        limited
            .read_to_end(&mut buf)
            .map_err(|e| AnnotationError::io(path, e))?;
        if buf.len() as u64 > MAX_ROI_BYTES {
            res.skipped
                .push(format!("{raw_name} (exceeds 1 MiB limit)"));
            continue;
        }
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(AnnotationError::InvalidInput(
                "zip uncompressed ROI payload exceeds 64 MiB limit".into(),
            ));
        }
        let fallback = raw_name
            .rsplit('/')
            .next()
            .unwrap_or(&raw_name)
            .strip_suffix(".roi")
            .or_else(|| {
                raw_name
                    .rsplit('/')
                    .next()
                    .unwrap_or(&raw_name)
                    .strip_suffix(".ROI")
            })
            .unwrap_or(&raw_name);
        match decode_fiji_roi(&buf, fallback, ctx) {
            Ok(Some(item)) => res.items.push(item),
            Ok(None) => res.skipped.push(fallback.to_string()),
            Err(err) => res.skipped.push(format!("{fallback} ({err})")),
        }
    }
    Ok(res)
}

pub fn export_fiji_path(
    path: &Path,
    rois: &[RoiRecord],
    ctx: FijiDatasetContext,
) -> Result<FijiExportResult, AnnotationError> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut used_names = HashSet::new();
    let mut idx = 0usize;

    let sx = ctx.spacing_um[0];
    let sy = ctx.spacing_um[1];
    let sz = ctx.spacing_um[2];
    let nz = ctx.dims_xyz[2].max(1);
    let ext_z = f64::from(nz) * sz;

    for rec in rois {
        let norm = rec.shape.normalized();
        match norm {
            RoiShape::Line { p0, p1, .. } => {
                if (p1[2] - p0[2]).abs() > 1e-4 * sz {
                    skipped.push(format!("{} (tilted 3D line)", rec.name));
                    continue;
                }
                let z_idx = (p0[2] / sz).floor().clamp(0.0, (nz - 1) as f64) as u32;
                let data =
                    encode_fiji_roi_xy(&rec.name, norm, z_idx, rec.timepoint, rec.color_rgb, ctx)?;
                let entry_name = unique_entry_name(idx, &rec.name, z_idx, &mut used_names);
                idx += 1;
                entries.push((entry_name, data));
            }
            RoiShape::Box { .. } | RoiShape::Ellipsoid { .. } => {
                if norm.flat_local_axis().is_some() {
                    if norm.cardinal_world_normal_axis() != Some(2) {
                        skipped.push(format!("{} (non-XY/oblique plane ROI)", rec.name));
                        continue;
                    }
                    let center = norm.centroid();
                    let z_idx = (center[2] / sz).floor().clamp(0.0, (nz - 1) as f64) as u32;
                    let data = encode_fiji_roi_xy(
                        &rec.name,
                        norm,
                        z_idx,
                        rec.timepoint,
                        rec.color_rgb,
                        ctx,
                    )?;
                    let entry_name = unique_entry_name(idx, &rec.name, z_idx, &mut used_names);
                    idx += 1;
                    entries.push((entry_name, data));
                } else if norm.is_axis_aligned_box_frame() {
                    let (min, max) = norm.aabb();
                    let is_box = matches!(norm, RoiShape::Box { .. });
                    let mid_z = 0.5 * (min[2] + max[2]);
                    let rad_z = 0.5 * (max[2] - min[2]);
                    let mid_x = 0.5 * (min[0] + max[0]);
                    let mid_y = 0.5 * (min[1] + max[1]);
                    let rad_x = 0.5 * (max[0] - min[0]);
                    let rad_y = 0.5 * (max[1] - min[1]);
                    let z0 = ((min[2].clamp(0.0, ext_z) / sz) - 0.5).floor().max(0.0) as u32;
                    let z1 = ((max[2].clamp(0.0, ext_z) / sz) - 0.5)
                        .ceil()
                        .clamp(0.0, (nz - 1) as f64) as u32;
                    for z in z0..=z1 {
                        let cz = (f64::from(z) + 0.5) * sz;
                        let in_z = if (max[2] - ext_z).abs() <= 1e-12 {
                            cz >= min[2] && cz <= max[2]
                        } else {
                            cz >= min[2] && cz < max[2]
                        };
                        if !in_z {
                            continue;
                        }
                        let slice_shape = if is_box {
                            RoiShape::from_aabb_box([min[0], min[1], cz], [max[0], max[1], cz])
                        } else {
                            let dz = if rad_z > 0.0 {
                                (cz - mid_z) / rad_z
                            } else {
                                1.0
                            };
                            if dz.abs() >= 1.0 {
                                continue;
                            }
                            let scale = (1.0 - dz * dz).sqrt();
                            if scale <= 1e-6 {
                                continue;
                            }
                            RoiShape::from_aabb_ellipsoid(
                                [mid_x - rad_x * scale, mid_y - rad_y * scale, cz],
                                [mid_x + rad_x * scale, mid_y + rad_y * scale, cz],
                            )
                        };
                        let data = encode_fiji_roi_xy(
                            &format!("{}_z{}", rec.name, z + 1),
                            slice_shape,
                            z,
                            rec.timepoint,
                            rec.color_rgb,
                            ctx,
                        )?;
                        let entry_name = unique_entry_name(idx, &rec.name, z, &mut used_names);
                        idx += 1;
                        entries.push((entry_name, data));
                    }
                } else {
                    let (min, max) = norm.aabb();
                    let z0 = ((min[2].clamp(0.0, ext_z) / sz) - 0.5).floor().max(0.0) as u32;
                    let z1 = ((max[2].clamp(0.0, ext_z) / sz) - 0.5)
                        .ceil()
                        .clamp(0.0, (nz - 1) as f64) as u32;
                    for z in z0..=z1 {
                        let cz = (f64::from(z) + 0.5) * sz;
                        let pts = slice_rotated_3d_z(norm, cz, ctx);
                        if pts.len() < 3 {
                            continue;
                        }
                        let verts_px: Vec<(f64, f64)> =
                            pts.into_iter().map(|p| (p.x / sx, p.y / sy)).collect();
                        let data = encode_fiji_polygon_xy(
                            &verts_px,
                            z,
                            rec.timepoint,
                            rec.color_rgb,
                            &format!("{}_z{}", rec.name, z + 1),
                        )?;
                        let entry_name = unique_entry_name(idx, &rec.name, z, &mut used_names);
                        idx += 1;
                        entries.push((entry_name, data));
                    }
                }
            }
        }
    }

    if entries.is_empty() {
        return Ok(FijiExportResult {
            exported_entries: 0,
            skipped,
        });
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let target_path = if entries.len() > 1 && ext != "zip" {
        path.with_extension("zip")
    } else {
        path.to_path_buf()
    };

    if entries.len() == 1 && ext == "roi" {
        let mut f = File::create(&target_path).map_err(|e| AnnotationError::io(&target_path, e))?;
        f.write_all(&entries[0].1)
            .map_err(|e| AnnotationError::io(&target_path, e))?;
        f.sync_all()
            .map_err(|e| AnnotationError::io(&target_path, e))?;
    } else {
        let file = File::create(&target_path).map_err(|e| AnnotationError::io(&target_path, e))?;
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in &entries {
            writer
                .start_file(name, opts)
                .map_err(|e| AnnotationError::InvalidInput(format!("zip write error: {e}")))?;
            writer
                .write_all(data)
                .map_err(|e| AnnotationError::io(&target_path, e))?;
        }
        writer
            .finish()
            .map_err(|e| AnnotationError::InvalidInput(format!("zip finalize error: {e}")))?;
    }

    Ok(FijiExportResult {
        exported_entries: entries.len(),
        skipped,
    })
}

pub fn sanitize_entry_stem(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch == '/' || ch == '\\' || ch == ':' || ch.is_control() {
            out.push('_');
        } else {
            out.push(ch);
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c: char| c == ' ' || c == '.');
    if trimmed.is_empty() {
        "roi".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_entry_name(idx: usize, raw: &str, z_idx: u32, used: &mut HashSet<String>) -> String {
    let stem = sanitize_entry_stem(raw);
    let mut candidate = format!("{idx:04}_{stem}_z{:04}.roi", z_idx + 1);
    let mut bump = 1usize;
    while !used.insert(candidate.clone()) {
        candidate = format!("{idx:04}_{stem}_z{:04}_{bump}.roi", z_idx + 1);
        bump += 1;
    }
    candidate
}
