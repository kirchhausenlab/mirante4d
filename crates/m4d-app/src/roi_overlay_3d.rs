use crate::roi_interact_state::{ActiveRoiGesture, RoiHandleKind, RoiInteractState};
use crate::roi_overlay_draw::{active_roi_color, draw_dashed_line, draw_diamond, draw_voxel_badge};
use egui::{Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::{DVec3, Vec4};
use m4d_annotations::{ALIGNED_AXIS_DOT_MIN, RoiShape, is_local_axis_singleton};
use m4d_render::{CameraView, OverlayLine, Projection};
use m4d_viewer::{
    ActiveTool, PanelKind, ViewerSession, is_roi_visible_at_t, line_radial_dir_3d,
    line_thickness_arrow_px, push_shape_lines_3d,
};
use std::f64::consts::TAU;

pub(crate) const HANDLE_HIT_PX: f32 = 10.0;
pub(crate) const ROT_RING_HIT_PX: f32 = 8.0;
const FLAT_FACE_OFFSET_PX: f32 = 14.0;
const ROT_RING_SEGMENTS: usize = 64;
const RING_COLORS: [Color32; 3] = [
    Color32::from_rgb(235, 95, 95),
    Color32::from_rgb(95, 220, 125),
    Color32::from_rgb(95, 175, 245),
];

pub(crate) fn project_world(view: &CameraView, rect: Rect, world: DVec3) -> Option<Pos2> {
    let vp_mat = view.camera_relative_view_proj();
    let rel = (world - view.eye_world).as_vec3();
    let clip = vp_mat * Vec4::new(rel.x, rel.y, rel.z, 1.0);
    if clip.w <= 1e-5 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if ndc.z < -1.0 || ndc.z > 1.0 {
        return None;
    }
    let u = (ndc.x + 1.0) * 0.5;
    let v = (1.0 - ndc.y) * 0.5;
    Some(Pos2::new(
        rect.left() + u * rect.width(),
        rect.top() + v * rect.height(),
    ))
}

pub(crate) fn project_world_clipped_seg(
    view: &CameraView,
    rect: Rect,
    a: DVec3,
    b: DVec3,
) -> Option<(Pos2, Pos2)> {
    let fwd = view.forward();
    let near = view.near.max(1e-4);
    let da = (a - view.eye_world).dot(fwd);
    let db = (b - view.eye_world).dot(fwd);
    if da < near && db < near {
        return None;
    }
    let (ca, cb) = if da < near {
        let t = ((near - da) / (db - da)).clamp(0.0, 1.0);
        (a.lerp(b, t), b)
    } else if db < near {
        let t = ((near - db) / (da - db)).clamp(0.0, 1.0);
        (a, b.lerp(a, t))
    } else {
        (a, b)
    };
    Some((
        project_world(view, rect, ca)?,
        project_world(view, rect, cb)?,
    ))
}

pub(crate) fn pixel_ray(view: &CameraView, rect: Rect, vp: [u32; 2], pos: Pos2) -> (DVec3, DVec3) {
    let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
    let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
    let (ro_rel, rd_f32) = view.pixel_ray_camera_relative(px, py);
    (
        view.eye_world + ro_rel.as_dvec3(),
        rd_f32.as_dvec3().normalize_or_zero(),
    )
}

fn world_per_px(view: &CameraView, rect: Rect, center: DVec3) -> f64 {
    let h_px = f64::from(rect.height().max(1.0));
    match view.projection {
        Projection::Orthographic { half_height } => (half_height * 2.0) / h_px,
        Projection::Perspective { vertical_fov_rad } => {
            let depth = (center - view.eye_world).dot(view.forward()).max(1e-4);
            (2.0 * depth * (vertical_fov_rad * 0.5).tan()) / h_px
        }
        Projection::Frustum {
            tan_bottom,
            tan_top,
            ..
        } => {
            let depth = (center - view.eye_world).dot(view.forward()).max(1e-4);
            (depth * (tan_top - tan_bottom).abs()) / h_px
        }
    }
}

pub(crate) fn rotation_ring_radius(shape: RoiShape, view: &CameraView, rect: Rect) -> f64 {
    let center = DVec3::from_array(shape.centroid());
    let wpp = world_per_px(view, rect, center);
    let h = shape.half_extents();
    let max_h = h[0].max(h[1]).max(h[2]);
    let min_r = 36.0 * wpp;
    let max_r = (f64::from(rect.width().min(rect.height())) * 0.42 * wpp).max(min_r);
    (max_h * 1.18).clamp(min_r, max_r)
}

pub(crate) fn allowed_3d_rot_axes(shape: RoiShape, dims: [u32; 3]) -> [bool; 3] {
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

pub(crate) fn roi_3d_handles(
    shape: RoiShape,
    view: &CameraView,
    rect: Rect,
    dims: [u32; 3],
) -> Vec<(RoiHandleKind, Pos2, DVec3)> {
    let mut out = Vec::new();
    let cam_fwd = view.forward();
    let norm = shape.normalized();
    match norm {
        RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } => {
            let a = DVec3::from_array(p0);
            let b = DVec3::from_array(p1);
            if let Some(s) = project_world(view, rect, a) {
                out.push((RoiHandleKind::LineEnd(0), s, a));
            }
            if let Some(s) = project_world(view, rect, b) {
                out.push((RoiHandleKind::LineEnd(1), s, b));
            }
            let mid = 0.5 * (a + b);
            if let Some(mid_s) = project_world(view, rect, mid) {
                out.push((RoiHandleKind::Centroid, mid_s, mid));
                let rad = line_radial_dir_3d(a, b, cam_fwd);
                if let Some(s1) = project_world(view, rect, mid + rad) {
                    let sdir = (s1 - mid_s).normalized();
                    if sdir.length_sq() > 0.25 {
                        let len = line_thickness_arrow_px(thickness_voxels);
                        out.push((RoiHandleKind::LineThickness, mid_s + sdir * len, mid));
                    }
                }
            }
        }
        RoiShape::Box { half_extents, .. } | RoiShape::Ellipsoid { half_extents, .. } => {
            for (idx, pos) in norm.obb_corners() {
                if let Some(s) = project_world(view, rect, pos) {
                    out.push((RoiHandleKind::BoxCorner(idx), s, pos));
                }
            }
            let axes = norm.local_axes();
            for axis in 0..3 {
                if is_local_axis_singleton(&axes, axis, dims) {
                    continue;
                }
                let axis_dir = axes[axis];
                if cam_fwd.dot(axis_dir).abs() > 0.96 {
                    continue;
                }
                let is_flat = half_extents[axis].abs() <= 1e-12;
                for is_max in [false, true] {
                    let p = norm.obb_face_center(axis, is_max);
                    if let Some(mut s) = project_world(view, rect, p) {
                        if is_flat {
                            let sign = if is_max { 1.0 } else { -1.0 };
                            if let Some(s1) = project_world(view, rect, p + axis_dir * sign) {
                                let d = (s1 - s).normalized();
                                if d.length_sq() > 0.25 {
                                    s += d * FLAT_FACE_OFFSET_PX;
                                }
                            }
                        }
                        out.push((RoiHandleKind::BoxFace { axis, is_max }, s, p));
                    }
                }
            }
            let c = DVec3::from_array(norm.centroid());
            if let Some(s) = project_world(view, rect, c) {
                out.push((RoiHandleKind::Centroid, s, c));
            }
        }
    }
    out
}

pub(crate) fn hit_test_rot_ring_3d(
    shape: RoiShape,
    view: &CameraView,
    rect: Rect,
    dims: [u32; 3],
    pos: Pos2,
) -> Option<(usize, DVec3)> {
    if matches!(shape, RoiShape::Line { .. }) {
        return None;
    }
    let norm = shape.normalized();
    let allowed = allowed_3d_rot_axes(norm, dims);
    let center = DVec3::from_array(norm.centroid());
    let axes = norm.local_axes();
    let r = rotation_ring_radius(norm, view, rect);
    let fwd = view.forward();
    let mut best: Option<(usize, DVec3, f64)> = None;
    for (axis, is_allowed) in allowed.iter().enumerate() {
        if !*is_allowed {
            continue;
        }
        let b0 = axes[(axis + 1) % 3];
        let b1 = axes[(axis + 2) % 3];
        for i in 0..ROT_RING_SEGMENTS {
            let t0 = (i as f64 / ROT_RING_SEGMENTS as f64) * TAU;
            let t1 = ((i + 1) as f64 / ROT_RING_SEGMENTS as f64) * TAU;
            let w0 = center + (b0 * t0.cos() + b1 * t0.sin()) * r;
            let w1 = center + (b0 * t1.cos() + b1 * t1.sin()) * r;
            let Some((sa, sb)) = project_world_clipped_seg(view, rect, w0, w1) else {
                continue;
            };
            let ab = sb - sa;
            let denom = ab.length_sq();
            let frac = if denom > 1e-6 {
                ((pos - sa).dot(ab) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let closest_s = sa + ab * frac;
            if pos.distance(closest_s) <= ROT_RING_HIT_PX {
                let hit_w = w0.lerp(w1, f64::from(frac));
                let depth = (hit_w - view.eye_world).dot(fwd);
                if best.is_none_or(|(_, _, bd)| depth < bd) {
                    best = Some((axis, hit_w, depth));
                }
            }
        }
    }
    best.map(|(axis, w, _)| (axis, w))
}

pub fn draw_roi_3d_overlays(
    painter: &egui::Painter,
    session: &ViewerSession,
    roi_interact: &RoiInteractState,
    rect: Rect,
    vp: [u32; 2],
    ctrl_held: bool,
) {
    let ann = session.annotations();
    let view = session.state().camera.to_camera_view(vp);
    let dims = session.manifest().dimensions_xyz;
    let sp = session.manifest().effective_spacing_micrometers();
    let displayed_t = session.displayed_timepoint();

    if ann.show_all_rois && ann.show_roi_labels {
        for rec in ann.roi_records() {
            if !rec.visible || !is_roi_visible_at_t(rec.timepoint, displayed_t) {
                continue;
            }
            let c = DVec3::from_array(rec.shape.centroid());
            if let Some(s) = project_world(&view, rect, c) {
                let col = Color32::from_rgb(rec.color_rgb[0], rec.color_rgb[1], rec.color_rgb[2]);
                painter.text(
                    s + Vec2::new(6.0, -6.0),
                    Align2::LEFT_BOTTOM,
                    &rec.name,
                    FontId::proportional(11.0),
                    col,
                );
            }
        }
    }

    if let Some(active) = ann.active_roi()
        && is_roi_visible_at_t(active.timepoint, displayed_t)
    {
        let col = active_roi_color();
        match active.shape {
            RoiShape::Ellipsoid {
                center,
                half_extents,
                rotation,
            } => {
                let mut lines: Vec<OverlayLine> = Vec::new();
                push_shape_lines_3d(
                    RoiShape::Box {
                        center,
                        half_extents,
                        rotation,
                    },
                    [1.0, 1.0, 1.0],
                    &mut lines,
                );
                let guide = Stroke::new(1.0, col.gamma_multiply(0.55));
                for seg in lines {
                    if let (Some(a), Some(b)) = (
                        project_world(&view, rect, seg.start_world),
                        project_world(&view, rect, seg.end_world),
                    ) {
                        draw_dashed_line(painter, a, b, guide, 4.0, 4.0);
                    }
                }
            }
            RoiShape::Line {
                p0,
                p1,
                thickness_voxels,
            } if thickness_voxels > 1 => {
                let a = DVec3::from_array(p0);
                let b = DVec3::from_array(p1);
                let rad = line_radial_dir_3d(a, b, view.forward());
                let half_w = 0.5
                    * f64::from(thickness_voxels)
                    * (rad.x.abs() * sp[0] + rad.y.abs() * sp[1] + rad.z.abs() * sp[2]);
                let guide = Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 230, 255, 160));
                for sign in [-1.0, 1.0] {
                    let off = rad * (sign * half_w);
                    if let (Some(sa), Some(sb)) = (
                        project_world(&view, rect, a + off),
                        project_world(&view, rect, b + off),
                    ) {
                        draw_dashed_line(painter, sa, sb, guide, 5.0, 4.0);
                    }
                }
            }
            _ => {}
        }

        if !ann.is_active_roi_locked() {
            let active_tool = session.state().active_tool;
            let dragging_rot = match &roi_interact.roi_gesture {
                Some(ActiveRoiGesture::Handle(h)) if h.panel == PanelKind::Volume3D => {
                    match h.handle {
                        RoiHandleKind::Rotate3d { axis } => Some((axis, h.drag_angle_deg)),
                        _ => None,
                    }
                }
                _ => None,
            };
            let is_drawing = matches!(roi_interact.roi_gesture, Some(ActiveRoiGesture::Draw(_)));
            let pending_drawing =
                roi_interact.pending_p0.is_some() && matches!(active_tool, ActiveTool::Roi(_));
            let show_rot_rings = matches!(active_tool, ActiveTool::Hand | ActiveTool::Roi(_))
                && !is_drawing
                && !pending_drawing
                && (ctrl_held || dragging_rot.is_some())
                && !matches!(active.shape, RoiShape::Line { .. });

            if show_rot_rings {
                let norm = active.shape.normalized();
                let allowed = allowed_3d_rot_axes(norm, dims);
                let center = DVec3::from_array(norm.centroid());
                let axes = norm.local_axes();
                let r = rotation_ring_radius(norm, &view, rect);
                let hovered_axis = match roi_interact.roi_hover_handle {
                    Some((PanelKind::Volume3D, RoiHandleKind::Rotate3d { axis })) => Some(axis),
                    _ => None,
                };
                for (axis, is_allowed) in allowed.iter().enumerate() {
                    if !*is_allowed {
                        continue;
                    }
                    let (width, alpha) = match dragging_rot {
                        Some((da, _)) if da == axis => (3.0, 1.0),
                        Some(_) => (1.5, 0.35),
                        None if hovered_axis == Some(axis) => (2.6, 1.0),
                        None => (1.8, 0.85),
                    };
                    let stroke = Stroke::new(width, RING_COLORS[axis].gamma_multiply(alpha));
                    let b0 = axes[(axis + 1) % 3];
                    let b1 = axes[(axis + 2) % 3];
                    for i in 0..ROT_RING_SEGMENTS {
                        let t0 = (i as f64 / ROT_RING_SEGMENTS as f64) * TAU;
                        let t1 = ((i + 1) as f64 / ROT_RING_SEGMENTS as f64) * TAU;
                        let w0 = center + (b0 * t0.cos() + b1 * t0.sin()) * r;
                        let w1 = center + (b0 * t1.cos() + b1 * t1.sin()) * r;
                        if let Some((sa, sb)) = project_world_clipped_seg(&view, rect, w0, w1) {
                            painter.line_segment([sa, sb], stroke);
                        }
                    }
                }
                if let Some((_, Some(deg))) = dragging_rot
                    && let Some(cs) = project_world(&view, rect, center)
                {
                    draw_voxel_badge(painter, cs, &format!("{deg:+.1}°"));
                }
            }

            let handles = roi_3d_handles(active.shape, &view, rect, dims);
            let mut thickness_tip = None;
            let mut mid_pt = None;
            for (h, s, _) in handles {
                match h {
                    RoiHandleKind::LineEnd(_) | RoiHandleKind::BoxCorner(_) => {
                        let hr = Rect::from_center_size(s, Vec2::splat(7.0));
                        painter.rect_filled(hr, 0.0, col);
                        painter.rect_stroke(
                            hr,
                            0.0,
                            Stroke::new(1.0, Color32::BLACK),
                            StrokeKind::Outside,
                        );
                    }
                    RoiHandleKind::BoxFace { .. } => {
                        draw_diamond(
                            painter,
                            s,
                            5.0,
                            Color32::from_rgb(70, 230, 255),
                            Stroke::new(1.0, Color32::BLACK),
                        );
                    }
                    RoiHandleKind::Centroid => {
                        mid_pt = Some(s);
                        painter.circle_filled(s, 4.0, Color32::from_rgb(255, 130, 40));
                        painter.circle_stroke(s, 4.0, Stroke::new(1.0, Color32::BLACK));
                    }
                    RoiHandleKind::LineThickness => {
                        thickness_tip = Some(s);
                    }
                    RoiHandleKind::Rotate2d { .. } | RoiHandleKind::Rotate3d { .. } => {}
                }
            }
            if let (Some(mid_s), Some(tip_s)) = (mid_pt, thickness_tip)
                && let RoiShape::Line {
                    thickness_voxels, ..
                } = active.shape
            {
                let cyan = Color32::from_rgb(70, 230, 255);
                painter.line_segment([mid_s, tip_s], Stroke::new(1.6, cyan));
                painter.circle_filled(tip_s, 4.5, cyan);
                painter.circle_stroke(tip_s, 4.5, Stroke::new(1.0, Color32::BLACK));
                let dragging_t = matches!(
                    &roi_interact.roi_gesture,
                    Some(ActiveRoiGesture::Handle(h)) if h.handle == RoiHandleKind::LineThickness
                );
                if dragging_t || thickness_voxels > 1 {
                    draw_voxel_badge(painter, tip_s, &format!("{thickness_voxels} vox"));
                }
            }
        }
    }

    if let Some(pending) = &roi_interact.pending_p0
        && let Some(s) = project_world(&view, rect, pending.p0)
    {
        painter.circle_filled(s, 4.5, active_roi_color());
        painter.circle_stroke(s, 4.5, Stroke::new(1.0, Color32::BLACK));
    }

    if let Some(hover_w) = roi_interact.plot_hover_world
        && let Some(s) = project_world(&view, rect, hover_w)
    {
        let cyan = Color32::from_rgb(70, 230, 255);
        painter.circle_stroke(s, 6.0, Stroke::new(1.8, Color32::BLACK));
        painter.circle_stroke(s, 6.0, Stroke::new(1.2, cyan));
        painter.add(Shape::line_segment(
            [s + Vec2::new(-9.0, 0.0), s + Vec2::new(9.0, 0.0)],
            Stroke::new(1.2, cyan),
        ));
        painter.add(Shape::line_segment(
            [s + Vec2::new(0.0, -9.0), s + Vec2::new(0.0, 9.0)],
            Stroke::new(1.2, cyan),
        ));
    }
}
