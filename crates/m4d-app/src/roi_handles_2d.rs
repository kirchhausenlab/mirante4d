use crate::roi_interact_state::{RoiHandleDrag, RoiHandleKind};
use crate::roi_overlay_draw::thickness_from_arrow_px;
use egui::{Pos2, Rect, Vec2};
use glam::DVec3;
use m4d_annotations::{ALIGNED_AXIS_DOT_MIN, RoiShape, is_local_axis_singleton};
use m4d_render::SlicePlane;
use m4d_viewer::{
    SliceRoiPolyline, clamp_roi_translation, clamp_roi_translation_in_plane, drag_roi_box_corner,
    enforce_obb_face_drag, intersect_roi_with_plane, line_thickness_arrow_px,
    project_world_to_slice, rotate_roi_around_axis, slice_axis_aligned_normal, slice_voxel_index,
};
use std::f64::consts::{PI, TAU};

const FLAT_FACE_OFFSET_PX: f32 = 14.0;
const ROTATE_HANDLE_OFFSET_PX: f32 = 24.0;
const SNAP_STEP_RAD: f64 = 15.0 * PI / 180.0;

pub(crate) fn plane_to_screen(plane: &SlicePlane, rect: Rect, vp: [u32; 2], world: DVec3) -> Pos2 {
    let (px, _) = project_world_to_slice(plane, world);
    Pos2::new(
        rect.left() + (px[0] / (vp[0].max(1) as f32)) * rect.width(),
        rect.top() + (px[1] / (vp[1].max(1) as f32)) * rect.height(),
    )
}

pub(crate) fn screen_to_plane_world(
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    pos: Pos2,
) -> DVec3 {
    let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
    let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
    plane.pixel_to_world(px, py)
}

pub(crate) fn line_radial_dir_2d(p0: DVec3, p1: DVec3, plane: &SlicePlane) -> Option<DVec3> {
    let n = plane.normal().normalize_or_zero();
    let dir = p1 - p0;
    let in_plane = dir - n * dir.dot(n);
    if in_plane.length_squared() <= 1e-10 {
        return None;
    }
    Some(n.cross(in_plane).normalize_or_zero())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn roi_2d_handles(
    shape: RoiShape,
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    dims: [u32; 3],
    sp: [f64; 3],
    show_rot_gizmo: bool,
    active_rotate_edge: Option<(usize, bool)>,
) -> Vec<(RoiHandleKind, Pos2, DVec3)> {
    let mut out = Vec::new();
    let n = plane.normal().normalize_or_zero();
    let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-9);
    let eps = 0.5
        * sp.iter()
            .zip(n.to_array())
            .map(|(s, ni)| s * ni.abs())
            .sum::<f64>();
    let eps_tight = 1e-6 * min_sp;
    let on_plane = |w: DVec3| (w - plane.origin_world).dot(n).abs() <= eps.max(1e-6);

    let singletons: Vec<usize> = (0..3).filter(|&a| dims[a] <= 1).collect();
    let allow_rot_2d = show_rot_gizmo
        && (singletons.is_empty()
            || (singletons.len() == 1 && n[singletons[0]].abs() > ALIGNED_AXIS_DOT_MIN));

    let norm = shape.normalized();
    match norm {
        RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } => {
            let a = DVec3::from_array(p0);
            let b = DVec3::from_array(p1);
            if on_plane(a) {
                out.push((
                    RoiHandleKind::LineEnd(0),
                    plane_to_screen(plane, rect, vp, a),
                    a,
                ));
            }
            if on_plane(b) {
                out.push((
                    RoiHandleKind::LineEnd(1),
                    plane_to_screen(plane, rect, vp, b),
                    b,
                ));
            }
            let mid = 0.5 * (a + b);
            if on_plane(mid) {
                let mid_s = plane_to_screen(plane, rect, vp, mid);
                out.push((RoiHandleKind::Centroid, mid_s, mid));
                if let Some(rad) = line_radial_dir_2d(a, b, plane) {
                    let s1 = plane_to_screen(plane, rect, vp, mid + rad);
                    let sdir = (s1 - mid_s).normalized();
                    if sdir.length_sq() > 0.5 {
                        let len = line_thickness_arrow_px(thickness_voxels);
                        out.push((RoiHandleKind::LineThickness, mid_s + sdir * len, mid));
                    }
                }
            }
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
            let c = DVec3::from_array(center);
            let axes = norm.local_axes();
            if let Some(fa) = norm.flat_local_axis() {
                if axes[fa].dot(n).abs() > ALIGNED_AXIS_DOT_MIN {
                    let coplanar = if let Some(wa) = norm.cardinal_world_normal_axis() {
                        let roi_iz = (center[wa] / sp[wa])
                            .floor()
                            .clamp(0.0, dims[wa].saturating_sub(1) as f64)
                            as u32;
                        roi_iz == slice_voxel_index(plane, wa, dims, sp)
                    } else {
                        (c - plane.origin_world).dot(n).abs() <= eps
                    };
                    if !coplanar {
                        return out;
                    }
                    for (idx, pos) in norm.obb_corners() {
                        out.push((
                            RoiHandleKind::BoxCorner(idx),
                            plane_to_screen(plane, rect, vp, pos),
                            pos,
                        ));
                    }
                    let mut rot_candidates = Vec::new();
                    for axis in 0..3 {
                        if axis == fa || is_local_axis_singleton(&axes, axis, dims) {
                            continue;
                        }
                        for is_max in [false, true] {
                            let p = norm.obb_face_center(axis, is_max);
                            let s = plane_to_screen(plane, rect, vp, p);
                            out.push((RoiHandleKind::BoxFace { axis, is_max }, s, p));
                            rot_candidates.push((axis, is_max, s, p));
                        }
                    }
                    let c_s = plane_to_screen(plane, rect, vp, c);
                    out.push((RoiHandleKind::Centroid, c_s, c));
                    if allow_rot_2d {
                        push_rotate_2d_handle(&mut out, &rot_candidates, active_rotate_edge, c_s);
                    }
                } else if let Some(poly) = intersect_roi_with_plane(norm, plane, dims, sp) {
                    let pts = match poly {
                        SliceRoiPolyline::Open(v) | SliceRoiPolyline::Closed(v) => v,
                    };
                    if !pts.is_empty() {
                        let mid = pts.iter().copied().fold(DVec3::ZERO, |a, b| a + b)
                            / (pts.len() as f64);
                        let mid_s = plane_to_screen(plane, rect, vp, mid);
                        out.push((RoiHandleKind::Centroid, mid_s, mid));
                        let roi_n = axes[fa];
                        if !is_local_axis_singleton(&axes, fa, dims) && roi_n.dot(n).abs() <= 0.96 {
                            let s_pos = plane_to_screen(plane, rect, vp, mid + roi_n * min_sp);
                            let dir_s = (s_pos - mid_s).normalized();
                            if dir_s.length_sq() > 0.25 {
                                out.push((
                                    RoiHandleKind::BoxFace {
                                        axis: fa,
                                        is_max: true,
                                    },
                                    mid_s + dir_s * FLAT_FACE_OFFSET_PX,
                                    mid,
                                ));
                                out.push((
                                    RoiHandleKind::BoxFace {
                                        axis: fa,
                                        is_max: false,
                                    },
                                    mid_s - dir_s * FLAT_FACE_OFFSET_PX,
                                    mid,
                                ));
                            }
                        }
                        for axis in 0..3 {
                            if axis == fa
                                || is_local_axis_singleton(&axes, axis, dims)
                                || axes[axis].dot(n).abs() > 1e-4
                            {
                                continue;
                            }
                            for is_max in [false, true] {
                                let sign = if is_max { 1.0 } else { -1.0 };
                                let pw = mid + axes[axis] * (sign * half_extents[axis]);
                                out.push((
                                    RoiHandleKind::BoxFace { axis, is_max },
                                    plane_to_screen(plane, rect, vp, pw),
                                    pw,
                                ));
                            }
                        }
                    }
                }
            } else if let Some(la) = (0..3).find(|&a| axes[a].dot(n).abs() > ALIGNED_AXIS_DOT_MIN) {
                let dist = (c - plane.origin_world).dot(n);
                if dist.abs() <= half_extents[la] + eps_tight {
                    let c_proj = c - n * dist;
                    let c_s = plane_to_screen(plane, rect, vp, c_proj);
                    out.push((RoiHandleKind::Centroid, c_s, c_proj));
                    let mut rot_candidates = Vec::new();
                    for axis in 0..3 {
                        if axis == la || is_local_axis_singleton(&axes, axis, dims) {
                            continue;
                        }
                        for is_max in [false, true] {
                            let sign = if is_max { 1.0 } else { -1.0 };
                            let pw = c_proj + axes[axis] * (sign * half_extents[axis]);
                            let s = plane_to_screen(plane, rect, vp, pw);
                            out.push((RoiHandleKind::BoxFace { axis, is_max }, s, pw));
                            rot_candidates.push((axis, is_max, s, pw));
                        }
                    }
                    if allow_rot_2d {
                        push_rotate_2d_handle(&mut out, &rot_candidates, active_rotate_edge, c_s);
                    }
                }
            } else {
                if on_plane(c) {
                    out.push((
                        RoiHandleKind::Centroid,
                        plane_to_screen(plane, rect, vp, c),
                        c,
                    ));
                }
                for axis in 0..3 {
                    if is_local_axis_singleton(&axes, axis, dims) {
                        continue;
                    }
                    for is_max in [false, true] {
                        let p = norm.obb_face_center(axis, is_max);
                        if on_plane(p) {
                            out.push((
                                RoiHandleKind::BoxFace { axis, is_max },
                                plane_to_screen(plane, rect, vp, p),
                                p,
                            ));
                        }
                    }
                }
            }
        }
    }
    out
}

fn push_rotate_2d_handle(
    out: &mut Vec<(RoiHandleKind, Pos2, DVec3)>,
    candidates: &[(usize, bool, Pos2, DVec3)],
    active_rotate_edge: Option<(usize, bool)>,
    center_s: Pos2,
) {
    let chosen = active_rotate_edge
        .and_then(|(ea, em)| {
            candidates
                .iter()
                .find(|(a, m, _, _)| *a == ea && *m == em)
                .copied()
        })
        .or_else(|| {
            candidates
                .iter()
                .min_by(|a, b| a.2.y.total_cmp(&b.2.y))
                .copied()
        });
    let Some((edge_axis, edge_is_max, edge_s, edge_w)) = chosen else {
        return;
    };
    let delta = edge_s - center_s;
    let dir = if delta.length_sq() > 1e-4 {
        delta.normalized()
    } else {
        Vec2::new(0.0, -1.0)
    };
    out.push((
        RoiHandleKind::Rotate2d {
            edge_axis,
            edge_is_max,
        },
        edge_s + dir * ROTATE_HANDLE_OFFSET_PX,
        edge_w,
    ));
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_roi_2d_handle_drag(
    drag: &mut RoiHandleDrag,
    world: DVec3,
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    pos: Pos2,
    shift_held: bool,
    dims: [u32; 3],
    sp: [f64; 3],
) -> RoiShape {
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let clamped = [
        world.x.clamp(0.0, ext[0]),
        world.y.clamp(0.0, ext[1]),
        world.z.clamp(0.0, ext[2]),
    ];
    let start = drag.start_roi.shape.normalized();
    match (drag.handle, start) {
        (RoiHandleKind::Centroid, _) => {
            let d = world - drag.start_world;
            let n = plane.normal().normalize_or_zero();
            let d_plane = d - n * d.dot(n);
            if slice_axis_aligned_normal(plane).is_some() {
                clamp_roi_translation(start, d_plane, dims, sp)
            } else {
                clamp_roi_translation_in_plane(start, d_plane, dims, sp)
            }
        }
        (
            RoiHandleKind::LineEnd(idx),
            RoiShape::Line {
                p0,
                p1,
                thickness_voxels,
            },
        ) => {
            if idx == 0 {
                RoiShape::Line {
                    p0: clamped,
                    p1,
                    thickness_voxels,
                }
            } else {
                RoiShape::Line {
                    p0,
                    p1: clamped,
                    thickness_voxels,
                }
            }
        }
        (RoiHandleKind::LineThickness, RoiShape::Line { p0, p1, .. }) => {
            let mid = 0.5 * (DVec3::from_array(p0) + DVec3::from_array(p1));
            let mid_s = plane_to_screen(plane, rect, vp, mid);
            let s1 = plane_to_screen(plane, rect, vp, mid + drag.radial_dir);
            let sdir = (s1 - mid_s).normalized();
            let px = (pos - mid_s).dot(sdir).max(18.0);
            RoiShape::Line {
                p0,
                p1,
                thickness_voxels: thickness_from_arrow_px(px),
            }
        }
        (RoiHandleKind::BoxFace { axis, is_max }, RoiShape::Box { .. })
        | (RoiHandleKind::BoxFace { axis, is_max }, RoiShape::Ellipsoid { .. }) => {
            enforce_obb_face_drag(start, axis, is_max, world, dims, sp)
        }
        (RoiHandleKind::BoxCorner(idx), RoiShape::Box { .. })
        | (RoiHandleKind::BoxCorner(idx), RoiShape::Ellipsoid { .. }) => {
            drag_roi_box_corner(start, idx, world, dims, sp)
        }
        (RoiHandleKind::Rotate2d { .. }, RoiShape::Box { .. })
        | (RoiHandleKind::Rotate2d { .. }, RoiShape::Ellipsoid { .. }) => {
            let center = DVec3::from_array(start.centroid());
            let off = world - center;
            let du = off.dot(plane.u_axis);
            let dv = off.dot(plane.v_axis);
            if du * du + dv * dv > 1e-12 {
                let cur = dv.atan2(du);
                let mut raw = (cur - drag.start_angle).rem_euclid(TAU);
                if raw > PI {
                    raw -= TAU;
                }
                drag.last_delta_rad = raw;
            }
            let delta = if shift_held {
                (drag.last_delta_rad / SNAP_STEP_RAD).round() * SNAP_STEP_RAD
            } else {
                drag.last_delta_rad
            };
            drag.drag_angle_deg = Some(delta.to_degrees());
            rotate_roi_around_axis(start, drag.rot_axis, delta)
        }
        _ => start,
    }
}
