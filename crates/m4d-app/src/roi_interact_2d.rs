use crate::roi_handles_2d::{
    apply_roi_2d_handle_drag, line_radial_dir_2d, plane_to_screen, roi_2d_handles,
    screen_to_plane_world,
};
use crate::roi_interact_state::{
    ActiveRoiGesture, PendingRoiP0, RoiDrawDrag, RoiHandleDrag, RoiHandleKind, RoiInteractState,
};
use crate::roi_overlay_draw::roi_tool_draw_kind;
use egui::{CursorIcon, Pos2, Rect, Vec2};
use glam::DVec3;
use m4d_annotations::{ALIGNED_AXIS_DOT_MIN, ActiveRoi, RoiShape};
use m4d_render::SlicePlane;
use m4d_viewer::{
    ActiveTool, PanelKind, RoiPlaneBasis, SliceRoiPolyline, ViewerSession,
    build_roi_shape_from_points, intersect_roi_with_plane, is_roi_visible_at_t,
    point_to_segment_dist_2d,
};

const HANDLE_HIT_PX: f32 = 9.0;
const LINE_PICK_PX: f32 = 6.0;
const DRAG_COMMIT_PX: f32 = 4.0;

pub fn pick_roi_2d(
    session: &ViewerSession,
    kind: PanelKind,
    rect: Rect,
    vp: [u32; 2],
    pos: Pos2,
) -> Option<u32> {
    let ann = session.annotations();
    if !ann.show_all_rois {
        return None;
    }
    let plane = session.state().slices.to_slice_plane(kind, vp);
    let dims = session.manifest().dimensions_xyz;
    let sp = session.manifest().effective_spacing_micrometers();
    let displayed_t = session.displayed_timepoint();
    let mut best: Option<(u32, f32)> = None;
    for rec in ann.roi_records() {
        if !rec.visible || !is_roi_visible_at_t(rec.timepoint, displayed_t) {
            continue;
        }
        let Some(poly) = intersect_roi_with_plane(rec.shape, &plane, dims, sp) else {
            continue;
        };
        let d = dist_to_polyline_2d(&poly, &plane, rect, vp, pos);
        if d <= LINE_PICK_PX && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((rec.id, d));
        }
    }
    best.map(|(id, _)| id)
}

pub fn hits_active_roi_2d(
    session: &ViewerSession,
    kind: PanelKind,
    rect: Rect,
    vp: [u32; 2],
    pos: Pos2,
) -> bool {
    let Some(active) = session.annotations().active_roi() else {
        return false;
    };
    if !is_roi_visible_at_t(active.timepoint, session.displayed_timepoint()) {
        return false;
    }
    let plane = session.state().slices.to_slice_plane(kind, vp);
    let dims = session.manifest().dimensions_xyz;
    let sp = session.manifest().effective_spacing_micrometers();
    let Some(poly) = intersect_roi_with_plane(active.shape, &plane, dims, sp) else {
        return false;
    };
    dist_to_polyline_2d(&poly, &plane, rect, vp, pos) <= LINE_PICK_PX
}

fn dist_to_polyline_2d(
    poly: &SliceRoiPolyline,
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    pos: Pos2,
) -> f32 {
    let (pts, closed) = match poly {
        SliceRoiPolyline::Open(v) => (v, false),
        SliceRoiPolyline::Closed(v) => (v, true),
    };
    if pts.is_empty() {
        return f32::INFINITY;
    }
    let screen: Vec<Pos2> = pts
        .iter()
        .map(|&w| plane_to_screen(plane, rect, vp, w))
        .collect();
    if screen.len() == 1 {
        return pos.distance(screen[0]);
    }
    let mut best = f32::INFINITY;
    let count = if closed {
        screen.len()
    } else {
        screen.len() - 1
    };
    for i in 0..count {
        let a = screen[i];
        let b = screen[(i + 1) % screen.len()];
        let d = point_to_segment_dist_2d([pos.x, pos.y], [a.x, a.y], [b.x, b.y]);
        if d < best {
            best = d;
        }
    }
    best
}

pub fn handle_roi_2d_input(
    ui: &egui::Ui,
    session: &mut ViewerSession,
    roi_interact: &mut RoiInteractState,
    kind: PanelKind,
    rect: Rect,
    resp: &egui::Response,
    vp: [u32; 2],
) -> bool {
    let plane = session.state().slices.to_slice_plane(kind, vp);
    let dims = session.manifest().dimensions_xyz;
    let sp = session.manifest().effective_spacing_micrometers();
    let (primary_down, secondary_down, secondary_pressed, ctrl_held, shift_held, latest_pos) = ui
        .input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.secondary_down(),
                i.pointer.secondary_pressed(),
                i.modifiers.ctrl || i.modifiers.command,
                i.modifiers.shift,
                i.pointer.latest_pos(),
            )
        });

    if let Some(gesture) = roi_interact.roi_gesture.take() {
        let g_panel = match &gesture {
            ActiveRoiGesture::Draw(d) => d.panel,
            ActiveRoiGesture::Handle(h) => h.panel,
        };
        if g_panel != kind {
            roi_interact.roi_gesture = Some(gesture);
            return false;
        }
        let pos = latest_pos.unwrap_or(rect.center());
        let world = screen_to_plane_world(&plane, rect, vp, pos);
        match gesture {
            ActiveRoiGesture::Draw(mut draw) => {
                let travel = pos.distance(draw.start_pos);
                if !secondary_down {
                    if draw.dragged || travel > DRAG_COMMIT_PX {
                        if let Some(shape) = build_roi_shape_from_points(
                            draw.kind,
                            draw.p0,
                            world,
                            draw.plane_basis,
                            dims,
                            sp,
                        ) {
                            session.annotations_mut().commit_active_roi_edit(
                                draw.prev_active,
                                Some(ActiveRoi {
                                    shape,
                                    timepoint: None,
                                    linked_saved_id: None,
                                }),
                            );
                            roi_interact.pending_p0 = None;
                        } else if let Some(store) = session.annotations_mut().rois_mut() {
                            store.set_active_roi_live(draw.prev_active);
                        }
                    } else {
                        if let Some(store) = session.annotations_mut().rois_mut() {
                            store.set_active_roi_live(draw.prev_active.clone());
                        }
                        roi_interact.pending_p0 = Some(PendingRoiP0 {
                            p0: draw.p0,
                            panel: kind,
                            plane_basis: draw.plane_basis,
                            slice_rotation: session.state().slices.rotation(),
                            plane_origin: plane.origin_world,
                            prev_active: draw.prev_active,
                        });
                    }
                    session.mark_all_dirty();
                    return true;
                }
                if travel > DRAG_COMMIT_PX {
                    draw.dragged = true;
                    if let Some(shape) = build_roi_shape_from_points(
                        draw.kind,
                        draw.p0,
                        world,
                        draw.plane_basis,
                        dims,
                        sp,
                    ) && let Some(store) = session.annotations_mut().rois_mut()
                    {
                        store.set_active_roi_live(Some(ActiveRoi {
                            shape,
                            timepoint: None,
                            linked_saved_id: None,
                        }));
                        session.mark_all_dirty();
                    }
                }
                roi_interact.roi_gesture = Some(ActiveRoiGesture::Draw(draw));
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                return true;
            }
            ActiveRoiGesture::Handle(mut hdrag) => {
                let next_shape = apply_roi_2d_handle_drag(
                    &mut hdrag, world, &plane, rect, vp, pos, shift_held, dims, sp,
                );
                if !secondary_down {
                    let mut after = hdrag.start_roi.clone();
                    after.shape = next_shape;
                    session
                        .annotations_mut()
                        .commit_active_roi_edit(Some(hdrag.start_roi), Some(after));
                    session.mark_all_dirty();
                } else {
                    session
                        .annotations_mut()
                        .set_active_roi_shape_live(next_shape);
                    roi_interact.roi_gesture = Some(ActiveRoiGesture::Handle(hdrag));
                    session.mark_all_dirty();
                }
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                return true;
            }
        }
    }

    let can_press = !roi_interact.esc_canceled_secondary
        && !primary_down
        && resp.hovered()
        && ui.ctx().dragged_id().is_none_or(|id| id == resp.id);
    let active_tool = session.state().active_tool;

    if roi_interact
        .roi_hover_handle
        .is_some_and(|(p, _)| p == kind)
    {
        roi_interact.roi_hover_handle = None;
    }

    let pending_roi_click2 =
        roi_interact.pending_p0.is_some() && matches!(active_tool, ActiveTool::Roi(_));

    if can_press
        && ctrl_held
        && !pending_roi_click2
        && matches!(active_tool, ActiveTool::Hand | ActiveTool::Roi(_))
        && !session.annotations().is_active_roi_locked()
        && let Some(active) = session.annotations().active_roi().cloned()
        && is_roi_visible_at_t(active.timepoint, session.displayed_timepoint())
        && let Some(pos) = resp.hover_pos()
    {
        let handles = roi_2d_handles(active.shape, &plane, rect, vp, dims, sp, true, None);
        if let Some((handle, _, h_world)) = handles
            .into_iter()
            .find(|(_, s, _)| pos.distance(*s) <= HANDLE_HIT_PX)
        {
            roi_interact.roi_hover_handle = Some((kind, handle));
            ui.ctx().set_cursor_icon(match handle {
                RoiHandleKind::Centroid | RoiHandleKind::Rotate2d { .. } => CursorIcon::Grab,
                _ => CursorIcon::ResizeNwSe,
            });
            if secondary_pressed {
                let n = plane.normal().normalize_or_zero();
                let radial_dir = match active.shape {
                    RoiShape::Line { p0, p1, .. } => {
                        line_radial_dir_2d(DVec3::from_array(p0), DVec3::from_array(p1), &plane)
                            .unwrap_or(plane.u_axis)
                    }
                    _ => plane.u_axis,
                };
                let (start_angle, rot_axis) = if matches!(handle, RoiHandleKind::Rotate2d { .. }) {
                    let click_w = screen_to_plane_world(&plane, rect, vp, pos);
                    let off = click_w - DVec3::from_array(active.shape.centroid());
                    (off.dot(plane.v_axis).atan2(off.dot(plane.u_axis)), n)
                } else {
                    (0.0, n)
                };
                roi_interact.roi_gesture = Some(ActiveRoiGesture::Handle(RoiHandleDrag {
                    panel: kind,
                    handle,
                    start_roi: active,
                    start_world: h_world,
                    plane_origin: plane.origin_world,
                    plane_normal: n,
                    radial_dir,
                    rot_axis,
                    start_angle,
                    start_screen_pos: pos,
                    screen_tangent: Vec2::new(1.0, 0.0),
                    use_tangent_mode: false,
                    last_delta_rad: 0.0,
                    drag_angle_deg: None,
                }));
                return true;
            }
        }
    }

    if can_press
        && !ctrl_held
        && secondary_pressed
        && let ActiveTool::Roi(roi_tool) = active_tool
        && let Some(pos) = resp.hover_pos()
    {
        let world = screen_to_plane_world(&plane, rect, vp, pos);
        let draw_kind = roi_tool_draw_kind(roi_tool);
        let n = plane.normal().normalize_or_zero();
        let eps_plane = 0.5
            * sp.iter()
                .zip(n.to_array())
                .map(|(s, ni)| s * ni.abs())
                .sum::<f64>();
        if let Some(pending) = roi_interact.pending_p0.take() {
            let plane_unchanged = pending.panel == kind
                && pending
                    .slice_rotation
                    .dot(session.state().slices.rotation())
                    .abs()
                    > ALIGNED_AXIS_DOT_MIN
                && (plane.origin_world - pending.plane_origin).dot(n).abs() <= eps_plane;
            let basis = if plane_unchanged {
                pending.plane_basis
            } else {
                RoiPlaneBasis::Free3D
            };
            if let Some(shape) =
                build_roi_shape_from_points(draw_kind, pending.p0, world, basis, dims, sp)
            {
                session.annotations_mut().commit_active_roi_edit(
                    pending.prev_active,
                    Some(ActiveRoi {
                        shape,
                        timepoint: None,
                        linked_saved_id: None,
                    }),
                );
                session.mark_all_dirty();
            }
            return true;
        }
        let plane_basis = RoiPlaneBasis::SlicePlane {
            origin: plane.origin_world,
            u_axis: plane.u_axis,
            v_axis: plane.v_axis,
            normal: n,
        };
        let prev_active = session.annotations().active_roi().cloned();
        roi_interact.roi_gesture = Some(ActiveRoiGesture::Draw(RoiDrawDrag {
            panel: kind,
            kind: draw_kind,
            p0: world,
            start_pos: pos,
            plane_basis,
            prev_active,
            dragged: false,
            last_pick_time: None,
        }));
        return true;
    }

    false
}
