use crate::error::AnnotationError;
use crate::roi_shape::{
    MAX_LINE_THICKNESS_VOXELS, RoiShape, intersect_obb_with_plane_world,
    intersect_oriented_ellipsoid_with_plane_world,
};
pub use crate::rois_fiji_io::{export_fiji_path, import_fiji_path, sanitize_entry_stem};
use crate::rois_fiji_poly::{
    ELLIPSE_POLYGON_VERTS, HEADER1_LEN, HEADER2_LEN, MAGIC, OPT_SUB_PIXEL_RESOLUTION,
    ROI_TYPE_POLYGON, ROI_VERSION, clamp_i16, decode_fiji_polygon, encode_fiji_polygon_xy,
    read_f32_be, read_i16_be, read_i32_be, read_u16_be, read_u32_be, write_f32_be, write_i16_be,
    write_u16_be, write_u32_be,
};
use glam::DVec3;
use std::f64::consts::TAU;

const ROI_TYPE_RECT: u8 = 1;
const ROI_TYPE_OVAL: u8 = 2;
const ROI_TYPE_LINE: u8 = 3;

#[derive(Debug, Clone)]
pub struct FijiImportItem {
    pub name: String,
    pub shape: RoiShape,
    pub timepoint: Option<u32>,
    pub color_rgb: Option<[u8; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct FijiImportResult {
    pub items: Vec<FijiImportItem>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FijiExportResult {
    pub exported_entries: usize,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct FijiDatasetContext {
    pub dims_xyz: [u32; 3],
    pub spacing_um: [f64; 3],
    pub timepoint_count: u32,
    pub default_z: u32,
}

impl FijiDatasetContext {
    fn extent_um(self) -> [f64; 3] {
        [
            f64::from(self.dims_xyz[0]) * self.spacing_um[0],
            f64::from(self.dims_xyz[1]) * self.spacing_um[1],
            f64::from(self.dims_xyz[2]) * self.spacing_um[2],
        ]
    }
}

pub fn decode_fiji_roi(
    bytes: &[u8],
    fallback_name: &str,
    ctx: FijiDatasetContext,
) -> Result<Option<FijiImportItem>, String> {
    if bytes.len() < HEADER1_LEN {
        return Err("ROI file smaller than 64-byte header".into());
    }
    if &bytes[0..4] != MAGIC {
        return Err("invalid ImageJ ROI magic header".into());
    }
    let version = read_i16_be(bytes, 4);
    let roi_type = bytes[6];
    let top = read_i16_be(bytes, 8);
    let left = read_i16_be(bytes, 10);
    let bottom = read_i16_be(bytes, 12);
    let right = read_i16_be(bytes, 14);
    let stroke_width_h1 = read_i16_be(bytes, 34);
    let shape_roi_size = read_i32_be(bytes, 36);
    let stroke_color_argb = read_u32_be(bytes, 40);
    let subtype = read_i16_be(bytes, 48);
    let options = read_u16_be(bytes, 50);
    let header1_position = read_u32_be(bytes, 56);
    let header2_offset = read_u32_be(bytes, 60) as usize;

    let mut name = fallback_name.to_string();
    let mut z_pos = 0u32;
    let mut t_pos = 0u32;
    let mut float_stroke_width = 0.0f32;

    if header2_offset >= HEADER1_LEN && header2_offset.saturating_add(HEADER2_LEN) <= bytes.len() {
        z_pos = read_u32_be(bytes, header2_offset + 8);
        t_pos = read_u32_be(bytes, header2_offset + 12);
        let name_offset = read_u32_be(bytes, header2_offset + 16) as usize;
        let name_len = read_u32_be(bytes, header2_offset + 20) as usize;
        float_stroke_width = read_f32_be(bytes, header2_offset + 36);

        if name_len > 0
            && name_offset >= HEADER1_LEN
            && let Some(byte_len) = name_len.checked_mul(2)
            && let Some(end) = name_offset.checked_add(byte_len)
            && end <= bytes.len()
        {
            let mut u16s = Vec::with_capacity(name_len);
            for i in 0..name_len {
                u16s.push(read_u16_be(bytes, name_offset + i * 2));
            }
            let decoded = String::from_utf16_lossy(&u16s);
            let trimmed = decoded.trim_matches('\0').trim();
            if !trimmed.is_empty() {
                name = trimmed.to_string();
            }
        }
    }

    let z_raw = if z_pos > 0 { z_pos } else { header1_position };
    let z_idx = if z_raw == 0 {
        ctx.default_z.min(ctx.dims_xyz[2].saturating_sub(1))
    } else {
        (z_raw - 1).min(ctx.dims_xyz[2].saturating_sub(1))
    };
    let z_um = (f64::from(z_idx) + 0.5) * ctx.spacing_um[2];

    let timepoint = if t_pos == 0 || ctx.timepoint_count <= 1 {
        None
    } else {
        Some((t_pos - 1).min(ctx.timepoint_count - 1))
    };

    let color_rgb = if stroke_color_argb == 0 {
        None
    } else {
        Some([
            ((stroke_color_argb >> 16) & 0xFF) as u8,
            ((stroke_color_argb >> 8) & 0xFF) as u8,
            (stroke_color_argb & 0xFF) as u8,
        ])
    };

    let sx = ctx.spacing_um[0];
    let sy = ctx.spacing_um[1];
    let ext = ctx.extent_um();

    let shape = match roi_type {
        ROI_TYPE_POLYGON => {
            match decode_fiji_polygon(
                bytes,
                version,
                top,
                left,
                subtype,
                shape_roi_size,
                options,
                z_um,
                sx,
                sy,
                ext,
            )? {
                Some(s) => s,
                None => return Ok(None),
            }
        }
        ROI_TYPE_RECT | ROI_TYPE_OVAL => {
            if roi_type == ROI_TYPE_RECT && (shape_roi_size > 0 || subtype != 0) {
                return Ok(None);
            }
            let use_subpixel = version >= 223 && (options & OPT_SUB_PIXEL_RESOLUTION) != 0;
            let (xd, yd, wd, hd) = if use_subpixel {
                (
                    f64::from(read_f32_be(bytes, 18)),
                    f64::from(read_f32_be(bytes, 22)),
                    f64::from(read_f32_be(bytes, 26)),
                    f64::from(read_f32_be(bytes, 30)),
                )
            } else {
                (
                    f64::from(left),
                    f64::from(top),
                    f64::from(right - left),
                    f64::from(bottom - top),
                )
            };
            if !xd.is_finite() || !yd.is_finite() || !wd.is_finite() || !hd.is_finite() {
                return Err("non-finite ROI bounds".into());
            }
            if wd <= 0.0 || hd <= 0.0 {
                return Ok(None);
            }
            let min_x = (xd * sx).clamp(0.0, ext[0]);
            let min_y = (yd * sy).clamp(0.0, ext[1]);
            let max_x = ((xd + wd) * sx).clamp(0.0, ext[0]);
            let max_y = ((yd + hd) * sy).clamp(0.0, ext[1]);
            if (max_x - min_x) <= 0.0 || (max_y - min_y) <= 0.0 {
                return Ok(None);
            }
            let min = [min_x, min_y, z_um];
            let max = [max_x, max_y, z_um];
            let candidate = if roi_type == ROI_TYPE_RECT {
                RoiShape::from_aabb_box(min, max)
            } else {
                RoiShape::from_aabb_ellipsoid(min, max)
            };
            if !candidate.is_valid_shape() {
                return Ok(None);
            }
            candidate
        }
        ROI_TYPE_LINE => {
            let x1 = f64::from(read_f32_be(bytes, 18));
            let y1 = f64::from(read_f32_be(bytes, 22));
            let x2 = f64::from(read_f32_be(bytes, 26));
            let y2 = f64::from(read_f32_be(bytes, 30));
            if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
                return Err("non-finite Line ROI coordinates".into());
            }
            let width_f = if float_stroke_width.is_finite() && float_stroke_width > 0.0 {
                float_stroke_width
            } else {
                f32::from(stroke_width_h1.max(0))
            };
            let thickness_voxels = if width_f <= 0.0 {
                1
            } else {
                (width_f.round() as u32).clamp(1, MAX_LINE_THICKNESS_VOXELS)
            };
            let p0 = [
                ((x1 + 0.5) * sx).clamp(0.0, ext[0]),
                ((y1 + 0.5) * sy).clamp(0.0, ext[1]),
                z_um,
            ];
            let p1 = [
                ((x2 + 0.5) * sx).clamp(0.0, ext[0]),
                ((y2 + 0.5) * sy).clamp(0.0, ext[1]),
                z_um,
            ];
            RoiShape::Line {
                p0,
                p1,
                thickness_voxels,
            }
        }
        _ => return Ok(None),
    };

    Ok(Some(FijiImportItem {
        name,
        shape,
        timepoint,
        color_rgb,
    }))
}

pub fn encode_fiji_roi_xy(
    name: &str,
    shape: RoiShape,
    z_idx: u32,
    timepoint: Option<u32>,
    color_rgb: [u8; 3],
    ctx: FijiDatasetContext,
) -> Result<Vec<u8>, AnnotationError> {
    let sx = ctx.spacing_um[0];
    let sy = ctx.spacing_um[1];
    let norm = shape.normalized();

    if matches!(norm, RoiShape::Box { .. } | RoiShape::Ellipsoid { .. })
        && !norm.is_axis_aligned_box_frame()
    {
        let verts_px = rotated_xy_polygon_verts(norm, z_idx, ctx)?;
        return encode_fiji_polygon_xy(&verts_px, z_idx, timepoint, color_rgb, name);
    }

    let name_utf16: Vec<u16> = name.encode_utf16().collect();
    let header2_offset = HEADER1_LEN;
    let name_offset = header2_offset + HEADER2_LEN;
    let total_len = name_offset + name_utf16.len() * 2;
    let mut buf = vec![0u8; total_len];

    buf[0..4].copy_from_slice(MAGIC);
    write_i16_be(&mut buf, 4, ROI_VERSION);
    let mut options = 0u16;

    match norm {
        RoiShape::Box { .. } | RoiShape::Ellipsoid { .. } => {
            let (min, max) = norm.aabb();
            let is_rect = matches!(norm, RoiShape::Box { .. });
            buf[6] = if is_rect {
                ROI_TYPE_RECT
            } else {
                ROI_TYPE_OVAL
            };
            let xd = min[0] / sx;
            let yd = min[1] / sy;
            let wd = (max[0] - min[0]) / sx;
            let hd = (max[1] - min[1]) / sy;
            write_i16_be(&mut buf, 8, clamp_i16(yd.round()));
            write_i16_be(&mut buf, 10, clamp_i16(xd.round()));
            write_i16_be(&mut buf, 12, clamp_i16((yd + hd).round()));
            write_i16_be(&mut buf, 14, clamp_i16((xd + wd).round()));

            let non_int = (xd - xd.round()).abs() > 1e-4
                || (yd - yd.round()).abs() > 1e-4
                || (wd - wd.round()).abs() > 1e-4
                || (hd - hd.round()).abs() > 1e-4;
            let big = xd.abs() > f64::from(i16::MAX)
                || yd.abs() > f64::from(i16::MAX)
                || (xd + wd).abs() > f64::from(i16::MAX)
                || (yd + hd).abs() > f64::from(i16::MAX);
            if non_int || big {
                options |= OPT_SUB_PIXEL_RESOLUTION;
                write_f32_be(&mut buf, 18, xd as f32);
                write_f32_be(&mut buf, 22, yd as f32);
                write_f32_be(&mut buf, 26, wd as f32);
                write_f32_be(&mut buf, 30, hd as f32);
            }
            write_i16_be(&mut buf, 34, 1);
            write_f32_be(&mut buf, header2_offset + 36, 1.0);
        }
        RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } => {
            buf[6] = ROI_TYPE_LINE;
            let x1 = p0[0] / sx - 0.5;
            let y1 = p0[1] / sy - 0.5;
            let x2 = p1[0] / sx - 0.5;
            let y2 = p1[1] / sy - 0.5;
            let min_x = x1.min(x2);
            let max_x = x1.max(x2);
            let min_y = y1.min(y2);
            let max_y = y1.max(y2);
            write_i16_be(&mut buf, 8, clamp_i16((min_y + 0.5).floor()));
            write_i16_be(&mut buf, 10, clamp_i16((min_x + 0.5).floor()));
            write_i16_be(&mut buf, 12, clamp_i16((max_y + 1.5).floor()));
            write_i16_be(&mut buf, 14, clamp_i16((max_x + 1.5).floor()));
            write_f32_be(&mut buf, 18, x1 as f32);
            write_f32_be(&mut buf, 22, y1 as f32);
            write_f32_be(&mut buf, 26, x2 as f32);
            write_f32_be(&mut buf, 30, y2 as f32);
            let tw = thickness_voxels.clamp(1, MAX_LINE_THICKNESS_VOXELS);
            write_i16_be(&mut buf, 34, tw.min(i16::MAX as u32) as i16);
            write_f32_be(&mut buf, header2_offset + 36, tw as f32);
        }
    }

    let argb = 0xFF00_0000u32
        | (u32::from(color_rgb[0]) << 16)
        | (u32::from(color_rgb[1]) << 8)
        | u32::from(color_rgb[2]);
    write_u32_be(&mut buf, 40, argb);
    write_u16_be(&mut buf, 50, options);
    write_u32_be(&mut buf, 56, z_idx.saturating_add(1));
    write_u32_be(&mut buf, 60, header2_offset as u32);

    write_u32_be(&mut buf, header2_offset + 4, 0);
    write_u32_be(&mut buf, header2_offset + 8, z_idx.saturating_add(1));
    write_u32_be(
        &mut buf,
        header2_offset + 12,
        timepoint.map_or(0, |t| t.saturating_add(1)),
    );
    write_u32_be(&mut buf, header2_offset + 16, name_offset as u32);
    write_u32_be(&mut buf, header2_offset + 20, name_utf16.len() as u32);
    for (i, &code) in name_utf16.iter().enumerate() {
        write_u16_be(&mut buf, name_offset + i * 2, code);
    }

    Ok(buf)
}

fn rotated_xy_polygon_verts(
    norm: RoiShape,
    z_idx: u32,
    ctx: FijiDatasetContext,
) -> Result<Vec<(f64, f64)>, AnnotationError> {
    let sx = ctx.spacing_um[0];
    let sy = ctx.spacing_um[1];
    let sz = ctx.spacing_um[2];
    if let Some(fa) = norm.flat_local_axis() {
        if norm.cardinal_world_normal_axis() != Some(2) {
            return Err(AnnotationError::InvalidInput(
                "rotated flat ROI must lie in XY plane for Fiji export".into(),
            ));
        }
        if matches!(norm, RoiShape::Box { .. }) {
            return Ok(norm
                .obb_corners()
                .into_iter()
                .map(|(_, p)| (p.x / sx, p.y / sy))
                .collect());
        }
        let u_ax = (fa + 1) % 3;
        let v_ax = (fa + 2) % 3;
        let axes = norm.local_axes();
        let h = norm.half_extents();
        let c = DVec3::from_array(norm.centroid());
        let mut verts = Vec::with_capacity(ELLIPSE_POLYGON_VERTS);
        for i in 0..ELLIPSE_POLYGON_VERTS {
            let ang = TAU * (i as f64 / ELLIPSE_POLYGON_VERTS as f64);
            let p = c + axes[u_ax] * (h[u_ax] * ang.cos()) + axes[v_ax] * (h[v_ax] * ang.sin());
            verts.push((p.x / sx, p.y / sy));
        }
        return Ok(verts);
    }

    let cz = (f64::from(z_idx) + 0.5) * sz;
    let pts = slice_rotated_3d_z(norm, cz, ctx);
    if pts.len() < 3 {
        return Err(AnnotationError::InvalidInput(
            "rotated 3D ROI does not intersect requested Z slice".into(),
        ));
    }
    Ok(pts.into_iter().map(|p| (p.x / sx, p.y / sy)).collect())
}

pub(crate) fn slice_rotated_3d_z(norm: RoiShape, cz: f64, ctx: FijiDatasetContext) -> Vec<DVec3> {
    let min_sp = ctx.spacing_um[0]
        .min(ctx.spacing_um[1])
        .min(ctx.spacing_um[2])
        .max(1e-9);
    let center = DVec3::from_array(norm.centroid());
    let h = norm.half_extents();
    let q = norm.quat();
    let origin = DVec3::new(0.0, 0.0, cz);
    if matches!(norm, RoiShape::Box { .. }) {
        intersect_obb_with_plane_world(
            center,
            h,
            q,
            origin,
            DVec3::X,
            DVec3::Y,
            DVec3::Z,
            1e-6 * min_sp,
        )
    } else {
        intersect_oriented_ellipsoid_with_plane_world(
            center,
            h,
            q,
            origin,
            DVec3::X,
            DVec3::Y,
            ELLIPSE_POLYGON_VERTS,
        )
        .unwrap_or_default()
    }
}
