pub use crate::authoring_roi_drag::{VrRoiDragState, VrRoiDrawState};
use crate::rig::DatasetRig;
use crate::slice::VrSliceMode;
use glam::DVec3;
use m4d_annotations::{ALIGNED_AXIS_DOT_MIN, RoiShape, is_local_axis_singleton};
use m4d_render::{OverlayLine, TrackSphereInstance};
use m4d_viewer::{
    ActiveTool, DEFAULT_ACTIVE_ROI_COLOR, RoiDrawKind, RoiToolKind, ViewerSession,
    clamp_roi_translation, drag_roi_box_corner, enforce_obb_face_drag, is_roi_visible_at_t,
    line_radial_dir_3d, line_thickness_arrow_m, point_to_segment_dist_3d, rotate_roi_around_axis,
};
use std::f64::consts::TAU;

pub const VR_HANDLE_SPHERE_RADIUS_M: f64 = 0.010;
pub const VR_HANDLE_HIT_RADIUS_M: f64 = 0.025;
pub const VR_ROT_RING_HIT_RADIUS_M: f64 = 0.035;
pub const VR_ROT_RING_MIN_RADIUS_M: f64 = 0.06;
pub const VR_ROT_RING_PROXIMITY_MARGIN_M: f64 = 0.05;
pub const VR_COLLAPSED_FACE_OFFSET_M: f64 = 0.028;
const VR_LINE_PICK_RADIUS_M: f64 = 0.022;
const VR_ROT_RING_SEGMENTS: usize = 64;
const RING_COLORS: [[f32; 3]; 3] = [[0.92, 0.37, 0.37], [0.37, 0.86, 0.49], [0.37, 0.69, 0.96]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VrRoiHandle {
    LineEnd(usize),
    LineThickness,
    BoxCorner(usize),
    BoxFace { axis: usize, is_max: bool },
    Centroid,
    Rotate { axis: usize },
}

#[derive(Debug, Clone, Copy)]
pub struct VrRoiOverlayOptions {
    pub right_grip: bool,
    pub slice_mode: VrSliceMode,
    pub tip_ds: Option<DVec3>,
    pub active_tool: ActiveTool,
    pub is_drawing_roi: bool,
    pub active_drag_ring: Option<usize>,
    pub hovered_ring: Option<usize>,
}

impl Default for VrRoiOverlayOptions {
    fn default() -> Self {
        Self {
            right_grip: false,
            slice_mode: VrSliceMode::Off,
            tip_ds: None,
            active_tool: ActiveTool::Hand,
            is_drawing_roi: false,
            active_drag_ring: None,
            hovered_ring: None,
        }
    }
}

pub fn roi_tool_to_draw_kind(tool: RoiToolKind) -> RoiDrawKind {
    match tool {
        RoiToolKind::Line => RoiDrawKind::Line,
        RoiToolKind::Box => RoiDrawKind::Box,
        RoiToolKind::Ellipsoid => RoiDrawKind::Ellipsoid,
    }
}

pub fn allowed_vr_rot_axes(shape: RoiShape, dims: [u32; 3]) -> [bool; 3] {
    let singletons: Vec<usize> = (0..3).filter(|&a| dims[a] <= 1).collect();
    if singletons.len() >= 2 {
        return [false; 3];
    }
    if let Some(&wa) = singletons.first() {
        let axes = shape.local_axes();
        return [
            axes[0][wa].abs() > ALIGNED_AXIS_DOT_MIN,
            axes[1][wa].abs() > ALIGNED_AXIS_DOT_MIN,
            axes[2][wa].abs() > ALIGNED_AXIS_DOT_MIN,
        ];
    }
    [true; 3]
}

pub fn vr_rot_ring_radius_um(shape: RoiShape, rig: &DatasetRig) -> f64 {
    let h = shape.half_extents();
    let max_h = h[0].max(h[1]).max(h[2]);
    (1.18 * max_h).max(VR_ROT_RING_MIN_RADIUS_M * rig.um_per_meter())
}

pub fn vr_roi_handle_positions(
    shape: RoiShape,
    rig: &DatasetRig,
    head_fwd_ds: DVec3,
    dims: [u32; 3],
) -> Vec<(VrRoiHandle, DVec3)> {
    let um_per_m = rig.um_per_meter();
    let offset_um = VR_COLLAPSED_FACE_OFFSET_M * um_per_m;
    let mut out = Vec::new();
    let norm = shape.normalized();
    match norm {
        RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } => {
            let a = DVec3::from_array(p0);
            let b = DVec3::from_array(p1);
            out.push((VrRoiHandle::LineEnd(0), a));
            out.push((VrRoiHandle::LineEnd(1), b));
            let mid = 0.5 * (a + b);
            out.push((VrRoiHandle::Centroid, mid));
            let radial = line_radial_dir_3d(a, b, head_fwd_ds);
            let len_um = f64::from(line_thickness_arrow_m(thickness_voxels)) * um_per_m;
            out.push((VrRoiHandle::LineThickness, mid + radial * len_um));
        }
        RoiShape::Box { half_extents, .. } | RoiShape::Ellipsoid { half_extents, .. } => {
            for (idx, pos) in norm.obb_corners() {
                out.push((VrRoiHandle::BoxCorner(idx), pos));
            }
            let axes = norm.local_axes();
            for axis in 0..3 {
                if is_local_axis_singleton(&axes, axis, dims) {
                    continue;
                }
                let is_flat = half_extents[axis].abs() <= 1e-12;
                let axis_dir = axes[axis];
                for is_max in [false, true] {
                    let mut p = norm.obb_face_center(axis, is_max);
                    if is_flat {
                        p += axis_dir * if is_max { offset_um } else { -offset_um };
                    }
                    out.push((VrRoiHandle::BoxFace { axis, is_max }, p));
                }
            }
            out.push((VrRoiHandle::Centroid, DVec3::from_array(norm.centroid())));
        }
    }
    out
}

pub fn hit_test_vr_roi_handle(
    session: &ViewerSession,
    rig: &DatasetRig,
    tip_ds: DVec3,
    head_fwd_ds: DVec3,
    allow_rot_rings: bool,
) -> Option<(VrRoiHandle, DVec3)> {
    let ann = session.annotations();
    if ann.is_active_roi_locked() {
        return None;
    }
    let active = ann.active_roi()?;
    let displayed_t = session.displayed_timepoint();
    if !is_roi_visible_at_t(active.timepoint, displayed_t) {
        return None;
    }
    let dims = session.manifest().dimensions_xyz;
    let hit_r_um = VR_HANDLE_HIT_RADIUS_M * rig.um_per_meter();
    let mut best: Option<(VrRoiHandle, DVec3, f64)> = None;
    for (handle, pos) in vr_roi_handle_positions(active.shape, rig, head_fwd_ds, dims) {
        let d = pos.distance(tip_ds);
        if d <= hit_r_um && best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((handle, pos, d));
        }
    }
    if best.is_some() || !allow_rot_rings || matches!(active.shape, RoiShape::Line { .. }) {
        return best.map(|(h, p, _)| (h, p));
    }

    let norm = active.shape.normalized();
    let allowed = allowed_vr_rot_axes(norm, dims);
    let center = DVec3::from_array(norm.centroid());
    let axes = norm.local_axes();
    let r = vr_rot_ring_radius_um(norm, rig);
    let ring_hit_um = VR_ROT_RING_HIT_RADIUS_M * rig.um_per_meter();
    let mut best_ring: Option<(usize, DVec3, f64)> = None;
    for (axis, is_allowed) in allowed.iter().enumerate() {
        if !*is_allowed {
            continue;
        }
        let b0 = axes[(axis + 1) % 3];
        let b1 = axes[(axis + 2) % 3];
        let v = tip_ds - center;
        let du = v.dot(b0);
        let dv = v.dot(b1);
        let rho = (du * du + dv * dv).sqrt();
        let closest = if rho > 1e-12 {
            center + (b0 * (du / rho) + b1 * (dv / rho)) * r
        } else {
            center + b0 * r
        };
        let d = tip_ds.distance(closest);
        if d <= ring_hit_um && best_ring.is_none_or(|(_, _, bd)| d < bd) {
            best_ring = Some((axis, closest, d));
        }
    }
    best_ring.map(|(axis, p, _)| (VrRoiHandle::Rotate { axis }, p))
}

pub fn apply_vr_roi_handle_drag(
    drag: &mut VrRoiDragState,
    tip_ds: DVec3,
    rig: &DatasetRig,
    dims: [u32; 3],
    sp: [f64; 3],
) -> RoiShape {
    let ext = [
        f64::from(dims[0]) * sp[0],
        f64::from(dims[1]) * sp[1],
        f64::from(dims[2]) * sp[2],
    ];
    let clamped = [
        tip_ds.x.clamp(0.0, ext[0]),
        tip_ds.y.clamp(0.0, ext[1]),
        tip_ds.z.clamp(0.0, ext[2]),
    ];
    let start = drag.start_roi.shape.normalized();
    match (drag.handle, start) {
        (VrRoiHandle::Centroid, _) => {
            let delta = tip_ds - drag.start_tip_ds;
            clamp_roi_translation(start, delta, dims, sp)
        }
        (
            VrRoiHandle::LineEnd(idx),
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
        (VrRoiHandle::LineThickness, RoiShape::Line { p0, p1, .. }) => {
            let mid = 0.5 * (DVec3::from_array(p0) + DVec3::from_array(p1));
            let um_per_m = rig.um_per_meter().max(1e-9);
            let dist_m = ((tip_ds - mid).dot(drag.radial_dir) / um_per_m).max(0.03);
            let norm = ((dist_m - 0.03) / 0.07).clamp(0.0, 1.0);
            let thickness_voxels = (256.0f64.powf(norm)).round().clamp(1.0, 256.0) as u32;
            RoiShape::Line {
                p0,
                p1,
                thickness_voxels,
            }
        }
        (VrRoiHandle::BoxFace { axis, is_max }, RoiShape::Box { .. })
        | (VrRoiHandle::BoxFace { axis, is_max }, RoiShape::Ellipsoid { .. }) => {
            enforce_obb_face_drag(start, axis, is_max, tip_ds, dims, sp)
        }
        (VrRoiHandle::BoxCorner(idx), RoiShape::Box { .. })
        | (VrRoiHandle::BoxCorner(idx), RoiShape::Ellipsoid { .. }) => {
            drag_roi_box_corner(start, idx, tip_ds, dims, sp)
        }
        (VrRoiHandle::Rotate { .. }, RoiShape::Box { .. })
        | (VrRoiHandle::Rotate { .. }, RoiShape::Ellipsoid { .. }) => {
            let center = DVec3::from_array(start.centroid());
            let ax = drag.rot_axis;
            let v0 = drag.start_world - center;
            let v1 = tip_ds - center;
            let p0 = v0 - ax * v0.dot(ax);
            let p1 = v1 - ax * v1.dot(ax);
            if p0.length_squared() > 1e-12 && p1.length_squared() > 1e-12 {
                let sin = ax.dot(p0.cross(p1));
                let cos = p0.dot(p1);
                drag.last_delta_rad = sin.atan2(cos);
            }
            rotate_roi_around_axis(start, ax, drag.last_delta_rad)
        }
        _ => start,
    }
}

pub fn pick_saved_roi_3d(session: &ViewerSession, rig: &DatasetRig, tip_ds: DVec3) -> Option<u32> {
    if !session.annotations().show_all_rois {
        return None;
    }
    let displayed_t = session.displayed_timepoint();
    let thresh = VR_LINE_PICK_RADIUS_M * rig.um_per_meter();
    let mut best: Option<(u32, f64)> = None;
    for rec in session.annotations().roi_records() {
        if !rec.visible || !is_roi_visible_at_t(rec.timepoint, displayed_t) {
            continue;
        }
        let mut lines = Vec::new();
        m4d_viewer::push_shape_lines_3d(rec.shape, [1.0, 1.0, 1.0], &mut lines);
        for seg in lines {
            let d = point_to_segment_dist_3d(tip_ds, seg.start_world, seg.end_world);
            if d <= thresh && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((rec.id, d));
            }
        }
    }
    best.map(|(id, _)| id)
}

pub fn build_vr_roi_handles_and_guides(
    session: &ViewerSession,
    rig: &DatasetRig,
    displayed_t: u32,
    head_fwd_ds: DVec3,
    pending_p0: Option<DVec3>,
    opts: &VrRoiOverlayOptions,
) -> (Vec<OverlayLine>, Vec<TrackSphereInstance>) {
    let mut lines = Vec::new();
    let mut spheres = Vec::new();
    let r_um = (VR_HANDLE_SPHERE_RADIUS_M * rig.um_per_meter()) as f32;
    let um_per_m = rig.um_per_meter();
    let dims = session.manifest().dimensions_xyz;

    if let Some(p0) = pending_p0 {
        spheres.push(TrackSphereInstance {
            center_world: p0,
            radius_world: r_um,
            color_srgb: DEFAULT_ACTIVE_ROI_COLOR,
            pick_id: 0,
        });
    }

    let Some(active) = session.annotations().active_roi() else {
        return (lines, spheres);
    };
    if !is_roi_visible_at_t(active.timepoint, displayed_t) {
        return (lines, spheres);
    }
    if session.annotations().is_active_roi_locked() {
        return (lines, spheres);
    }

    for (handle, pos) in vr_roi_handle_positions(active.shape, rig, head_fwd_ds, dims) {
        let color = match handle {
            VrRoiHandle::Centroid => [1.0, 0.45, 0.15],
            VrRoiHandle::LineThickness => [0.25, 0.95, 1.0],
            VrRoiHandle::BoxFace { .. } => [0.4, 0.9, 1.0],
            VrRoiHandle::BoxCorner(_) | VrRoiHandle::LineEnd(_) => [1.0, 0.95, 0.3],
            VrRoiHandle::Rotate { .. } => continue,
        };
        spheres.push(TrackSphereInstance {
            center_world: pos,
            radius_world: r_um,
            color_srgb: color,
            pick_id: 0,
        });
    }

    if !opts.is_drawing_roi
        && pending_p0.is_none()
        && matches!(opts.active_tool, ActiveTool::Hand | ActiveTool::Roi(_))
        && !matches!(active.shape, RoiShape::Line { .. })
    {
        let norm = active.shape.normalized();
        let center = DVec3::from_array(norm.centroid());
        let ring_r = vr_rot_ring_radius_um(norm, rig);
        let proximity = opts.tip_ds.is_some_and(|t| {
            t.distance(center) <= ring_r + VR_ROT_RING_PROXIMITY_MARGIN_M * um_per_m
        });
        let bright_all = opts.right_grip && opts.slice_mode == VrSliceMode::Off;
        if bright_all || opts.active_drag_ring.is_some() || proximity {
            let allowed = allowed_vr_rot_axes(norm, dims);
            let axes = norm.local_axes();
            for (axis, is_allowed) in allowed.iter().enumerate() {
                if !*is_allowed {
                    continue;
                }
                let bright = bright_all
                    || opts.active_drag_ring == Some(axis)
                    || opts.hovered_ring == Some(axis);
                let scale = if bright { 1.0 } else { 0.42 };
                let color_srgb = [
                    RING_COLORS[axis][0] * scale,
                    RING_COLORS[axis][1] * scale,
                    RING_COLORS[axis][2] * scale,
                ];
                let b0 = axes[(axis + 1) % 3];
                let b1 = axes[(axis + 2) % 3];
                for i in 0..VR_ROT_RING_SEGMENTS {
                    let t0 = (i as f64 / VR_ROT_RING_SEGMENTS as f64) * TAU;
                    let t1 = ((i + 1) as f64 / VR_ROT_RING_SEGMENTS as f64) * TAU;
                    lines.push(OverlayLine {
                        start_world: center + (b0 * t0.cos() + b1 * t0.sin()) * ring_r,
                        end_world: center + (b0 * t1.cos() + b1 * t1.sin()) * ring_r,
                        color_srgb,
                    });
                }
            }
        }
    }

    if let RoiShape::Line {
        p0,
        p1,
        thickness_voxels,
    } = active.shape
    {
        let mid = 0.5 * (DVec3::from_array(p0) + DVec3::from_array(p1));
        let radial = line_radial_dir_3d(DVec3::from_array(p0), DVec3::from_array(p1), head_fwd_ds);
        let len_m = f64::from(line_thickness_arrow_m(thickness_voxels));
        let tip = mid + radial * (len_m * um_per_m);
        lines.push(OverlayLine {
            start_world: mid,
            end_world: tip,
            color_srgb: [0.25, 0.95, 1.0],
        });
        let tick_dir = (DVec3::from_array(p1) - DVec3::from_array(p0)).normalize_or(DVec3::X);
        let tick_half = 0.008 * um_per_m;
        for step in [0.25, 0.5, 0.75] {
            let p = mid + radial * (len_m * step * um_per_m);
            lines.push(OverlayLine {
                start_world: p - tick_dir * tick_half,
                end_world: p + tick_dir * tick_half,
                color_srgb: [0.25, 0.95, 1.0],
            });
        }
    }

    (lines, spheres)
}
