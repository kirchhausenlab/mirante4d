use crate::roi_interact_state::{
    ActiveRoiGesture, PendingRoiP0, RoiDrawDrag, RoiHandleDrag, RoiHandleKind, RoiInteractState,
};
use crate::roi_overlay_3d::{
    HANDLE_HIT_PX, hit_test_rot_ring_3d, pixel_ray, project_world, roi_3d_handles,
    rotation_ring_radius,
};
use crate::roi_overlay_draw::{roi_tool_draw_kind, thickness_from_arrow_px};
use egui::{CursorIcon, Pos2, Rect, Vec2};
use glam::{DQuat, DVec3};
use m4d_annotations::{ActiveRoi, RoiShape};
use m4d_render::{CameraView, OverlayLine};
use m4d_viewer::{
    ActiveTool, PanelKind, RoiPlaneBasis, ViewerCommand, ViewerSession,
    build_roi_shape_from_points, clamp_roi_translation, closest_param_on_ray_to_axis,
    drag_roi_box_corner, enforce_obb_face_drag, intersect_ray_with_plane, is_roi_visible_at_t,
    line_radial_dir_3d, point_to_segment_dist_2d, push_shape_lines_3d, rotate_roi_around_axis,
};
use std::f64::consts::{PI, TAU};
use std::time::{Duration, Instant};

const LINE_PICK_PX: f32 = 6.0;
const DRAG_COMMIT_PX: f32 = 4.0;
const SNAP_STEP_RAD: f64 = 15.0 * PI / 180.0;
const TANGENT_RAD_PER_PX: f64 = 0.01;

fn axis_plane_basis(rot_axis: DVec3) -> (DVec3, DVec3) {
    let ref_v = if rot_axis.x.abs() < 0.9 {
        DVec3::X
    } else {
        DVec3::Y
    };
    let u0 = rot_axis.cross(ref_v).normalize_or_zero();
    let v0 = rot_axis.cross(u0).normalize_or_zero();
    (u0, v0)
}

pub fn pick_roi_3d(session: &ViewerSession, rect: Rect, vp: [u32; 2], pos: Pos2) -> Option<u32> {
    let ann = session.annotations();
    if !ann.show_all_rois {
        return None;
    }
    let view = session.state().camera.to_camera_view(vp);
    let displayed_t = session.displayed_timepoint();
    let mut best: Option<(u32, f32)> = None;
    for rec in ann.roi_records() {
        if !rec.visible || !is_roi_visible_at_t(rec.timepoint, displayed_t) {
            continue;
        }
        let mut lines: Vec<OverlayLine> = Vec::new();
        push_shape_lines_3d(rec.shape, [1.0, 1.0, 1.0], &mut lines);
        for seg in lines {
            if let (Some(a), Some(b)) = (
                project_world(&view, rect, seg.start_world),
                project_world(&view, rect, seg.end_world),
            ) {
                let d = point_to_segment_dist_2d([pos.x, pos.y], [a.x, a.y], [b.x, b.y]);
                if d <= LINE_PICK_PX && best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((rec.id, d));
                }
            }
        }
    }
    best.map(|(id, _)| id)
}

pub fn hits_active_roi_3d(session: &ViewerSession, rect: Rect, vp: [u32; 2], pos: Pos2) -> bool {
    let Some(active) = session.annotations().active_roi() else {
        return false;
    };
    if !is_roi_visible_at_t(active.timepoint, session.displayed_timepoint()) {
        return false;
    }
    let view = session.state().camera.to_camera_view(vp);
    let mut lines = Vec::new();
    push_shape_lines_3d(active.shape, [1.0, 1.0, 1.0], &mut lines);
    for seg in lines {
        if let (Some(a), Some(b)) = (
            project_world(&view, rect, seg.start_world),
            project_world(&view, rect, seg.end_world),
        ) && point_to_segment_dist_2d([pos.x, pos.y], [a.x, a.y], [b.x, b.y]) <= LINE_PICK_PX
        {
            return true;
        }
    }
    false
}

pub fn handle_roi_3d_input(
    ui: &egui::Ui,
    session: &mut ViewerSession,
    roi_interact: &mut RoiInteractState,
    rect: Rect,
    resp: &egui::Response,
    vp: [u32; 2],
    now: Instant,
) -> bool {
    let view = session.state().camera.to_camera_view(vp);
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
        if g_panel != PanelKind::Volume3D {
            roi_interact.roi_gesture = Some(gesture);
            return false;
        }
        let pos = latest_pos.unwrap_or(rect.center());
        match gesture {
            ActiveRoiGesture::Draw(mut draw) => {
                let travel = pos.distance(draw.start_pos);
                if !secondary_down {
                    session.dispatch(ViewerCommand::SetInteracting(false));
                    if draw.dragged || travel > DRAG_COMMIT_PX {
                        let px = f64::from(
                            (pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32,
                        );
                        let py = f64::from(
                            (pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32,
                        );
                        let pick = session.pick_panel(PanelKind::Volume3D, px, py, vp);
                        if pick.hit
                            && let Some(shape) = build_roi_shape_from_points(
                                draw.kind,
                                draw.p0,
                                pick.world_pos,
                                RoiPlaneBasis::Free3D,
                                dims,
                                sp,
                            )
                        {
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
                            panel: PanelKind::Volume3D,
                            plane_basis: RoiPlaneBasis::Free3D,
                            slice_rotation: DQuat::IDENTITY,
                            plane_origin: DVec3::ZERO,
                            prev_active: draw.prev_active,
                        });
                    }
                    session.mark_all_dirty();
                    return true;
                }
                if travel > DRAG_COMMIT_PX {
                    draw.dragged = true;
                    let can_pick = draw.last_pick_time.is_none_or(|t| {
                        now.saturating_duration_since(t) >= Duration::from_millis(33)
                    });
                    if can_pick {
                        draw.last_pick_time = Some(now);
                        let px = f64::from(
                            (pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32,
                        );
                        let py = f64::from(
                            (pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32,
                        );
                        let pick = session.pick_panel(PanelKind::Volume3D, px, py, vp);
                        if pick.hit
                            && let Some(shape) = build_roi_shape_from_points(
                                draw.kind,
                                draw.p0,
                                pick.world_pos,
                                RoiPlaneBasis::Free3D,
                                dims,
                                sp,
                            )
                            && let Some(store) = session.annotations_mut().rois_mut()
                        {
                            store.set_active_roi_live(Some(ActiveRoi {
                                shape,
                                timepoint: None,
                                linked_saved_id: None,
                            }));
                            session.mark_all_dirty();
                        }
                    }
                }
                roi_interact.roi_gesture = Some(ActiveRoiGesture::Draw(draw));
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                return true;
            }
            ActiveRoiGesture::Handle(mut hdrag) => {
                let (ro, rd) = pixel_ray(&view, rect, vp, pos);
                let next_shape = apply_roi_3d_handle_drag(
                    &mut hdrag, ro, rd, &view, rect, pos, shift_held, dims, sp,
                );
                if !secondary_down {
                    session.dispatch(ViewerCommand::SetInteracting(false));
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
        .is_some_and(|(p, _)| p == PanelKind::Volume3D)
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
        let handles = roi_3d_handles(active.shape, &view, rect, dims);
        let picked = handles
            .into_iter()
            .find(|(_, s, _)| pos.distance(*s) <= HANDLE_HIT_PX)
            .or_else(|| {
                hit_test_rot_ring_3d(active.shape, &view, rect, dims, pos)
                    .map(|(axis, w)| (RoiHandleKind::Rotate3d { axis }, pos, w))
            });
        if let Some((handle, _, h_world)) = picked {
            roi_interact.roi_hover_handle = Some((PanelKind::Volume3D, handle));
            ui.ctx().set_cursor_icon(match handle {
                RoiHandleKind::Centroid | RoiHandleKind::Rotate3d { .. } => CursorIcon::Grab,
                _ => CursorIcon::ResizeHorizontal,
            });
            if secondary_pressed {
                let radial_dir = match active.shape {
                    RoiShape::Line { p0, p1, .. } => line_radial_dir_3d(
                        DVec3::from_array(p0),
                        DVec3::from_array(p1),
                        view.forward(),
                    ),
                    _ => DVec3::X,
                };
                let (rot_axis, start_angle, screen_tangent, use_tangent_mode) = match handle {
                    RoiHandleKind::Rotate3d { axis } => {
                        let ax = active.shape.local_axes()[axis];
                        let center = DVec3::from_array(active.shape.centroid());
                        let (ro, rd) = pixel_ray(&view, rect, vp, pos);
                        let hit0 = intersect_ray_with_plane(ro, rd, center, ax);
                        let use_tan = view.forward().dot(ax).abs() < 0.35
                            || rd.dot(ax).abs() < 0.20
                            || hit0.is_none();
                        let (u0, v0) = axis_plane_basis(ax);
                        let start_ang = hit0.map_or(0.0, |h| {
                            let off = h - center;
                            off.dot(v0).atan2(off.dot(u0))
                        });
                        let tang_w = ax.cross((h_world - center).normalize_or(u0));
                        let step =
                            (rotation_ring_radius(active.shape, &view, rect) * 0.1).max(1e-6);
                        let tang_s = match (
                            project_world(&view, rect, h_world),
                            project_world(&view, rect, h_world + tang_w * step),
                        ) {
                            (Some(s0), Some(s1)) if (s1 - s0).length() > 0.05 => {
                                (s1 - s0).normalized()
                            }
                            _ => match (
                                project_world(&view, rect, center),
                                project_world(&view, rect, center + ax * step),
                            ) {
                                (Some(c0), Some(c1)) => {
                                    let a = c1 - c0;
                                    let p = Vec2::new(-a.y, a.x);
                                    if p.length_sq() > 1e-4 {
                                        p.normalized()
                                    } else {
                                        Vec2::new(1.0, 0.0)
                                    }
                                }
                                _ => Vec2::new(1.0, 0.0),
                            },
                        };
                        (ax, start_ang, tang_s, use_tan)
                    }
                    _ => (DVec3::Z, 0.0, Vec2::new(1.0, 0.0), false),
                };
                roi_interact.roi_gesture = Some(ActiveRoiGesture::Handle(RoiHandleDrag {
                    panel: PanelKind::Volume3D,
                    handle,
                    start_roi: active,
                    start_world: h_world,
                    plane_origin: h_world,
                    plane_normal: -view.forward(),
                    radial_dir,
                    rot_axis,
                    start_angle,
                    start_screen_pos: pos,
                    screen_tangent,
                    use_tangent_mode,
                    last_delta_rad: 0.0,
                    drag_angle_deg: None,
                }));
                session.dispatch(ViewerCommand::SetInteracting(true));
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
        let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
        let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
        let pick = session.pick_panel(PanelKind::Volume3D, px, py, vp);
        if !pick.hit {
            return true;
        }
        let draw_kind = roi_tool_draw_kind(roi_tool);
        if let Some(pending) = roi_interact.pending_p0.take() {
            if let Some(shape) = build_roi_shape_from_points(
                draw_kind,
                pending.p0,
                pick.world_pos,
                RoiPlaneBasis::Free3D,
                dims,
                sp,
            ) {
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
        let prev_active = session.annotations().active_roi().cloned();
        roi_interact.roi_gesture = Some(ActiveRoiGesture::Draw(RoiDrawDrag {
            panel: PanelKind::Volume3D,
            kind: draw_kind,
            p0: pick.world_pos,
            start_pos: pos,
            plane_basis: RoiPlaneBasis::Free3D,
            prev_active,
            dragged: false,
            last_pick_time: Some(now),
        }));
        session.dispatch(ViewerCommand::SetInteracting(true));
        return true;
    }

    false
}

#[allow(clippy::too_many_arguments)]
fn apply_roi_3d_handle_drag(
    drag: &mut RoiHandleDrag,
    ro: DVec3,
    rd: DVec3,
    view: &CameraView,
    rect: Rect,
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
    let start = drag.start_roi.shape.normalized();
    match (drag.handle, start) {
        (RoiHandleKind::Centroid, _) => {
            if let Some(hit) =
                intersect_ray_with_plane(ro, rd, drag.plane_origin, drag.plane_normal)
            {
                clamp_roi_translation(start, hit - drag.start_world, dims, sp)
            } else {
                start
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
            if let Some(hit) =
                intersect_ray_with_plane(ro, rd, drag.plane_origin, drag.plane_normal)
            {
                let c = [
                    hit.x.clamp(0.0, ext[0]),
                    hit.y.clamp(0.0, ext[1]),
                    hit.z.clamp(0.0, ext[2]),
                ];
                if idx == 0 {
                    RoiShape::Line {
                        p0: c,
                        p1,
                        thickness_voxels,
                    }
                } else {
                    RoiShape::Line {
                        p0,
                        p1: c,
                        thickness_voxels,
                    }
                }
            } else {
                start
            }
        }
        (RoiHandleKind::LineThickness, RoiShape::Line { p0, p1, .. }) => {
            let mid = 0.5 * (DVec3::from_array(p0) + DVec3::from_array(p1));
            if let (Some(mid_s), Some(s1)) = (
                project_world(view, rect, mid),
                project_world(view, rect, mid + drag.radial_dir),
            ) {
                let sdir = (s1 - mid_s).normalized();
                let px = (pos - mid_s).dot(sdir).max(18.0);
                RoiShape::Line {
                    p0,
                    p1,
                    thickness_voxels: thickness_from_arrow_px(px),
                }
            } else {
                start
            }
        }
        (RoiHandleKind::BoxFace { axis, is_max }, RoiShape::Box { .. })
        | (RoiHandleKind::BoxFace { axis, is_max }, RoiShape::Ellipsoid { .. }) => {
            let axis_dir = start.local_axes()[axis];
            if let Some(t) = closest_param_on_ray_to_axis(ro, rd, drag.start_world, axis_dir) {
                let drag_world = drag.start_world + axis_dir * t;
                enforce_obb_face_drag(start, axis, is_max, drag_world, dims, sp)
            } else {
                start
            }
        }
        (RoiHandleKind::BoxCorner(idx), RoiShape::Box { .. })
        | (RoiHandleKind::BoxCorner(idx), RoiShape::Ellipsoid { .. }) => {
            if let Some(hit) =
                intersect_ray_with_plane(ro, rd, drag.plane_origin, drag.plane_normal)
            {
                drag_roi_box_corner(start, idx, hit, dims, sp)
            } else {
                start
            }
        }
        (RoiHandleKind::Rotate3d { .. }, RoiShape::Box { .. })
        | (RoiHandleKind::Rotate3d { .. }, RoiShape::Ellipsoid { .. }) => {
            if drag.use_tangent_mode {
                let delta_px = (pos - drag.start_screen_pos).dot(drag.screen_tangent);
                drag.last_delta_rad = f64::from(delta_px) * TANGENT_RAD_PER_PX;
            } else {
                let center = DVec3::from_array(start.centroid());
                if let Some(hit) = intersect_ray_with_plane(ro, rd, center, drag.rot_axis) {
                    let (u0, v0) = axis_plane_basis(drag.rot_axis);
                    let off = hit - center;
                    if off.length_squared() > 1e-12 {
                        let cur = off.dot(v0).atan2(off.dot(u0));
                        let mut raw = (cur - drag.start_angle).rem_euclid(TAU);
                        if raw > PI {
                            raw -= TAU;
                        }
                        drag.last_delta_rad = raw;
                    }
                }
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
