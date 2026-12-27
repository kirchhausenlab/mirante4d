use crate::roi_geom_transform::rebuild_oriented;
pub use crate::roi_geom_transform::{
    clamp_roi_translation, clamp_roi_translation_in_plane, rotate_roi_around_axis,
};
use glam::{DMat3, DQuat, DVec3};
use m4d_annotations::{
    ALIGNED_AXIS_DOT_MIN, RoiShape, canonical_quat, effective_spacing_along,
    is_local_axis_singleton,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoiDrawKind {
    Line,
    Box,
    Ellipsoid,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoiPlaneBasis {
    Free3D,
    SlicePlane {
        origin: DVec3,
        u_axis: DVec3,
        v_axis: DVec3,
        normal: DVec3,
    },
}

pub fn snap_flat_coord(coord: f64, sp: f64, dim: u32) -> f64 {
    let iz = (coord / sp)
        .floor()
        .clamp(0.0, dim.saturating_sub(1) as f64);
    (iz + 0.5) * sp
}

pub fn is_aabb_inside_extent(shape: RoiShape, ext: [f64; 3]) -> bool {
    let (mn, mx) = shape.aabb();
    (0..3).all(|a| mn[a] >= -1e-9 && mx[a] <= ext[a] + 1e-9)
}

pub fn snap_center_to_extent(c: DVec3, ext: [f64; 3]) -> DVec3 {
    let mut out = c.to_array();
    for a in 0..3 {
        if out[a] < 0.0 && out[a] >= -1e-11 {
            out[a] = 0.0;
        } else if out[a] > ext[a] && out[a] <= ext[a] + 1e-11 {
            out[a] = ext[a];
        }
    }
    DVec3::from_array(out)
}

pub fn ray_slab_interval(origin: DVec3, dir: DVec3, ext: [f64; 3]) -> Option<(f64, f64)> {
    let mut t_min = f64::NEG_INFINITY;
    let mut t_max = f64::INFINITY;
    let o = origin.to_array();
    let d = dir.to_array();
    for a in 0..3 {
        if d[a].abs() <= 1e-12 {
            if o[a] < -1e-9 || o[a] > ext[a] + 1e-9 {
                return None;
            }
        } else {
            let t0 = -o[a] / d[a];
            let t1 = (ext[a] - o[a]) / d[a];
            let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
            t_min = t_min.max(lo);
            t_max = t_max.min(hi);
        }
    }
    if t_min > t_max + 1e-12 {
        return None;
    }
    if t_min > t_max {
        let mid = 0.5 * (t_min + t_max);
        return Some((mid, mid));
    }
    Some((t_min, t_max))
}

pub fn build_roi_shape_from_points(
    kind: RoiDrawKind,
    p0: DVec3,
    p1: DVec3,
    basis: RoiPlaneBasis,
    dims: [u32; 3],
    sp: [f64; 3],
) -> Option<RoiShape> {
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    if kind == RoiDrawKind::Line {
        let c0 = [
            p0.x.clamp(0.0, ext[0]),
            p0.y.clamp(0.0, ext[1]),
            p0.z.clamp(0.0, ext[2]),
        ];
        let c1 = [
            p1.x.clamp(0.0, ext[0]),
            p1.y.clamp(0.0, ext[1]),
            p1.z.clamp(0.0, ext[2]),
        ];
        let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-9);
        if DVec3::from_array(c0).distance(DVec3::from_array(c1)) < 1e-6 * min_sp {
            return None;
        }
        return Some(RoiShape::Line {
            p0: c0,
            p1: c1,
            thickness_voxels: m4d_annotations::MIN_LINE_THICKNESS_VOXELS,
        });
    }

    if (0..3).filter(|&a| dims[a] <= 1).count() > 1 {
        return None;
    }

    let (origin, u_axis, v_axis, normal) = match basis {
        RoiPlaneBasis::Free3D => {
            return build_aabb_roi_from_points(kind, p0, p1, None, dims, sp);
        }
        RoiPlaneBasis::SlicePlane {
            origin,
            u_axis,
            v_axis,
            normal,
        } => (origin, u_axis, v_axis, normal),
    };

    let u = u_axis.normalize_or_zero();
    let v_raw = v_axis - u * v_axis.dot(u);
    let v = v_raw.normalize_or_zero();
    let n = u.cross(v).normalize_or_zero();
    if u.length_squared() < 0.5 || v.length_squared() < 0.5 || n.length_squared() < 0.5 {
        let _ = normal;
        return None;
    }

    let card_n = (0..3).find(|&a| n[a].abs() > ALIGNED_AXIS_DOT_MIN);
    let card_u = (0..3).find(|&a| u[a].abs() > ALIGNED_AXIS_DOT_MIN);
    let singleton = (0..3).find(|&a| dims[a] <= 1);

    if singleton.is_some_and(|sa| card_n != Some(sa)) {
        return build_aabb_roi_from_points(kind, p0, p1, card_n, dims, sp);
    }

    let mut q0 = p0 - n * (p0 - origin).dot(n);
    let mut q1 = p1 - n * (p1 - origin).dot(n);

    if card_n.is_some() && card_u.is_some() {
        return build_aabb_roi_from_points(kind, q0, q1, card_n, dims, sp);
    }

    if let Some(wa) = card_n {
        let snapped = snap_flat_coord(origin.to_array()[wa], sp[wa], dims[wa]);
        let mut a0 = q0.to_array();
        let mut a1 = q1.to_array();
        a0[wa] = snapped;
        a1[wa] = snapped;
        q0 = DVec3::from_array(a0);
        q1 = DVec3::from_array(a1);
    }

    let in_ext = |p: DVec3| {
        p.x >= -1e-9
            && p.y >= -1e-9
            && p.z >= -1e-9
            && p.x <= ext[0] + 1e-9
            && p.y <= ext[1] + 1e-9
            && p.z <= ext[2] + 1e-9
    };
    let c_prop = 0.5 * (q0 + q1);
    if !in_ext(c_prop) {
        if in_ext(q0) {
            let (_, t_max) = ray_slab_interval(q0, c_prop - q0, ext)?;
            let t = t_max.clamp(0.0, 1.0);
            q1 = q0.lerp(q1, t);
        } else if in_ext(q1) {
            let (_, t_max) = ray_slab_interval(q1, c_prop - q1, ext)?;
            let t = t_max.clamp(0.0, 1.0);
            q0 = q1.lerp(q0, t);
        } else {
            let (t0, t1) = ray_slab_interval(q0, q1 - q0, ext)?;
            let lo = t0.max(0.0);
            let hi = t1.min(1.0);
            if lo > hi {
                return None;
            }
            let next0 = q0.lerp(q1, lo);
            let next1 = q0.lerp(q1, hi);
            q0 = next0;
            q1 = next1;
        }
    }

    let du = (q1 - q0).dot(u).abs();
    let dv = (q1 - q0).dot(v).abs();
    if du < effective_spacing_along(u, sp) || dv < effective_spacing_along(v, sp) {
        return None;
    }
    let max_h = DVec3::from_array(ext).length();
    let hu = (0.5 * du).min(max_h);
    let hv = (0.5 * dv).min(max_h);
    let center = snap_center_to_extent(0.5 * (q0 + q1), ext).to_array();

    let (cols, half_extents) = match card_n {
        Some(2) => {
            if n.z >= 0.0 {
                (DMat3::from_cols(u, v, n), [hu, hv, 0.0])
            } else {
                (DMat3::from_cols(-u, v, -n), [hu, hv, 0.0])
            }
        }
        Some(1) => {
            if n.y >= 0.0 {
                (DMat3::from_cols(v, n, u), [hv, 0.0, hu])
            } else {
                (DMat3::from_cols(u, -n, v), [hu, 0.0, hv])
            }
        }
        Some(0) => {
            if n.x >= 0.0 {
                (DMat3::from_cols(n, u, v), [0.0, hu, hv])
            } else {
                (DMat3::from_cols(-n, v, u), [0.0, hv, hu])
            }
        }
        _ => (DMat3::from_cols(u, v, n), [hu, hv, 0.0]),
    };

    let rotation = canonical_quat(DQuat::from_mat3(&cols).normalize().to_array());
    let shape = match kind {
        RoiDrawKind::Line => unreachable!(),
        RoiDrawKind::Box => RoiShape::Box {
            center,
            half_extents,
            rotation,
        },
        RoiDrawKind::Ellipsoid => RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        },
    };
    shape.is_valid_shape().then(|| shape.normalized())
}

fn build_aabb_roi_from_points(
    kind: RoiDrawKind,
    p0: DVec3,
    p1: DVec3,
    flat_normal_axis: Option<usize>,
    dims: [u32; 3],
    sp: [f64; 3],
) -> Option<RoiShape> {
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let c0 = [
        p0.x.clamp(0.0, ext[0]),
        p0.y.clamp(0.0, ext[1]),
        p0.z.clamp(0.0, ext[2]),
    ];
    let c1 = [
        p1.x.clamp(0.0, ext[0]),
        p1.y.clamp(0.0, ext[1]),
        p1.z.clamp(0.0, ext[2]),
    ];
    let mut mn = [c0[0].min(c1[0]), c0[1].min(c1[1]), c0[2].min(c1[2])];
    let mut mx = [c0[0].max(c1[0]), c0[1].max(c1[1]), c0[2].max(c1[2])];

    let forced_flat = (0..3).find(|&a| dims[a] == 1).or(flat_normal_axis);
    let single_dim_present = dims.contains(&1);
    for a in 0..3 {
        if dims[a] == 1 {
            let center = 0.5 * sp[a];
            mn[a] = center;
            mx[a] = center;
        } else if Some(a) == forced_flat {
            let center = snap_flat_coord(0.5 * (mn[a] + mx[a]), sp[a], dims[a]);
            mn[a] = center;
            mx[a] = center;
        } else if mx[a] - mn[a] < sp[a] {
            if single_dim_present && flat_normal_axis == Some(a) {
                let ia = (0.5 * (mn[a] + mx[a]) / sp[a])
                    .floor()
                    .clamp(0.0, (dims[a] - 1) as f64);
                mn[a] = ia * sp[a];
                mx[a] = (ia + 1.0) * sp[a];
            } else {
                return None;
            }
        }
    }
    let zero_count = (0..3).filter(|&a| (mx[a] - mn[a]).abs() <= 1e-12).count();
    if zero_count > 1 {
        return None;
    }
    Some(match kind {
        RoiDrawKind::Line => unreachable!(),
        RoiDrawKind::Box => RoiShape::from_aabb_box(mn, mx),
        RoiDrawKind::Ellipsoid => RoiShape::from_aabb_ellipsoid(mn, mx),
    })
}

fn enforce_box_face_drag_1d(
    start_lo: f64,
    start_hi: f64,
    is_max_face: bool,
    drag_coord: f64,
    dim: u32,
    sp: f64,
    other_all_positive: bool,
) -> (f64, f64) {
    let ext = f64::from(dim) * sp;
    if dim <= 1 {
        let c = 0.5 * sp;
        return (c, c);
    }
    let start_flat = (start_hi - start_lo).abs() <= 1e-12;
    if start_flat {
        let iz = (start_lo / sp).floor().clamp(0.0, (dim - 1) as f64);
        if is_max_face {
            let base_lo = iz * sp;
            let hi = drag_coord.clamp((base_lo + sp).min(ext), ext);
            let lo = base_lo.min((hi - sp).max(0.0));
            (lo, hi)
        } else {
            let base_hi = (iz + 1.0) * sp;
            let lo = drag_coord.clamp(0.0, (base_hi - sp).max(0.0));
            let hi = base_hi.max((lo + sp).min(ext));
            (lo, hi)
        }
    } else if is_max_face {
        if other_all_positive && drag_coord < start_lo + 0.5 * sp {
            let iz = (start_lo / sp - 0.5).ceil().clamp(0.0, (dim - 1) as f64);
            let c = (iz + 0.5) * sp;
            (c, c)
        } else {
            let lo = start_lo.clamp(0.0, (ext - sp).max(0.0));
            let hi = drag_coord.clamp((lo + sp).min(ext), ext);
            (lo, hi)
        }
    } else if other_all_positive && drag_coord > start_hi - 0.5 * sp {
        let iz = ((start_hi / sp - 0.5).ceil() - 1.0).clamp(0.0, (dim - 1) as f64);
        let c = (iz + 0.5) * sp;
        (c, c)
    } else {
        let hi = start_hi.clamp(sp.min(ext), ext);
        let lo = drag_coord.clamp(0.0, (hi - sp).max(0.0));
        (lo, hi)
    }
}

pub fn enforce_obb_face_drag(
    shape: RoiShape,
    local_axis: usize,
    is_max_face: bool,
    drag_world: DVec3,
    dims: [u32; 3],
    sp: [f64; 3],
) -> RoiShape {
    let norm = shape.normalized();
    let (is_box, start_center, start_h, rotation) = match norm {
        RoiShape::Box {
            center,
            half_extents,
            rotation,
        } => (true, DVec3::from_array(center), half_extents, rotation),
        RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        } => (false, DVec3::from_array(center), half_extents, rotation),
        other => return other,
    };
    let axis = local_axis.min(2);
    let axes = norm.local_axes();
    let axis_dir = axes[axis];
    let card_wa = (0..3).find(|&wa| axis_dir[wa].abs() > ALIGNED_AXIS_DOT_MIN);
    if card_wa.is_some_and(|wa| dims[wa] <= 1) {
        return norm;
    }

    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let ext_vec = DVec3::from_array(ext);
    let other_all_positive = (0..3).filter(|&a| a != axis).all(|a| start_h[a] > 1e-12);
    let start_h_a = start_h[axis];
    let mut new_center;
    let mut new_h = start_h;

    if let Some(wa) = card_wa {
        let lo_w = start_center.to_array()[wa] - start_h_a;
        let hi_w = start_center.to_array()[wa] + start_h_a;
        if lo_w >= -1e-9 && hi_w <= ext[wa] + 1e-9 {
            let world_is_max = if axis_dir[wa] > 0.0 {
                is_max_face
            } else {
                !is_max_face
            };
            let (new_lo, new_hi) = enforce_box_face_drag_1d(
                lo_w,
                hi_w,
                world_is_max,
                drag_world.to_array()[wa],
                dims[wa],
                sp[wa],
                other_all_positive,
            );
            let mut c = start_center.to_array();
            c[wa] = 0.5 * (new_lo + new_hi);
            new_center = DVec3::from_array(c);
            new_h[axis] = 0.5 * (new_hi - new_lo);
            return rebuild_oriented(is_box, new_center.to_array(), new_h, rotation);
        }
    }

    let Some((t_min, t_max)) =
        ray_slab_interval(start_center.clamp(DVec3::ZERO, ext_vec), axis_dir, ext)
    else {
        return norm;
    };
    let sp_a = effective_spacing_along(axis_dir, sp);
    let max_h = ext_vec.length();
    let drag_local = (drag_world - start_center).dot(axis_dir);

    if start_h_a <= 1e-12 {
        if is_max_face {
            let d_hi = (2.0 * max_h).min(2.0 * t_max);
            if sp_a > d_hi {
                return norm;
            }
            let d = drag_local.clamp(sp_a, d_hi);
            new_h[axis] = 0.5 * d;
            new_center = snap_center_to_extent(start_center + axis_dir * (0.5 * d), ext);
        } else {
            let d_lo = (-2.0 * max_h).max(2.0 * t_min);
            if d_lo > -sp_a {
                return norm;
            }
            let d = drag_local.clamp(d_lo, -sp_a);
            new_h[axis] = -0.5 * d;
            new_center = snap_center_to_extent(start_center + axis_dir * (0.5 * d), ext);
        }
    } else {
        let fixed = if is_max_face { -start_h_a } else { start_h_a };
        let should_collapse = other_all_positive
            && ((is_max_face && drag_local < fixed + 0.5 * sp_a)
                || (!is_max_face && drag_local > fixed - 0.5 * sp_a));
        if should_collapse {
            let t_collapse = (fixed + if is_max_face { 0.5 * sp_a } else { -0.5 * sp_a })
                .clamp(t_min.min(t_max), t_min.max(t_max));
            new_center = snap_center_to_extent(start_center + axis_dir * t_collapse, ext);
            if let Some(wa) = card_wa {
                let mut c = new_center.to_array();
                c[wa] = snap_flat_coord(c[wa], sp[wa], dims[wa]);
                new_center = DVec3::from_array(c);
            }
            new_h[axis] = 0.0;
        } else if is_max_face {
            let d_min = (fixed + sp_a).max(2.0 * t_min - fixed);
            let d_max = (fixed + 2.0 * max_h).min(2.0 * t_max - fixed);
            if d_min > d_max {
                return norm;
            }
            let d = drag_local.clamp(d_min, d_max);
            new_h[axis] = 0.5 * (d - fixed);
            new_center = snap_center_to_extent(start_center + axis_dir * (0.5 * (fixed + d)), ext);
        } else {
            let d_max = (fixed - sp_a).min(2.0 * t_max - fixed);
            let d_min = (fixed - 2.0 * max_h).max(2.0 * t_min - fixed);
            if d_min > d_max {
                return norm;
            }
            let d = drag_local.clamp(d_min, d_max);
            new_h[axis] = 0.5 * (fixed - d);
            new_center = snap_center_to_extent(start_center + axis_dir * (0.5 * (fixed + d)), ext);
        }
    }

    let out = rebuild_oriented(is_box, new_center.to_array(), new_h, rotation);
    if out.is_valid_shape() { out } else { norm }
}

pub fn drag_roi_box_corner(
    start_shape: RoiShape,
    corner_idx: usize,
    drag_world: DVec3,
    dims: [u32; 3],
    sp: [f64; 3],
) -> RoiShape {
    let norm = start_shape.normalized();
    let (is_box, start_center, start_h, rotation) = match norm {
        RoiShape::Box {
            center,
            half_extents,
            rotation,
        } => (true, DVec3::from_array(center), half_extents, rotation),
        RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        } => (false, DVec3::from_array(center), half_extents, rotation),
        other => return other,
    };
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let ext_vec = DVec3::from_array(ext);
    let axes = norm.local_axes();
    let q = norm.quat();
    let fa = norm.flat_local_axis();
    let locked = [
        Some(0) == fa || is_local_axis_singleton(&axes, 0, dims),
        Some(1) == fa || is_local_axis_singleton(&axes, 1, dims),
        Some(2) == fa || is_local_axis_singleton(&axes, 2, dims),
    ];
    if locked.iter().filter(|&&b| b).count() > 1 {
        return norm;
    }

    let mut opp_local = [0.0; 3];
    for a in 0..3 {
        if !locked[a] {
            opp_local[a] = if ((corner_idx >> a) & 1) != 0 {
                -start_h[a]
            } else {
                start_h[a]
            };
        }
    }
    let opp_local_v = DVec3::from_array(opp_local);

    if norm.is_axis_aligned_box_frame() && is_aabb_inside_extent(norm, ext) {
        let opp_world = (start_center + q * opp_local_v).to_array();
        let drag_arr = drag_world.to_array();
        let mut new_center = start_center.to_array();
        let mut new_h = [0.0; 3];
        for a in 0..3 {
            let Some(wa) = (0..3).find(|&w| axes[a][w].abs() > ALIGNED_AXIS_DOT_MIN) else {
                return norm;
            };
            if locked[a] {
                new_center[wa] = if dims[wa] <= 1 {
                    0.5 * sp[wa]
                } else {
                    start_center.to_array()[wa]
                };
                new_h[a] = 0.0;
            } else {
                let fx = opp_world[wa].clamp(0.0, ext[wa]);
                let d = drag_arr[wa].clamp(0.0, ext[wa]);
                let min_span = sp[wa].min(ext[wa]);
                let (lo, hi) = if d >= fx {
                    let hi = d.clamp((fx + min_span).min(ext[wa]), ext[wa]);
                    let lo = fx.min((hi - min_span).max(0.0));
                    (lo, hi)
                } else {
                    let lo = d.clamp(0.0, (fx - min_span).max(0.0));
                    let hi = fx.max((lo + min_span).min(ext[wa]));
                    (lo, hi)
                };
                new_center[wa] = 0.5 * (lo + hi);
                new_h[a] = 0.5 * (hi - lo);
            }
        }
        return rebuild_oriented(is_box, new_center, new_h, rotation);
    }

    let start_moved_local = -opp_local_v;
    let max_h = ext_vec.length();
    let drag_local = (q.inverse() * (drag_world - start_center)).to_array();
    let mut moved_local = [0.0; 3];
    let mut sp_axes = [0.0; 3];
    for a in 0..3 {
        sp_axes[a] = effective_spacing_along(axes[a], sp);
        if locked[a] {
            moved_local[a] = 0.0;
        } else {
            let opp = opp_local[a];
            let d = drag_local[a].clamp(opp - 2.0 * max_h, opp + 2.0 * max_h);
            let min_span = sp_axes[a].min(2.0 * max_h);
            moved_local[a] = if d >= opp {
                d.max(opp + min_span)
            } else {
                d.min(opp - min_span)
            };
        }
    }
    let mut moved_v = DVec3::from_array(moved_local);
    let c_prop_world = start_center + q * (0.5 * (opp_local_v + moved_v));
    let out_of_ext = c_prop_world.x < 0.0
        || c_prop_world.y < 0.0
        || c_prop_world.z < 0.0
        || c_prop_world.x > ext[0]
        || c_prop_world.y > ext[1]
        || c_prop_world.z > ext[2];
    if out_of_ext {
        let origin_c = start_center.clamp(DVec3::ZERO, ext_vec);
        let Some((_, t_max)) = ray_slab_interval(origin_c, c_prop_world - origin_c, ext) else {
            return norm;
        };
        let alpha = t_max.clamp(0.0, 1.0);
        moved_v = start_moved_local.lerp(moved_v, alpha);
    }
    let moved_arr = moved_v.to_array();
    let mut new_h = [0.0; 3];
    for a in 0..3 {
        if locked[a] {
            new_h[a] = 0.0;
        } else {
            let span = (moved_arr[a] - opp_local[a]).abs();
            if span < sp_axes[a] - 1e-9 {
                return norm;
            }
            new_h[a] = 0.5 * span;
        }
    }
    let mut new_center =
        snap_center_to_extent(start_center + q * (0.5 * (opp_local_v + moved_v)), ext).to_array();
    for (wa, &dim) in dims.iter().enumerate() {
        if dim <= 1 {
            new_center[wa] = 0.5 * sp[wa];
        }
    }
    let out = rebuild_oriented(is_box, new_center, new_h, rotation);
    if out.is_valid_shape() { out } else { norm }
}
