use crate::error::AnnotationError;
use crate::roi_shape::{RoiShape, canonical_quat};
use glam::{DQuat, DVec2};
use std::f64::consts::FRAC_PI_2;

pub(crate) const MAGIC: &[u8; 4] = b"Iout";
pub(crate) const ROI_VERSION: i16 = 228;
pub(crate) const HEADER1_LEN: usize = 64;
pub(crate) const HEADER2_LEN: usize = 64;

pub(crate) const ROI_TYPE_POLYGON: u8 = 0;
pub(crate) const OPT_SPLINE_FIT: u16 = 0x0001;
pub(crate) const OPT_SUB_PIXEL_RESOLUTION: u16 = 0x0080;
pub(crate) const ELLIPSE_POLYGON_VERTS: usize = 64;

pub(crate) fn encode_fiji_polygon_xy(
    verts_px: &[(f64, f64)],
    z_idx: u32,
    timepoint: Option<u32>,
    color_rgb: [u8; 3],
    name: &str,
) -> Result<Vec<u8>, AnnotationError> {
    let n = verts_px.len();
    if n < 3 || n > usize::from(u16::MAX) {
        return Err(AnnotationError::InvalidInput(
            "polygon ROI requires 3..=65535 vertices".into(),
        ));
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in verts_px {
        if !x.is_finite() || !y.is_finite() {
            return Err(AnnotationError::InvalidInput(
                "polygon ROI vertices must be finite".into(),
            ));
        }
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let left = clamp_i16(min_x.floor());
    let top = clamp_i16(min_y.floor());
    let right = clamp_i16(max_x.ceil());
    let bottom = clamp_i16(max_y.ceil());

    let name_utf16: Vec<u16> = name.encode_utf16().collect();
    let header2_offset = HEADER1_LEN + 12 * n;
    let name_offset = header2_offset + HEADER2_LEN;
    let total_len = name_offset + name_utf16.len() * 2;
    let mut buf = vec![0u8; total_len];

    buf[0..4].copy_from_slice(MAGIC);
    write_i16_be(&mut buf, 4, ROI_VERSION);
    buf[6] = ROI_TYPE_POLYGON;
    write_i16_be(&mut buf, 8, top);
    write_i16_be(&mut buf, 10, left);
    write_i16_be(&mut buf, 12, bottom);
    write_i16_be(&mut buf, 14, right);
    write_u16_be(&mut buf, 16, n as u16);
    write_i16_be(&mut buf, 34, 1);

    let argb = 0xFF00_0000u32
        | (u32::from(color_rgb[0]) << 16)
        | (u32::from(color_rgb[1]) << 8)
        | u32::from(color_rgb[2]);
    write_u32_be(&mut buf, 40, argb);
    write_u16_be(&mut buf, 50, OPT_SUB_PIXEL_RESOLUTION);
    write_u32_be(&mut buf, 56, z_idx.saturating_add(1));
    write_u32_be(&mut buf, 60, header2_offset as u32);

    let x_i16_base = HEADER1_LEN;
    let y_i16_base = HEADER1_LEN + 2 * n;
    let x_f32_base = HEADER1_LEN + 4 * n;
    let y_f32_base = HEADER1_LEN + 8 * n;
    let left_f = f64::from(left);
    let top_f = f64::from(top);
    for (i, &(x, y)) in verts_px.iter().enumerate() {
        let xi = (x.round() - left_f).clamp(0.0, f64::from(i16::MAX)) as i16;
        let yi = (y.round() - top_f).clamp(0.0, f64::from(i16::MAX)) as i16;
        write_i16_be(&mut buf, x_i16_base + i * 2, xi);
        write_i16_be(&mut buf, y_i16_base + i * 2, yi);
        write_f32_be(&mut buf, x_f32_base + i * 4, x as f32);
        write_f32_be(&mut buf, y_f32_base + i * 4, y as f32);
    }

    write_u32_be(&mut buf, header2_offset + 4, 0);
    write_u32_be(&mut buf, header2_offset + 8, z_idx.saturating_add(1));
    write_u32_be(
        &mut buf,
        header2_offset + 12,
        timepoint.map_or(0, |t| t.saturating_add(1)),
    );
    write_u32_be(&mut buf, header2_offset + 16, name_offset as u32);
    write_u32_be(&mut buf, header2_offset + 20, name_utf16.len() as u32);
    write_f32_be(&mut buf, header2_offset + 36, 1.0);
    for (i, &code) in name_utf16.iter().enumerate() {
        write_u16_be(&mut buf, name_offset + i * 2, code);
    }
    Ok(buf)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_fiji_polygon(
    bytes: &[u8],
    version: i16,
    top: i16,
    left: i16,
    subtype: i16,
    shape_roi_size: i32,
    options: u16,
    z_um: f64,
    sx: f64,
    sy: f64,
    ext: [f64; 3],
) -> Result<Option<RoiShape>, String> {
    if subtype != 0 || shape_roi_size != 0 || (options & OPT_SPLINE_FIT) != 0 {
        return Ok(None);
    }
    let n = usize::from(read_u16_be(bytes, 16));
    if n != 4 {
        return Ok(None);
    }
    if bytes.len() < HEADER1_LEN + 4 * n {
        return Ok(None);
    }
    let use_subpixel =
        version >= 222 && (options & OPT_SUB_PIXEL_RESOLUTION) != 0 && bytes.len() >= 64 + 12 * n;

    let mut pts = [DVec2::ZERO; 4];
    for (i, pt) in pts.iter_mut().enumerate() {
        let (x, y) = if use_subpixel {
            (
                f64::from(read_f32_be(bytes, HEADER1_LEN + 4 * n + i * 4)),
                f64::from(read_f32_be(bytes, HEADER1_LEN + 8 * n + i * 4)),
            )
        } else {
            (
                f64::from(left) + f64::from(read_i16_be(bytes, HEADER1_LEN + i * 2)),
                f64::from(top) + f64::from(read_i16_be(bytes, HEADER1_LEN + 2 * n + i * 2)),
            )
        };
        if !x.is_finite() || !y.is_finite() {
            return Err("non-finite polygon ROI coordinates".into());
        }
        *pt = DVec2::new(x * sx, y * sy);
    }

    let edges = [
        pts[1] - pts[0],
        pts[2] - pts[1],
        pts[3] - pts[2],
        pts[0] - pts[3],
    ];
    let lens = [
        edges[0].length(),
        edges[1].length(),
        edges[2].length(),
        edges[3].length(),
    ];
    if lens.iter().any(|&l| !l.is_finite() || l <= 1e-6) {
        return Ok(None);
    }
    let dirs = [
        edges[0] / lens[0],
        edges[1] / lens[1],
        edges[2] / lens[2],
        edges[3] / lens[3],
    ];
    for i in 0..4 {
        let dot = dirs[i].dot(dirs[(i + 1) % 4]);
        if !dot.is_finite() || dot.abs() > 0.02 {
            return Ok(None);
        }
    }
    if dirs[0].dot(dirs[2]) > -0.98 || dirs[1].dot(dirs[3]) > -0.98 {
        return Ok(None);
    }
    let diff02 = (lens[0] - lens[2]).abs() / lens[0].max(lens[2]);
    let diff13 = (lens[1] - lens[3]).abs() / lens[1].max(lens[3]);
    if diff02 > 0.01 || diff13 > 0.01 {
        return Ok(None);
    }

    let u = dirs[0];
    let hu = 0.25 * (lens[0] + lens[2]);
    let hv = 0.25 * (lens[1] + lens[3]);
    let center = 0.25 * (pts[0] + pts[1] + pts[2] + pts[3]);
    let mut angle = u.y.atan2(u.x);
    let snapped = (angle / FRAC_PI_2).round() * FRAC_PI_2;
    if (angle - snapped).abs() < 1e-4 {
        angle = snapped;
    }
    let shape = RoiShape::Box {
        center: [
            center.x.clamp(0.0, ext[0]),
            center.y.clamp(0.0, ext[1]),
            z_um.clamp(0.0, ext[2]),
        ],
        half_extents: [hu, hv, 0.0],
        rotation: canonical_quat(DQuat::from_rotation_z(angle).to_array()),
    };
    if !shape.is_valid_shape() {
        return Ok(None);
    }
    Ok(Some(shape.normalized()))
}

pub(crate) fn clamp_i16(v: f64) -> i16 {
    if !v.is_finite() {
        0
    } else {
        v.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
    }
}

pub(crate) fn read_i16_be(b: &[u8], off: usize) -> i16 {
    i16::from_be_bytes([b[off], b[off + 1]])
}

pub(crate) fn read_u16_be(b: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([b[off], b[off + 1]])
}

pub(crate) fn read_i32_be(b: &[u8], off: usize) -> i32 {
    i32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub(crate) fn read_u32_be(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub(crate) fn read_f32_be(b: &[u8], off: usize) -> f32 {
    f32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub(crate) fn write_i16_be(b: &mut [u8], off: usize, v: i16) {
    b[off..off + 2].copy_from_slice(&v.to_be_bytes());
}

pub(crate) fn write_u16_be(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_be_bytes());
}

pub(crate) fn write_u32_be(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_be_bytes());
}

pub(crate) fn write_f32_be(b: &mut [u8], off: usize, v: f32) {
    b[off..off + 4].copy_from_slice(&v.to_be_bytes());
}
