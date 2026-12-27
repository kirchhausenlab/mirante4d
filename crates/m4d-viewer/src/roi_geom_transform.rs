use crate::roi_geom_edit::{is_aabb_inside_extent, ray_slab_interval, snap_center_to_extent};
use glam::{DQuat, DVec3};
use m4d_annotations::{RoiShape, canonical_quat};

pub fn clamp_roi_translation(
    shape: RoiShape,
    delta: DVec3,
    dims: [u32; 3],
    sp: [f64; 3],
) -> RoiShape {
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let mut d = delta.to_array();
    for a in 0..3 {
        if dims[a] <= 1 {
            d[a] = 0.0;
        }
    }
    match shape.normalized() {
        RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } => {
            let (aabb_min, aabb_max) = shape.aabb();
            for a in 0..3 {
                if dims[a] > 1 {
                    let min_d = -aabb_min[a];
                    let max_d = ext[a] - aabb_max[a];
                    d[a] = d[a].clamp(min_d.min(max_d), min_d.max(max_d));
                }
            }
            RoiShape::Line {
                p0: [p0[0] + d[0], p0[1] + d[1], p0[2] + d[2]],
                p1: [p1[0] + d[0], p1[1] + d[1], p1[2] + d[2]],
                thickness_voxels,
            }
        }
        RoiShape::Box {
            center,
            half_extents,
            rotation,
        } => {
            let next_c = clamp_box_center_translation(shape, center, d, dims, ext);
            RoiShape::Box {
                center: next_c,
                half_extents,
                rotation,
            }
        }
        RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        } => {
            let next_c = clamp_box_center_translation(shape, center, d, dims, ext);
            RoiShape::Ellipsoid {
                center: next_c,
                half_extents,
                rotation,
            }
        }
    }
}

fn clamp_box_center_translation(
    shape: RoiShape,
    center: [f64; 3],
    mut d: [f64; 3],
    dims: [u32; 3],
    ext: [f64; 3],
) -> [f64; 3] {
    if shape.is_axis_aligned_box_frame() && is_aabb_inside_extent(shape, ext) {
        let (aabb_min, aabb_max) = shape.aabb();
        for a in 0..3 {
            if dims[a] > 1 {
                let min_d = -aabb_min[a];
                let max_d = ext[a] - aabb_max[a];
                d[a] = d[a].clamp(min_d.min(max_d), min_d.max(max_d));
            }
        }
        [center[0] + d[0], center[1] + d[1], center[2] + d[2]]
    } else {
        [
            if dims[0] <= 1 {
                center[0]
            } else {
                (center[0] + d[0]).clamp(0.0, ext[0])
            },
            if dims[1] <= 1 {
                center[1]
            } else {
                (center[1] + d[1]).clamp(0.0, ext[1])
            },
            if dims[2] <= 1 {
                center[2]
            } else {
                (center[2] + d[2]).clamp(0.0, ext[2])
            },
        ]
    }
}

pub fn clamp_roi_translation_in_plane(
    shape: RoiShape,
    mut d_plane: DVec3,
    dims: [u32; 3],
    sp: [f64; 3],
) -> RoiShape {
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let ext_vec = DVec3::from_array(ext);
    let mut d_arr = d_plane.to_array();
    for a in 0..3 {
        if dims[a] <= 1 {
            d_arr[a] = 0.0;
        }
    }
    d_plane = DVec3::from_array(d_arr);
    if d_plane.length_squared() <= 1e-24 {
        return shape.normalized();
    }
    match shape.normalized() {
        RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } => {
            let p0v = DVec3::from_array(p0).clamp(DVec3::ZERO, ext_vec);
            let p1v = DVec3::from_array(p1).clamp(DVec3::ZERO, ext_vec);
            let (Some((_, t0)), Some((_, t1))) = (
                ray_slab_interval(p0v, d_plane, ext),
                ray_slab_interval(p1v, d_plane, ext),
            ) else {
                return shape.normalized();
            };
            let alpha = t0.min(t1).clamp(0.0, 1.0);
            let off = d_plane * alpha;
            RoiShape::Line {
                p0: snap_center_to_extent(p0v + off, ext).to_array(),
                p1: snap_center_to_extent(p1v + off, ext).to_array(),
                thickness_voxels,
            }
        }
        RoiShape::Box {
            center,
            half_extents,
            rotation,
        } => {
            let next_c = translate_box_in_plane(shape, center, d_plane, ext);
            RoiShape::Box {
                center: next_c,
                half_extents,
                rotation,
            }
        }
        RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        } => {
            let next_c = translate_box_in_plane(shape, center, d_plane, ext);
            RoiShape::Ellipsoid {
                center: next_c,
                half_extents,
                rotation,
            }
        }
    }
}

fn translate_box_in_plane(
    shape: RoiShape,
    center: [f64; 3],
    d_plane: DVec3,
    ext: [f64; 3],
) -> [f64; 3] {
    let c_vec = DVec3::from_array(center);
    let ext_vec = DVec3::from_array(ext);
    let alpha = if shape.is_axis_aligned_box_frame() && is_aabb_inside_extent(shape, ext) {
        let (mn, mx) = shape.aabb();
        let avail = [
            (ext[0] - (mx[0] - mn[0])).max(0.0),
            (ext[1] - (mx[1] - mn[1])).max(0.0),
            (ext[2] - (mx[2] - mn[2])).max(0.0),
        ];
        let mn_c = DVec3::new(
            mn[0].clamp(0.0, avail[0]),
            mn[1].clamp(0.0, avail[1]),
            mn[2].clamp(0.0, avail[2]),
        );
        let Some((_, t_max)) = ray_slab_interval(mn_c, d_plane, avail) else {
            return center;
        };
        t_max.clamp(0.0, 1.0)
    } else {
        let Some((_, t_max)) = ray_slab_interval(c_vec.clamp(DVec3::ZERO, ext_vec), d_plane, ext)
        else {
            return center;
        };
        t_max.clamp(0.0, 1.0)
    };
    snap_center_to_extent(c_vec + d_plane * alpha, ext).to_array()
}

pub fn rotate_roi_around_axis(shape: RoiShape, world_axis: DVec3, delta_rad: f64) -> RoiShape {
    let norm = shape.normalized();
    let axis = world_axis.normalize_or_zero();
    if axis.length_squared() < 0.5 || !delta_rad.is_finite() {
        return norm;
    }
    let dq = DQuat::from_axis_angle(axis, delta_rad);
    match norm {
        RoiShape::Line { .. } => norm,
        RoiShape::Box {
            center,
            half_extents,
            rotation,
        } => {
            let next_q = canonical_quat((dq * DQuat::from_array(rotation)).normalize().to_array());
            RoiShape::Box {
                center,
                half_extents,
                rotation: next_q,
            }
        }
        RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        } => {
            let next_q = canonical_quat((dq * DQuat::from_array(rotation)).normalize().to_array());
            RoiShape::Ellipsoid {
                center,
                half_extents,
                rotation: next_q,
            }
        }
    }
}

pub(crate) fn rebuild_oriented(
    is_box: bool,
    center: [f64; 3],
    half_extents: [f64; 3],
    rotation: [f64; 4],
) -> RoiShape {
    if is_box {
        RoiShape::Box {
            center,
            half_extents,
            rotation,
        }
        .normalized()
    } else {
        RoiShape::Ellipsoid {
            center,
            half_extents,
            rotation,
        }
        .normalized()
    }
}
