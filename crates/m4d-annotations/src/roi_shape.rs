use crate::error::AnnotationError;
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

pub const MIN_LINE_THICKNESS_VOXELS: u32 = 1;
pub const MAX_LINE_THICKNESS_VOXELS: u32 = 256;
pub const ALIGNED_AXIS_DOT_MIN: f64 = 1.0 - 1e-9;

const IDENTITY_QUAT: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum RoiShape {
    Line {
        p0: [f64; 3],
        p1: [f64; 3],
        thickness_voxels: u32,
    },
    Box {
        center: [f64; 3],
        half_extents: [f64; 3],
        rotation: [f64; 4],
    },
    Ellipsoid {
        center: [f64; 3],
        half_extents: [f64; 3],
        rotation: [f64; 4],
    },
}

pub fn canonical_quat(q: [f64; 4]) -> [f64; 4] {
    if !q.iter().all(|v| v.is_finite()) {
        return IDENTITY_QUAT;
    }
    let dq = DQuat::from_array(q);
    let len_sq = dq.length_squared();
    if !len_sq.is_finite() || len_sq <= 1e-18 {
        return IDENTITY_QUAT;
    }
    let norm = dq / len_sq.sqrt();
    let mut arr = norm.to_array();
    for c in &mut arr {
        if c.abs() <= 1e-15 {
            *c = 0.0;
        }
    }
    let dq2 = DQuat::from_array(arr);
    let len_sq2 = dq2.length_squared();
    if !len_sq2.is_finite() || len_sq2 <= 1e-18 {
        return IDENTITY_QUAT;
    }
    let mut out = (dq2 / len_sq2.sqrt()).to_array();
    for c in &mut out {
        if *c == 0.0 {
            *c = 0.0;
        }
    }
    let order = [out[3], out[0], out[1], out[2]];
    let mut flip = false;
    for comp in order {
        if comp.abs() > 1e-12 {
            flip = comp < 0.0;
            break;
        }
    }
    if flip {
        for c in &mut out {
            *c = if *c == 0.0 { 0.0 } else { -*c };
        }
    }
    out
}

pub fn effective_spacing_along(dir: DVec3, sp: [f64; 3]) -> f64 {
    let scaled = DVec3::new(dir.x / sp[0], dir.y / sp[1], dir.z / sp[2]);
    let len = scaled.length();
    if len.is_finite() && len > 1e-12 {
        1.0 / len
    } else {
        sp[0].min(sp[1]).min(sp[2]).max(1e-9)
    }
}

pub fn is_local_axis_singleton(axes: &[DVec3; 3], axis: usize, dims: [u32; 3]) -> bool {
    (0..3).any(|wa| axes[axis][wa].abs() > ALIGNED_AXIS_DOT_MIN && dims[wa] <= 1)
}

impl RoiShape {
    pub fn from_aabb_box(min: [f64; 3], max: [f64; 3]) -> Self {
        let (center, half_extents) = aabb_to_center_half(min, max);
        Self::Box {
            center,
            half_extents,
            rotation: IDENTITY_QUAT,
        }
    }

    pub fn from_aabb_ellipsoid(min: [f64; 3], max: [f64; 3]) -> Self {
        let (center, half_extents) = aabb_to_center_half(min, max);
        Self::Ellipsoid {
            center,
            half_extents,
            rotation: IDENTITY_QUAT,
        }
    }

    pub fn kind_name(self) -> &'static str {
        match self {
            Self::Line { .. } => "Line",
            Self::Box { .. } => "Box",
            Self::Ellipsoid { .. } => "Ellipsoid",
        }
    }

    pub fn is_finite(self) -> bool {
        match self {
            Self::Line { p0, p1, .. } => {
                p0.iter().all(|v| v.is_finite()) && p1.iter().all(|v| v.is_finite())
            }
            Self::Box {
                center,
                half_extents,
                rotation,
            }
            | Self::Ellipsoid {
                center,
                half_extents,
                rotation,
            } => {
                if !center.iter().all(|v| v.is_finite())
                    || !half_extents.iter().all(|v| v.is_finite() && *v >= 0.0)
                    || !rotation.iter().all(|v| v.is_finite())
                {
                    return false;
                }
                let len_sq = DQuat::from_array(rotation).length_squared();
                len_sq.is_finite() && len_sq > 1e-18
            }
        }
    }

    pub fn is_valid_shape(self) -> bool {
        self.is_finite() && self.normalized().flat_axis_count() <= 1
    }

    pub fn quat(self) -> DQuat {
        match self {
            Self::Line { .. } => DQuat::IDENTITY,
            Self::Box { rotation, .. } | Self::Ellipsoid { rotation, .. } => {
                DQuat::from_array(canonical_quat(rotation))
            }
        }
    }

    pub fn rotation_array(self) -> [f64; 4] {
        match self {
            Self::Line { .. } => IDENTITY_QUAT,
            Self::Box { rotation, .. } | Self::Ellipsoid { rotation, .. } => {
                canonical_quat(rotation)
            }
        }
    }

    pub fn local_axes(self) -> [DVec3; 3] {
        let q = self.quat();
        [q * DVec3::X, q * DVec3::Y, q * DVec3::Z]
    }

    pub fn is_identity_rotation(self) -> bool {
        let q = self.quat();
        q.x.abs().max(q.y.abs()).max(q.z.abs()) < 1e-7
    }

    pub fn is_axis_aligned_box_frame(self) -> bool {
        match self {
            Self::Line { .. } => true,
            Self::Box { .. } | Self::Ellipsoid { .. } => self
                .local_axes()
                .iter()
                .all(|a| a.x.abs().max(a.y.abs()).max(a.z.abs()) > ALIGNED_AXIS_DOT_MIN),
        }
    }

    pub fn centroid(self) -> [f64; 3] {
        match self {
            Self::Line { p0, p1, .. } => [
                0.5 * (p0[0] + p1[0]),
                0.5 * (p0[1] + p1[1]),
                0.5 * (p0[2] + p1[2]),
            ],
            Self::Box { center, .. } | Self::Ellipsoid { center, .. } => center,
        }
    }

    pub fn half_extents(self) -> [f64; 3] {
        match self {
            Self::Line { .. } => [0.0; 3],
            Self::Box { half_extents, .. } | Self::Ellipsoid { half_extents, .. } => half_extents,
        }
    }

    pub fn aabb(self) -> ([f64; 3], [f64; 3]) {
        match self {
            Self::Line { p0, p1, .. } => (
                [p0[0].min(p1[0]), p0[1].min(p1[1]), p0[2].min(p1[2])],
                [p0[0].max(p1[0]), p0[1].max(p1[1]), p0[2].max(p1[2])],
            ),
            Self::Box {
                center,
                half_extents,
                ..
            } => {
                let axes = self.local_axes();
                let mut mn = [0.0; 3];
                let mut mx = [0.0; 3];
                for w in 0..3 {
                    let h = axes[0][w].abs() * half_extents[0]
                        + axes[1][w].abs() * half_extents[1]
                        + axes[2][w].abs() * half_extents[2];
                    mn[w] = center[w] - h;
                    mx[w] = center[w] + h;
                }
                (mn, mx)
            }
            Self::Ellipsoid {
                center,
                half_extents,
                ..
            } => {
                let axes = self.local_axes();
                let mut mn = [0.0; 3];
                let mut mx = [0.0; 3];
                for w in 0..3 {
                    let t0 = axes[0][w] * half_extents[0];
                    let t1 = axes[1][w] * half_extents[1];
                    let t2 = axes[2][w] * half_extents[2];
                    let h = (t0 * t0 + t1 * t1 + t2 * t2).sqrt();
                    mn[w] = center[w] - h;
                    mx[w] = center[w] + h;
                }
                (mn, mx)
            }
        }
    }

    pub fn flat_local_axis(self) -> Option<usize> {
        match self {
            Self::Line { .. } => None,
            Self::Box { half_extents, .. } | Self::Ellipsoid { half_extents, .. } => {
                (0..3).find(|&a| half_extents[a].abs() <= 1e-12)
            }
        }
    }

    pub fn flat_axis_count(self) -> usize {
        match self {
            Self::Line { .. } => 0,
            Self::Box { half_extents, .. } | Self::Ellipsoid { half_extents, .. } => {
                (0..3).filter(|&a| half_extents[a].abs() <= 1e-12).count()
            }
        }
    }

    pub fn cardinal_world_normal_axis(self) -> Option<usize> {
        let fa = self.flat_local_axis()?;
        let n = self.local_axes()[fa];
        (0..3).find(|&wa| n[wa].abs() > ALIGNED_AXIS_DOT_MIN)
    }

    pub fn obb_corners(self) -> Vec<(usize, DVec3)> {
        let (center, h) = match self.normalized() {
            Self::Line { .. } => return Vec::new(),
            Self::Box {
                center,
                half_extents,
                ..
            }
            | Self::Ellipsoid {
                center,
                half_extents,
                ..
            } => (DVec3::from_array(center), half_extents),
        };
        let axes = self.local_axes();
        if let Some(fa) = self.flat_local_axis() {
            let u_ax = (fa + 1) % 3;
            let v_ax = (fa + 2) % 3;
            let u = axes[u_ax] * h[u_ax];
            let v = axes[v_ax] * h[v_ax];
            vec![
                (0, center - u - v),
                (1 << u_ax, center + u - v),
                ((1 << u_ax) | (1 << v_ax), center + u + v),
                (1 << v_ax, center - u + v),
            ]
        } else {
            let mut out = Vec::with_capacity(8);
            for idx in 0..8usize {
                let s0 = if (idx & 1) == 0 { -h[0] } else { h[0] };
                let s1 = if (idx & 2) == 0 { -h[1] } else { h[1] };
                let s2 = if (idx & 4) == 0 { -h[2] } else { h[2] };
                out.push((idx, center + axes[0] * s0 + axes[1] * s1 + axes[2] * s2));
            }
            out
        }
    }

    pub fn obb_face_center(self, local_axis: usize, is_max: bool) -> DVec3 {
        let (center, h) = match self.normalized() {
            Self::Line { p0, p1, .. } => {
                return 0.5 * (DVec3::from_array(p0) + DVec3::from_array(p1));
            }
            Self::Box {
                center,
                half_extents,
                ..
            }
            | Self::Ellipsoid {
                center,
                half_extents,
                ..
            } => (DVec3::from_array(center), half_extents),
        };
        let axis = local_axis.min(2);
        let sign = if is_max { 1.0 } else { -1.0 };
        center + self.local_axes()[axis] * (sign * h[axis])
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Line {
                p0,
                p1,
                thickness_voxels,
            } => Self::Line {
                p0,
                p1,
                thickness_voxels: thickness_voxels
                    .clamp(MIN_LINE_THICKNESS_VOXELS, MAX_LINE_THICKNESS_VOXELS),
            },
            Self::Box {
                center,
                half_extents,
                rotation,
            } => Self::Box {
                center,
                half_extents: norm_half_extents(half_extents),
                rotation: canonical_quat(rotation),
            },
            Self::Ellipsoid {
                center,
                half_extents,
                rotation,
            } => Self::Ellipsoid {
                center,
                half_extents: norm_half_extents(half_extents),
                rotation: canonical_quat(rotation),
            },
        }
    }

    pub(crate) fn db_parts(self) -> (&'static str, [f64; 3], [f64; 3], u32, [f64; 4]) {
        match self.normalized() {
            Self::Line {
                p0,
                p1,
                thickness_voxels,
            } => ("line", p0, p1, thickness_voxels, IDENTITY_QUAT),
            Self::Box {
                center,
                half_extents,
                rotation,
            } => ("box", center, half_extents, 1, rotation),
            Self::Ellipsoid {
                center,
                half_extents,
                rotation,
            } => ("ellipsoid", center, half_extents, 1, rotation),
        }
    }

    pub(crate) fn from_db(
        kind: &str,
        a: [f64; 3],
        b: [f64; 3],
        thickness: u32,
        q: [f64; 4],
    ) -> Result<Self, AnnotationError> {
        let shape = match kind {
            "line" => Self::Line {
                p0: a,
                p1: b,
                thickness_voxels: thickness
                    .clamp(MIN_LINE_THICKNESS_VOXELS, MAX_LINE_THICKNESS_VOXELS),
            },
            "box" => Self::Box {
                center: a,
                half_extents: b,
                rotation: q,
            },
            "ellipsoid" => Self::Ellipsoid {
                center: a,
                half_extents: b,
                rotation: q,
            },
            other => {
                return Err(AnnotationError::InvalidInput(format!(
                    "unknown roi kind '{other}'"
                )));
            }
        };
        if !shape.is_valid_shape() {
            return Err(AnnotationError::InvalidInput(format!(
                "invalid roi geometry for kind '{kind}'"
            )));
        }
        Ok(shape.normalized())
    }
}

fn aabb_to_center_half(min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let mut center = [0.0; 3];
    let mut half_extents = [0.0; 3];
    for a in 0..3 {
        let lo = min[a].min(max[a]);
        let hi = min[a].max(max[a]);
        center[a] = 0.5 * (lo + hi);
        let h = 0.5 * (hi - lo);
        half_extents[a] = if h.abs() <= 1e-12 { 0.0 } else { h };
    }
    (center, half_extents)
}

fn norm_half_extents(h: [f64; 3]) -> [f64; 3] {
    [
        if h[0].abs() <= 1e-12 { 0.0 } else { h[0].abs() },
        if h[1].abs() <= 1e-12 { 0.0 } else { h[1].abs() },
        if h[2].abs() <= 1e-12 { 0.0 } else { h[2].abs() },
    ]
}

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

#[allow(clippy::too_many_arguments)]
pub fn intersect_obb_with_plane_world(
    center: DVec3,
    half_extents: [f64; 3],
    q: DQuat,
    plane_origin: DVec3,
    plane_u: DVec3,
    plane_v: DVec3,
    plane_n: DVec3,
    eps: f64,
) -> Vec<DVec3> {
    let ax = [q * DVec3::X, q * DVec3::Y, q * DVec3::Z];
    let mut corners = [DVec3::ZERO; 8];
    for (idx, corner) in corners.iter_mut().enumerate() {
        let s0 = if (idx & 1) == 0 {
            -half_extents[0]
        } else {
            half_extents[0]
        };
        let s1 = if (idx & 2) == 0 {
            -half_extents[1]
        } else {
            half_extents[1]
        };
        let s2 = if (idx & 4) == 0 {
            -half_extents[2]
        } else {
            half_extents[2]
        };
        *corner = center + ax[0] * s0 + ax[1] * s1 + ax[2] * s2;
    }
    let n = plane_n.normalize_or_zero();
    let mut hits = Vec::with_capacity(6);
    for (i0, i1) in OBB_EDGES {
        let a = corners[i0];
        let b = corners[i1];
        let da = (a - plane_origin).dot(n);
        let db = (b - plane_origin).dot(n);
        if da.abs() <= eps {
            push_unique_point(&mut hits, a, eps * 10.0);
        }
        if db.abs() <= eps {
            push_unique_point(&mut hits, b, eps * 10.0);
        }
        if (da < -eps && db > eps) || (da > eps && db < -eps) {
            let t = da / (da - db);
            push_unique_point(&mut hits, a.lerp(b, t), eps * 10.0);
        }
    }
    if hits.len() < 3 {
        return Vec::new();
    }
    let u = plane_u.normalize_or_zero();
    let v = plane_v.normalize_or_zero();
    let avg = hits.iter().copied().sum::<DVec3>() / hits.len() as f64;
    hits.sort_by(|a, b| {
        let va = *a - avg;
        let vb = *b - avg;
        let aa = va.dot(v).atan2(va.dot(u));
        let ab = vb.dot(v).atan2(vb.dot(u));
        aa.total_cmp(&ab)
    });
    hits
}

pub fn intersect_oriented_ellipsoid_with_plane_world(
    center: DVec3,
    half_extents: [f64; 3],
    q: DQuat,
    plane_origin: DVec3,
    plane_u: DVec3,
    plane_v: DVec3,
    segments: usize,
) -> Option<Vec<DVec3>> {
    if half_extents[0] <= 1e-12 || half_extents[1] <= 1e-12 || half_extents[2] <= 1e-12 {
        return None;
    }
    let segs = segments.max(3);
    let q_inv = q.inverse();
    let inv_r2 = DVec3::new(
        1.0 / (half_extents[0] * half_extents[0]),
        1.0 / (half_extents[1] * half_extents[1]),
        1.0 / (half_extents[2] * half_extents[2]),
    );
    let u = q_inv * plane_u.normalize_or_zero();
    let v = q_inv * plane_v.normalize_or_zero();
    let p0 = q_inv * (plane_origin - center);

    let a_q = (u * u * inv_r2).element_sum();
    let b_q = (u * v * inv_r2).element_sum();
    let c_q = (v * v * inv_r2).element_sum();
    let d_q = (p0 * u * inv_r2).element_sum();
    let e_q = (p0 * v * inv_r2).element_sum();
    let f_q = (p0 * p0 * inv_r2).element_sum() - 1.0;

    let det = a_q * c_q - b_q * b_q;
    if det <= 1e-18 {
        return None;
    }
    let uc = -(c_q * d_q - b_q * e_q) / det;
    let vc = -(-b_q * d_q + a_q * e_q) / det;
    let f_c = f_q + d_q * uc + e_q * vc;
    if f_c >= -1e-12 {
        return None;
    }
    let rhs = -f_c;

    let trace = a_q + c_q;
    let diff = a_q - c_q;
    let disc = (diff * diff + 4.0 * b_q * b_q).sqrt();
    let lam1 = 0.5 * (trace + disc);
    let lam2 = 0.5 * (trace - disc);
    if lam1 <= 1e-18 || lam2 <= 1e-18 {
        return None;
    }
    let theta = 0.5 * (2.0 * b_q).atan2(diff);
    let e1 = u * theta.cos() + v * theta.sin();
    let e2 = -u * theta.sin() + v * theta.cos();
    let r1 = (rhs / lam1).sqrt();
    let r2 = (rhs / lam2).sqrt();
    let ec = p0 + u * uc + v * vc;

    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let ang = TAU * (i as f64 / segs as f64);
        let local_pt = ec + e1 * (r1 * ang.cos()) + e2 * (r2 * ang.sin());
        pts.push(center + q * local_pt);
    }
    Some(pts)
}

fn push_unique_point(pts: &mut Vec<DVec3>, p: DVec3, tol: f64) {
    if !pts.iter().any(|e| e.distance(p) <= tol) {
        pts.push(p);
    }
}
