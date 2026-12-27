use crate::roi_handles_2d::{line_radial_dir_2d, plane_to_screen, roi_2d_handles};
use crate::roi_interact_state::{ActiveRoiGesture, RoiHandleKind, RoiInteractState};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::DVec3;
use m4d_annotations::RoiShape;
use m4d_render::SlicePlane;
use m4d_viewer::{
    ActiveTool, DEFAULT_ACTIVE_ROI_COLOR, PanelKind, RoiDrawKind, RoiToolKind, SliceRoiPolyline,
    ViewerSession, intersect_roi_with_plane, is_roi_visible_at_t,
};

pub(crate) fn active_roi_color() -> Color32 {
    Color32::from_rgb(
        (DEFAULT_ACTIVE_ROI_COLOR[0] * 255.0) as u8,
        (DEFAULT_ACTIVE_ROI_COLOR[1] * 255.0) as u8,
        (DEFAULT_ACTIVE_ROI_COLOR[2] * 255.0) as u8,
    )
}

pub(crate) fn roi_tool_draw_kind(tool: RoiToolKind) -> RoiDrawKind {
    match tool {
        RoiToolKind::Line => RoiDrawKind::Line,
        RoiToolKind::Box => RoiDrawKind::Box,
        RoiToolKind::Ellipsoid => RoiDrawKind::Ellipsoid,
    }
}

pub(crate) fn thickness_from_arrow_px(px: f32) -> u32 {
    let norm = ((px - 18.0) / 62.0).clamp(0.0, 1.0);
    256.0f32.powf(norm).round().clamp(1.0, 256.0) as u32
}

pub(crate) fn draw_dashed_line(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    stroke: Stroke,
    dash: f32,
    gap: f32,
) {
    let delta = b - a;
    let len = delta.length();
    if len <= 1e-3 {
        return;
    }
    let dir = delta / len;
    let mut dist = 0.0f32;
    while dist < len {
        let end = (dist + dash).min(len);
        painter.line_segment([a + dir * dist, a + dir * end], stroke);
        dist += dash + gap;
    }
}

pub(crate) fn draw_diamond(
    painter: &egui::Painter,
    c: Pos2,
    r: f32,
    fill: Color32,
    stroke: Stroke,
) {
    let pts = vec![
        Pos2::new(c.x, c.y - r),
        Pos2::new(c.x + r, c.y),
        Pos2::new(c.x, c.y + r),
        Pos2::new(c.x - r, c.y),
    ];
    painter.add(Shape::convex_polygon(pts, fill, stroke));
}

pub(crate) fn draw_voxel_badge(painter: &egui::Painter, pos: Pos2, text: &str) {
    let font = FontId::monospace(11.0);
    let galley = painter.layout_no_wrap(text.to_string(), font, Color32::WHITE);
    let pad = Vec2::new(5.0, 2.0);
    let bg = Rect::from_min_size(
        pos + Vec2::new(8.0, -galley.size().y * 0.5 - pad.y),
        galley.size() + pad * 2.0,
    );
    painter.rect_filled(
        bg,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(15, 20, 24, 220),
    );
    painter.rect_stroke(
        bg,
        CornerRadius::same(3),
        Stroke::new(1.0, Color32::from_rgb(70, 230, 255)),
        StrokeKind::Inside,
    );
    painter.galley(bg.min + pad, galley, Color32::WHITE);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_roi_2d_overlays(
    painter: &egui::Painter,
    session: &ViewerSession,
    roi_interact: &RoiInteractState,
    kind: PanelKind,
    rect: Rect,
    vp: [u32; 2],
    ctrl_held: bool,
) {
    let ann = session.annotations();
    let plane = session.state().slices.to_slice_plane(kind, vp);
    let dims = session.manifest().dimensions_xyz;
    let sp = session.manifest().effective_spacing_micrometers();
    let displayed_t = session.displayed_timepoint();
    let linked_id = ann.active_roi().and_then(|a| a.linked_saved_id);

    if ann.show_all_rois {
        for rec in ann.roi_records() {
            if !rec.visible || !is_roi_visible_at_t(rec.timepoint, displayed_t) {
                continue;
            }
            if linked_id == Some(rec.id) {
                continue;
            }
            let col = Color32::from_rgb(rec.color_rgb[0], rec.color_rgb[1], rec.color_rgb[2]);
            draw_shape_on_plane(
                painter, rec.shape, &plane, rect, vp, dims, sp, col, 1.5, false,
            );
            if ann.show_roi_labels
                && let Some(poly) = intersect_roi_with_plane(rec.shape, &plane, dims, sp)
            {
                let first = match poly {
                    SliceRoiPolyline::Open(v) | SliceRoiPolyline::Closed(v) => v.first().copied(),
                };
                if let Some(p) = first {
                    let s = plane_to_screen(&plane, rect, vp, p);
                    painter.text(
                        s + Vec2::new(4.0, -6.0),
                        Align2::LEFT_BOTTOM,
                        &rec.name,
                        FontId::proportional(11.0),
                        col,
                    );
                }
            }
        }
    }

    if let Some(active) = ann.active_roi()
        && is_roi_visible_at_t(active.timepoint, displayed_t)
    {
        let col = active_roi_color();
        draw_shape_on_plane(
            painter,
            active.shape,
            &plane,
            rect,
            vp,
            dims,
            sp,
            col,
            2.0,
            true,
        );
        if !ann.is_active_roi_locked() {
            let dragging_rotate_here = matches!(
                &roi_interact.roi_gesture,
                Some(ActiveRoiGesture::Handle(h))
                    if h.panel == kind && matches!(h.handle, RoiHandleKind::Rotate2d { .. })
            );
            let active_rotate_edge = match &roi_interact.roi_gesture {
                Some(ActiveRoiGesture::Handle(h)) if h.panel == kind => match h.handle {
                    RoiHandleKind::Rotate2d {
                        edge_axis,
                        edge_is_max,
                    } => Some((edge_axis, edge_is_max)),
                    _ => None,
                },
                _ => None,
            };
            let show_rot_gizmo = (ctrl_held || dragging_rotate_here)
                && matches!(
                    session.state().active_tool,
                    ActiveTool::Hand | ActiveTool::Roi(_)
                )
                && !matches!(roi_interact.roi_gesture, Some(ActiveRoiGesture::Draw(_)))
                && roi_interact.pending_p0.is_none();

            let handles = roi_2d_handles(
                active.shape,
                &plane,
                rect,
                vp,
                dims,
                sp,
                show_rot_gizmo,
                active_rotate_edge,
            );
            let mut thickness_tip = None;
            let mut mid_pt = None;
            let mut rotate_info: Option<(Pos2, Pos2)> = None;
            for (h, s, w) in handles {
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
                    RoiHandleKind::Rotate2d { .. } => {
                        let edge_s = plane_to_screen(&plane, rect, vp, w);
                        rotate_info = Some((edge_s, s));
                    }
                    RoiHandleKind::Rotate3d { .. } => {}
                }
            }
            if let Some((edge_s, rot_s)) = rotate_info {
                let accent = Color32::from_rgb(95, 220, 125);
                painter.line_segment([edge_s, rot_s], Stroke::new(1.6, accent));
                painter.circle_filled(rot_s, 5.0, accent);
                painter.circle_stroke(rot_s, 5.0, Stroke::new(1.0, Color32::BLACK));
                if let Some(ActiveRoiGesture::Handle(h)) = &roi_interact.roi_gesture
                    && h.panel == kind
                    && matches!(h.handle, RoiHandleKind::Rotate2d { .. })
                    && let Some(deg) = h.drag_angle_deg
                {
                    draw_voxel_badge(painter, rot_s, &format!("{deg:+.1}°"));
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
                    Some(ActiveRoiGesture::Handle(h))
                        if h.panel == kind && h.handle == RoiHandleKind::LineThickness
                );
                if dragging_t || thickness_voxels > 1 {
                    draw_voxel_badge(painter, tip_s, &format!("{thickness_voxels} vox"));
                }
            }
        }
    }

    if let Some(pending) = &roi_interact.pending_p0 {
        let s = plane_to_screen(&plane, rect, vp, pending.p0);
        painter.circle_filled(s, 4.5, active_roi_color());
        painter.circle_stroke(s, 4.5, Stroke::new(1.0, Color32::BLACK));
    }

    if let Some(hover_w) = roi_interact.plot_hover_world {
        let n = plane.normal().normalize_or_zero();
        let eps = 0.5
            * sp.iter()
                .zip(n.to_array())
                .map(|(s, ni)| s * ni.abs())
                .sum::<f64>();
        if (hover_w - plane.origin_world).dot(n).abs() <= eps.max(1e-6) {
            let s = plane_to_screen(&plane, rect, vp, hover_w);
            let cyan = Color32::from_rgb(70, 230, 255);
            painter.circle_stroke(s, 6.0, Stroke::new(1.8, Color32::BLACK));
            painter.circle_stroke(s, 6.0, Stroke::new(1.2, cyan));
            painter.line_segment(
                [s + Vec2::new(-9.0, 0.0), s + Vec2::new(9.0, 0.0)],
                Stroke::new(1.2, cyan),
            );
            painter.line_segment(
                [s + Vec2::new(0.0, -9.0), s + Vec2::new(0.0, 9.0)],
                Stroke::new(1.2, cyan),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_shape_on_plane(
    painter: &egui::Painter,
    shape: RoiShape,
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    dims: [u32; 3],
    sp: [f64; 3],
    col: Color32,
    width: f32,
    is_active: bool,
) {
    let Some(poly) = intersect_roi_with_plane(shape, plane, dims, sp) else {
        return;
    };
    let (pts, closed) = match poly {
        SliceRoiPolyline::Open(v) => (v, false),
        SliceRoiPolyline::Closed(v) => (v, true),
    };
    let mut screen: Vec<Pos2> = pts
        .iter()
        .map(|&w| plane_to_screen(plane, rect, vp, w))
        .collect();
    if screen.len() == 1 {
        painter.circle_filled(screen[0], 3.5, col);
        return;
    }
    if closed && screen.len() >= 3 {
        screen.push(screen[0]);
    }
    painter.add(Shape::line(screen, Stroke::new(width, col)));

    if is_active {
        let guide_stroke = Stroke::new(1.0, col.gamma_multiply(0.55));
        match shape {
            RoiShape::Ellipsoid {
                center,
                half_extents,
                rotation,
            } => {
                if let Some(SliceRoiPolyline::Closed(bpts)) = intersect_roi_with_plane(
                    RoiShape::Box {
                        center,
                        half_extents,
                        rotation,
                    },
                    plane,
                    dims,
                    sp,
                ) {
                    let bs: Vec<Pos2> = bpts
                        .iter()
                        .map(|&w| plane_to_screen(plane, rect, vp, w))
                        .collect();
                    for i in 0..bs.len() {
                        draw_dashed_line(
                            painter,
                            bs[i],
                            bs[(i + 1) % bs.len()],
                            guide_stroke,
                            4.0,
                            4.0,
                        );
                    }
                }
            }
            RoiShape::Line {
                p0,
                p1,
                thickness_voxels,
            } if thickness_voxels > 1 => {
                if let Some(rad) =
                    line_radial_dir_2d(DVec3::from_array(p0), DVec3::from_array(p1), plane)
                {
                    let half_w = 0.5
                        * f64::from(thickness_voxels)
                        * (rad.x.abs() * sp[0] + rad.y.abs() * sp[1] + rad.z.abs() * sp[2]);
                    let a = DVec3::from_array(p0);
                    let b = DVec3::from_array(p1);
                    for sign in [-1.0, 1.0] {
                        let off = rad * (sign * half_w);
                        draw_dashed_line(
                            painter,
                            plane_to_screen(plane, rect, vp, a + off),
                            plane_to_screen(plane, rect, vp, b + off),
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 230, 255, 160)),
                            5.0,
                            4.0,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}
