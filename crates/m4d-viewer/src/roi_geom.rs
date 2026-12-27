use glam::DVec3;
use m4d_annotations::{ALIGNED_AXIS_DOT_MIN, ActiveRoi, RoiRecord, RoiShape};
use m4d_render::{ClipBounds, OverlayLine, SlicePlane};
use std::f64::consts::TAU;

pub const DEFAULT_ACTIVE_ROI_COLOR: [f32; 3] = [1.0, 0.9, 0.2];

const OBB_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (1, 3),
    (3, 2),
    (2, 0),
    (4, 5),
    (5, 7),
    (7, 6),
    (6, 4),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

pub fn slice_axis_aligned_normal(plane: &SlicePlane) -> Option<usize> {
    let n = plane.normal().normalize_or_zero();
    for (axis, unit) in [DVec3::X, DVec3::Y, DVec3::Z].iter().enumerate() {
        if n.dot(*unit).abs() > ALIGNED_AXIS_DOT_MIN {
            return Some(axis);
        }
    }
    None
}

pub fn slice_voxel_index(plane: &SlicePlane, axis: usize, dims: [u32; 3], sp: [f64; 3]) -> u32 {
    let o = plane.origin_world.to_array()[axis];
    (o / sp[axis])
        .floor()
        .clamp(0.0, (dims[axis].saturating_sub(1)) as f64) as u32
}

pub fn roi_to_focus_bounds(shape: RoiShape, dims: [u32; 3], sp: [f64; 3]) -> ClipBounds {
    let ext = [
        (f64::from(dims[0]) * sp[0]).max(1e-9),
        (f64::from(dims[1]) * sp[1]).max(1e-9),
        (f64::from(dims[2]) * sp[2]).max(1e-9),
    ];
    let (mut mn, mut mx) = shape.aabb();
    for a in 0..3 {
        mn[a] = mn[a].clamp(0.0, ext[a]);
        mx[a] = mx[a].clamp(0.0, ext[a]);
        let min_span = sp[a].max(0.01 * ext[a]);
        if mx[a] - mn[a] < min_span {
            let c = 0.5 * (mn[a] + mx[a]);
            let half = 0.5 * min_span;
            mn[a] = (c - half).clamp(0.0, (ext[a] - min_span).max(0.0));
            mx[a] = (mn[a] + min_span).min(ext[a]);
        }
    }
    ClipBounds {
        min_norm: [
            (mn[0] / ext[0]).clamp(0.0, 1.0),
            (mn[1] / ext[1]).clamp(0.0, 1.0),
            (mn[2] / ext[2]).clamp(0.0, 1.0),
        ],
        max_norm: [
            (mx[0] / ext[0]).clamp(0.0, 1.0),
            (mx[1] / ext[1]).clamp(0.0, 1.0),
            (mx[2] / ext[2]).clamp(0.0, 1.0),
        ],
    }
    .clamped()
}

pub fn is_roi_visible_at_t(timepoint: Option<u32>, displayed_t: u32) -> bool {
    timepoint.is_none_or(|t| t == displayed_t)
}

pub fn roi_intersects_slice_plane(
    shape: RoiShape,
    plane: &SlicePlane,
    dims: [u32; 3],
    sp: [f64; 3],
) -> bool {
    let norm = shape.normalized();
    let n = plane.normal().normalize_or_zero();
    let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-9);
    let eps_plane = 0.5
        * sp.iter()
            .zip(n.to_array())
            .map(|(s, ni)| s * ni.abs())
            .sum::<f64>();
    let eps_tight = 1e-6 * min_sp;

    match norm {
        RoiShape::Line { p0, p1, .. } => {
            let da = (DVec3::from_array(p0) - plane.origin_world).dot(n);
            let db = (DVec3::from_array(p1) - plane.origin_world).dot(n);
            da.abs() <= eps_plane
                || db.abs() <= eps_plane
                || (da < 0.0 && db > 0.0)
                || (da > 0.0 && db < 0.0)
        }
        RoiShape::Box {
            center,
            half_extents,
            ..
        }
        | RoiShape::Ellipsoid {
            center,
            half_extents,
            ..
        } => {
            let axes = norm.local_axes();
            let c = DVec3::from_array(center);
            if let Some(fa) = norm.flat_local_axis()
                && axes[fa].dot(n).abs() > ALIGNED_AXIS_DOT_MIN
            {
                if let Some(wa) = norm.cardinal_world_normal_axis() {
                    let roi_iz = (center[wa] / sp[wa])
                        .floor()
                        .clamp(0.0, dims[wa].saturating_sub(1) as f64)
                        as u32;
                    return roi_iz == slice_voxel_index(plane, wa, dims, sp);
                }
                return (c - plane.origin_world).dot(n).abs() <= eps_plane;
            }
            let half_proj = if matches!(norm, RoiShape::Box { .. }) {
                (0..3).map(|k| axes[k].dot(n).abs() * half_extents[k]).sum()
            } else {
                (0..3)
                    .map(|k| {
                        let t = axes[k].dot(n) * half_extents[k];
                        t * t
                    })
                    .sum::<f64>()
                    .sqrt()
            };
            (c - plane.origin_world).dot(n).abs() <= half_proj + eps_tight
        }
    }
}

pub fn build_roi_overlay_lines_3d(
    active: Option<&ActiveRoi>,
    saved: &[RoiRecord],
    show_all: bool,
    displayed_t: u32,
) -> Vec<OverlayLine> {
    let mut lines = Vec::new();
    let linked_id = active.and_then(|a| a.linked_saved_id);
    if show_all {
        for rec in saved {
            if !rec.visible || !is_roi_visible_at_t(rec.timepoint, displayed_t) {
                continue;
            }
            if linked_id == Some(rec.id) {
                continue;
            }
            let col = [
                f32::from(rec.color_rgb[0]) / 255.0,
                f32::from(rec.color_rgb[1]) / 255.0,
                f32::from(rec.color_rgb[2]) / 255.0,
            ];
            push_shape_lines_3d(rec.shape, col, &mut lines);
        }
    }
    if let Some(act) = active
        && is_roi_visible_at_t(act.timepoint, displayed_t)
    {
        push_shape_lines_3d(act.shape, DEFAULT_ACTIVE_ROI_COLOR, &mut lines);
    }
    lines
}

pub fn push_shape_lines_3d(shape: RoiShape, color_srgb: [f32; 3], out: &mut Vec<OverlayLine>) {
    let norm = shape.normalized();
    match norm {
        RoiShape::Line { p0, p1, .. } => {
            out.push(OverlayLine {
                start_world: DVec3::from_array(p0),
                end_world: DVec3::from_array(p1),
                color_srgb,
            });
        }
        RoiShape::Box { .. } => {
            let corners = norm.obb_corners();
            if norm.flat_local_axis().is_some() {
                if corners.len() == 4 {
                    for i in 0..4 {
                        out.push(OverlayLine {
                            start_world: corners[i].1,
                            end_world: corners[(i + 1) % 4].1,
                            color_srgb,
                        });
                    }
                }
            } else if corners.len() == 8 {
                for &(a, b) in &OBB_EDGES {
                    out.push(OverlayLine {
                        start_world: corners[a].1,
                        end_world: corners[b].1,
                        color_srgb,
                    });
                }
            }
        }
        RoiShape::Ellipsoid {
            center,
            half_extents,
            ..
        } => {
            let c = DVec3::from_array(center);
            let axes = norm.local_axes();
            let segs = 32usize;
            let pairs: &[(usize, usize)] = match norm.flat_local_axis() {
                Some(0) => &[(1, 2)],
                Some(1) => &[(0, 2)],
                Some(2) => &[(0, 1)],
                _ => &[(0, 1), (0, 2), (1, 2)],
            };
            for &(u_ax, v_ax) in pairs {
                let u = axes[u_ax] * half_extents[u_ax];
                let v = axes[v_ax] * half_extents[v_ax];
                for i in 0..segs {
                    let a0 = TAU * (i as f64 / segs as f64);
                    let a1 = TAU * ((i + 1) as f64 / segs as f64);
                    out.push(OverlayLine {
                        start_world: c + u * a0.cos() + v * a0.sin(),
                        end_world: c + u * a1.cos() + v * a1.sin(),
                        color_srgb,
                    });
                }
            }
        }
    }
}

pub fn line_radial_dir_3d(p0: DVec3, p1: DVec3, cam_fwd: DVec3) -> DVec3 {
    let dir = (p1 - p0).normalize_or_zero();
    let cross = dir.cross(cam_fwd);
    if cross.length_squared() > 1e-6 {
        cross.normalize()
    } else {
        dir.any_orthonormal_vector()
    }
}

pub fn line_thickness_arrow_px(thickness_voxels: u32) -> f32 {
    let t = thickness_voxels.clamp(1, 256) as f32;
    18.0 + 62.0 * (t.ln() / 256.0f32.ln())
}

pub fn line_thickness_arrow_m(thickness_voxels: u32) -> f32 {
    let t = thickness_voxels.clamp(1, 256) as f32;
    0.03 + 0.07 * (t.ln() / 256.0f32.ln())
}

pub fn closest_param_on_ray_to_axis(
    ray_origin: DVec3,
    ray_dir: DVec3,
    axis_origin: DVec3,
    axis_dir: DVec3,
) -> Option<f64> {
    let w0 = axis_origin - ray_origin;
    let a = axis_dir.dot(axis_dir);
    let b = axis_dir.dot(ray_dir);
    let c = ray_dir.dot(ray_dir);
    let d = axis_dir.dot(w0);
    let e = ray_dir.dot(w0);
    let denom = a * c - b * b;
    if denom.abs() < 1e-9 {
        return None;
    }
    Some((b * e - c * d) / denom)
}

pub fn intersect_ray_with_plane(
    ray_origin: DVec3,
    ray_dir: DVec3,
    plane_origin: DVec3,
    plane_normal: DVec3,
) -> Option<DVec3> {
    let denom = ray_dir.dot(plane_normal);
    if denom.abs() < 1e-9 {
        return None;
    }
    let t = (plane_origin - ray_origin).dot(plane_normal) / denom;
    if t < 0.0 || !t.is_finite() {
        return None;
    }
    Some(ray_origin + ray_dir * t)
}

pub fn point_to_segment_dist_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-6 {
        return ((p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2)).sqrt();
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    let proj_x = a[0] + dx * t;
    let proj_y = a[1] + dy * t;
    ((p[0] - proj_x).powi(2) + (p[1] - proj_y).powi(2)).sqrt()
}

pub fn point_to_segment_dist_3d(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1e-12 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}
