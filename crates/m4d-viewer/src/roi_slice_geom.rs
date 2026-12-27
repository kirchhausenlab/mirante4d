use crate::roi_geom::slice_voxel_index;
use glam::DVec3;
use m4d_annotations::{
    ALIGNED_AXIS_DOT_MIN, RoiShape, intersect_obb_with_plane_world,
    intersect_oriented_ellipsoid_with_plane_world,
};
use m4d_render::SlicePlane;
use std::f64::consts::TAU;

const ELLIPSE_SEGMENTS: usize = 48;

#[derive(Debug, Clone)]
pub enum SliceRoiPolyline {
    Open(Vec<DVec3>),
    Closed(Vec<DVec3>),
}

pub fn intersect_roi_with_plane(
    shape: RoiShape,
    plane: &SlicePlane,
    dims: [u32; 3],
    sp: [f64; 3],
) -> Option<SliceRoiPolyline> {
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
            let a = DVec3::from_array(p0);
            let b = DVec3::from_array(p1);
            let da = (a - plane.origin_world).dot(n);
            let db = (b - plane.origin_world).dot(n);
            if da.abs() <= eps_plane && db.abs() <= eps_plane {
                return Some(SliceRoiPolyline::Open(vec![a, b]));
            }
            if (da < -eps_plane && db < -eps_plane) || (da > eps_plane && db > eps_plane) {
                return None;
            }
            let denom = da - db;
            if denom.abs() <= 1e-12 {
                return None;
            }
            let t = (da / denom).clamp(0.0, 1.0);
            let hit = a.lerp(b, t);
            Some(SliceRoiPolyline::Open(vec![hit, hit]))
        }
        RoiShape::Box {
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
                        (c - plane.origin_world).dot(n).abs() <= eps_plane
                    };
                    if !coplanar {
                        return None;
                    }
                    let pts: Vec<DVec3> = norm.obb_corners().into_iter().map(|(_, p)| p).collect();
                    return Some(SliceRoiPolyline::Closed(pts));
                }
                let corners: Vec<DVec3> = norm.obb_corners().into_iter().map(|(_, p)| p).collect();
                let hits = intersect_polygon_edges_with_plane(&corners, plane, eps_tight);
                return if hits.len() >= 2 {
                    Some(SliceRoiPolyline::Open(vec![hits[0], hits[hits.len() - 1]]))
                } else {
                    None
                };
            }
            let poly = intersect_obb_with_plane_world(
                c,
                half_extents,
                norm.quat(),
                plane.origin_world,
                plane.u_axis,
                plane.v_axis,
                n,
                eps_tight,
            );
            if poly.len() >= 3 {
                Some(SliceRoiPolyline::Closed(poly))
            } else {
                None
            }
        }
        RoiShape::Ellipsoid {
            center,
            half_extents,
            ..
        } => {
            let c = DVec3::from_array(center);
            let axes = norm.local_axes();
            if let Some(fa) = norm.flat_local_axis() {
                let u_ax = (fa + 1) % 3;
                let v_ax = (fa + 2) % 3;
                let eu = axes[u_ax];
                let ev = axes[v_ax];
                let ru = half_extents[u_ax];
                let rv = half_extents[v_ax];
                if axes[fa].dot(n).abs() > ALIGNED_AXIS_DOT_MIN {
                    let coplanar = if let Some(wa) = norm.cardinal_world_normal_axis() {
                        let roi_iz = (center[wa] / sp[wa])
                            .floor()
                            .clamp(0.0, dims[wa].saturating_sub(1) as f64)
                            as u32;
                        roi_iz == slice_voxel_index(plane, wa, dims, sp)
                    } else {
                        (c - plane.origin_world).dot(n).abs() <= eps_plane
                    };
                    if !coplanar {
                        return None;
                    }
                    let mut pts = Vec::with_capacity(ELLIPSE_SEGMENTS);
                    for i in 0..ELLIPSE_SEGMENTS {
                        let a = TAU * (i as f64 / ELLIPSE_SEGMENTS as f64);
                        pts.push(c + eu * (ru * a.cos()) + ev * (rv * a.sin()));
                    }
                    return Some(SliceRoiPolyline::Closed(pts));
                }
                let ru = ru.max(1e-12);
                let rv = rv.max(1e-12);
                let alpha = n.dot(eu) * ru;
                let beta = n.dot(ev) * rv;
                let gamma = (plane.origin_world - c).dot(n);
                let denom = alpha * alpha + beta * beta;
                if denom <= 1e-18 {
                    return None;
                }
                let rhs = gamma * gamma;
                if rhs > denom {
                    return None;
                }
                let root = (denom - rhs).sqrt();
                let x0 = (alpha * gamma) / denom;
                let y0 = (beta * gamma) / denom;
                let dx = (-beta * root) / denom;
                let dy = (alpha * root) / denom;
                let p_a = c + eu * (ru * (x0 + dx)) + ev * (rv * (y0 + dy));
                let p_b = c + eu * (ru * (x0 - dx)) + ev * (rv * (y0 - dy));
                return Some(SliceRoiPolyline::Open(vec![p_a, p_b]));
            }
            intersect_oriented_ellipsoid_with_plane_world(
                c,
                half_extents,
                norm.quat(),
                plane.origin_world,
                plane.u_axis,
                plane.v_axis,
                ELLIPSE_SEGMENTS,
            )
            .map(SliceRoiPolyline::Closed)
        }
    }
}

fn intersect_polygon_edges_with_plane(verts: &[DVec3], plane: &SlicePlane, eps: f64) -> Vec<DVec3> {
    let n = plane.normal().normalize_or_zero();
    let mut hits = Vec::new();
    for i in 0..verts.len() {
        let a = verts[i];
        let b = verts[(i + 1) % verts.len()];
        let da = (a - plane.origin_world).dot(n);
        let db = (b - plane.origin_world).dot(n);
        if da.abs() <= eps {
            push_unique_point(&mut hits, a, eps * 10.0);
        } else if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            let t = da / (da - db);
            push_unique_point(&mut hits, a.lerp(b, t), eps * 10.0);
        }
    }
    hits
}

fn push_unique_point(pts: &mut Vec<DVec3>, p: DVec3, tol: f64) {
    if !pts.iter().any(|e| e.distance(p) <= tol) {
        pts.push(p);
    }
}
