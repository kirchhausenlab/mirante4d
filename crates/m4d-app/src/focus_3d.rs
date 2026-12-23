use crate::focus_ui::{FOCUS_COLOR, FOCUS_HOVER_COLOR, min_axis_span_norm, shift_axis_bounds};
use egui::{Color32, CursorIcon, Pos2, Rect, Shape, Stroke};
use glam::{DVec3, Vec4};
use m4d_format::dataset_physical_extent;
use m4d_render::{CameraView, ClipBounds};
use m4d_viewer::{PanelKind, ViewerCommand, ViewerSession};

const BOX_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 0),
    (4, 5),
    (5, 6),
    (6, 7),
    (7, 4),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

struct EdgeAxes {
    free_axis: usize,
    face_a: (usize, bool),
    face_b: (usize, bool),
}

const EDGE_AXES: [EdgeAxes; 12] = [
    EdgeAxes {
        free_axis: 0,
        face_a: (1, false),
        face_b: (2, false),
    },
    EdgeAxes {
        free_axis: 1,
        face_a: (0, true),
        face_b: (2, false),
    },
    EdgeAxes {
        free_axis: 0,
        face_a: (1, true),
        face_b: (2, false),
    },
    EdgeAxes {
        free_axis: 1,
        face_a: (0, false),
        face_b: (2, false),
    },
    EdgeAxes {
        free_axis: 0,
        face_a: (1, false),
        face_b: (2, true),
    },
    EdgeAxes {
        free_axis: 1,
        face_a: (0, true),
        face_b: (2, true),
    },
    EdgeAxes {
        free_axis: 0,
        face_a: (1, true),
        face_b: (2, true),
    },
    EdgeAxes {
        free_axis: 1,
        face_a: (0, false),
        face_b: (2, true),
    },
    EdgeAxes {
        free_axis: 2,
        face_a: (0, false),
        face_b: (1, false),
    },
    EdgeAxes {
        free_axis: 2,
        face_a: (0, true),
        face_b: (1, false),
    },
    EdgeAxes {
        free_axis: 2,
        face_a: (0, true),
        face_b: (1, true),
    },
    EdgeAxes {
        free_axis: 2,
        face_a: (0, false),
        face_b: (1, true),
    },
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum FocusHandle3d {
    Face { axis: usize, is_max: bool },
    Edge { edge_idx: usize },
    Center,
}

#[derive(Debug, Clone, Copy)]
enum FocusDrag3d {
    Face {
        axis: usize,
        is_max: bool,
    },
    Edge {
        edge_idx: usize,
        anchor_pt: DVec3,
        plane_n: DVec3,
    },
    Move {
        start_bounds: ClipBounds,
        anchor_pt: DVec3,
        plane_n: DVec3,
    },
}

pub fn clear_focus_3d_drag(ui: &egui::Ui) {
    let drag_id = ui.scope_id().with("focus_drag_3d");
    let hover_id = ui.scope_id().with("focus_hover_3d");
    ui.data_mut(|d| {
        d.remove::<FocusDrag3d>(drag_id);
        d.remove::<FocusHandle3d>(hover_id);
    });
}

pub fn handle_focus_3d_input(
    ui: &egui::Ui,
    session: &mut ViewerSession,
    rect: Rect,
    resp: &egui::Response,
    vp: [u32; 2],
    atlas_slot_capacity: usize,
) -> bool {
    let focus = session.state().focus_roi;
    if !focus.editing {
        let drag_id = ui.scope_id().with("focus_drag_3d");
        ui.data_mut(|d| d.remove::<FocusDrag3d>(drag_id));
        return false;
    }

    let drag_id = ui.scope_id().with("focus_drag_3d");
    let hover_id = ui.scope_id().with("focus_hover_3d");
    let (primary_down, primary_pressed, shift_held, alt_held, ctrl_held, latest_pos) =
        ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.modifiers.shift,
                i.modifiers.alt,
                i.modifiers.ctrl || i.modifiers.command,
                i.pointer.latest_pos(),
            )
        });

    let view = session.state().camera.to_camera_view(vp);
    let extent = dataset_physical_extent(session.manifest());
    let dims = session.manifest().dimensions_xyz;
    let display_bounds = focus.display_bounds();

    let active_drag: Option<FocusDrag3d> = ui.data_mut(|d| d.get_temp(drag_id));
    if let Some(drag) = active_drag {
        if !primary_down {
            ui.data_mut(|d| d.remove::<FocusDrag3d>(drag_id));
            if focus.active {
                session.dispatch(ViewerCommand::CommitFocusRoiBounds);
            }
            return true;
        }
        if let Some(pos) = latest_pos {
            let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
            let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
            let (ro_rel, rd_f32) = view.pixel_ray_camera_relative(px, py);
            let ro = view.eye_world + ro_rel.as_dvec3();
            let rd = rd_f32.as_dvec3().normalize_or_zero();
            if let Some(next_bounds) = apply_3d_drag(drag, display_bounds, ro, rd, extent, dims) {
                if focus.active {
                    session.dispatch(ViewerCommand::SetFocusRoiDraftBounds(next_bounds));
                } else {
                    session.dispatch(ViewerCommand::SetFocusRoiBounds(next_bounds));
                }
            }
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        return true;
    }

    let mut hovered_handle = None;
    if focus.has_box
        && !ctrl_held
        && resp.hovered()
        && let Some(pos) = resp.hover_pos()
    {
        hovered_handle = hit_test_3d_handles(pos, rect, &view, extent, display_bounds);
    }
    ui.data_mut(|d| {
        if let Some(h) = hovered_handle {
            d.insert_temp(hover_id, h);
        } else {
            d.remove::<FocusHandle3d>(hover_id);
        }
    });

    if let Some(h) = hovered_handle
        && !shift_held
        && !alt_held
        && !ctrl_held
    {
        ui.ctx().set_cursor_icon(match h {
            FocusHandle3d::Center => CursorIcon::Grab,
            _ => CursorIcon::ResizeHorizontal,
        });
        if primary_pressed && resp.hovered() {
            let b = display_bounds;
            let drag = match h {
                FocusHandle3d::Face { axis, is_max } => FocusDrag3d::Face { axis, is_max },
                FocusHandle3d::Edge { edge_idx } => {
                    let corners = box_corners_world(extent, b);
                    let (i0, i1) = BOX_EDGES[edge_idx];
                    let free_dir = axis_unit_vec(EDGE_AXES[edge_idx].free_axis);
                    let cam_fwd = view.forward();
                    let plane_n = if cam_fwd.dot(free_dir).abs() > 0.18 {
                        free_dir
                    } else {
                        -cam_fwd
                    };
                    FocusDrag3d::Edge {
                        edge_idx,
                        anchor_pt: (corners[i0] + corners[i1]) * 0.5,
                        plane_n,
                    }
                }
                FocusHandle3d::Center => FocusDrag3d::Move {
                    start_bounds: b,
                    anchor_pt: box_center_world(extent, b),
                    plane_n: -view.forward(),
                },
            };
            ui.data_mut(|d| d.insert_temp(drag_id, drag));
            return true;
        }
    }

    if focus.has_box
        && alt_held
        && !ctrl_held
        && !shift_held
        && primary_pressed
        && resp.hovered()
        && let Some(pos) = resp.hover_pos()
    {
        let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
        let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
        let (ro_rel, rd_f32) = view.pixel_ray_camera_relative(px, py);
        let ro = view.eye_world + ro_rel.as_dvec3();
        let rd = rd_f32.as_dvec3().normalize_or_zero();
        let b = display_bounds;
        let center = box_center_world(extent, b);
        let plane_n = -view.forward();
        if let Some(hit) = intersect_ray_plane(ro, rd, center, plane_n) {
            ui.data_mut(|d| {
                d.insert_temp(
                    drag_id,
                    FocusDrag3d::Move {
                        start_bounds: b,
                        anchor_pt: hit,
                        plane_n,
                    },
                )
            });
            return true;
        }
    }

    if resp.clicked()
        && (!focus.has_box || shift_held)
        && !ctrl_held
        && !alt_held
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
        let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
        let pick = session.pick_panel(PanelKind::Volume3D, px, py, vp);
        if pick.hit {
            let half = session.default_focus_half_extent_norm(atlas_slot_capacity);
            session.dispatch(ViewerCommand::PlaceFocusRoiAt {
                center_world: pick.world_pos,
                half_extent_norm: half,
            });
            return true;
        }
    }

    false
}

pub fn draw_focus_3d_handles(ui: &egui::Ui, session: &ViewerSession, rect: Rect, vp: [u32; 2]) {
    let focus = session.state().focus_roi;
    if !focus.editing || !focus.has_box {
        return;
    }
    let painter = ui.painter_at(rect);
    let view = session.state().camera.to_camera_view(vp);
    let extent = dataset_physical_extent(session.manifest());
    let b = focus.display_bounds();
    let corners = box_corners_world(extent, b);
    let hover_id = ui.scope_id().with("focus_hover_3d");
    let hovered: Option<FocusHandle3d> = ui.data_mut(|d| d.get_temp(hover_id));

    for (edge_idx, (i0, i1)) in BOX_EDGES.into_iter().enumerate() {
        let is_hot = hovered == Some(FocusHandle3d::Edge { edge_idx });
        if !is_hot {
            continue;
        }
        if let (Some(p0), Some(p1)) = (
            project_world_to_3d_screen(&view, rect, corners[i0]),
            project_world_to_3d_screen(&view, rect, corners[i1]),
        ) {
            painter.line_segment([p0, p1], Stroke::new(2.5, FOCUS_HOVER_COLOR));
        }
    }

    for axis in 0..3 {
        for is_max in [false, true] {
            let center = face_center_world(extent, b, axis, is_max);
            let Some(pt) = project_world_to_3d_screen(&view, rect, center) else {
                continue;
            };
            let is_hot = hovered == Some(FocusHandle3d::Face { axis, is_max });
            let r = if is_hot { 6.5 } else { 5.0 };
            let fill = if is_hot {
                FOCUS_HOVER_COLOR
            } else {
                FOCUS_COLOR
            };
            let diamond = vec![
                Pos2::new(pt.x, pt.y - r),
                Pos2::new(pt.x + r, pt.y),
                Pos2::new(pt.x, pt.y + r),
                Pos2::new(pt.x - r, pt.y),
            ];
            painter.add(Shape::convex_polygon(
                diamond,
                fill,
                Stroke::new(1.2, Color32::BLACK),
            ));
        }
    }

    if let Some(cpt) = project_world_to_3d_screen(&view, rect, box_center_world(extent, b)) {
        let is_hot = hovered == Some(FocusHandle3d::Center);
        let r = if is_hot { 5.5 } else { 4.2 };
        let col = if is_hot {
            FOCUS_HOVER_COLOR
        } else {
            FOCUS_COLOR
        };
        painter.circle_filled(cpt, r, col);
        painter.circle_stroke(cpt, r, Stroke::new(1.2, Color32::BLACK));
    }
}

fn apply_3d_drag(
    drag: FocusDrag3d,
    current: ClipBounds,
    ro: DVec3,
    rd: DVec3,
    extent: DVec3,
    dims: [u32; 3],
) -> Option<ClipBounds> {
    let mut next = current.clamped();
    let ext_arr = [extent.x.max(1e-9), extent.y.max(1e-9), extent.z.max(1e-9)];
    match drag {
        FocusDrag3d::Face { axis, is_max } => {
            let axis_dir = axis_unit_vec(axis);
            let origin = box_center_world(extent, current);
            let s = closest_param_on_line(origin, axis_dir, ro, rd)?;
            let world_val = (origin + axis_dir * s).to_array()[axis];
            let norm = (world_val / ext_arr[axis]).clamp(0.0, 1.0);
            let min_span = min_axis_span_norm(dims[axis]);
            if is_max {
                next.max_norm[axis] = norm.clamp(next.min_norm[axis] + min_span, 1.0);
            } else {
                next.min_norm[axis] = norm.clamp(0.0, next.max_norm[axis] - min_span);
            }
            Some(next)
        }
        FocusDrag3d::Edge {
            edge_idx,
            anchor_pt,
            plane_n,
        } => {
            let ea = &EDGE_AXES[edge_idx];
            let hit = intersect_ray_plane(ro, rd, anchor_pt, plane_n)?;
            let h_arr = hit.to_array();
            for (ax, is_max) in [ea.face_a, ea.face_b] {
                let norm = (h_arr[ax] / ext_arr[ax]).clamp(0.0, 1.0);
                let min_span = min_axis_span_norm(dims[ax]);
                if is_max {
                    next.max_norm[ax] = norm.clamp(next.min_norm[ax] + min_span, 1.0);
                } else {
                    next.min_norm[ax] = norm.clamp(0.0, next.max_norm[ax] - min_span);
                }
            }
            Some(next)
        }
        FocusDrag3d::Move {
            start_bounds,
            anchor_pt,
            plane_n,
        } => {
            let hit = intersect_ray_plane(ro, rd, anchor_pt, plane_n)?;
            let delta = (hit - anchor_pt).to_array();
            next = start_bounds;
            for axis in 0..3 {
                shift_axis_bounds(&mut next, axis, delta[axis] / ext_arr[axis]);
            }
            Some(next)
        }
    }
}

fn hit_test_3d_handles(
    pos: Pos2,
    rect: Rect,
    view: &CameraView,
    extent: DVec3,
    bounds: ClipBounds,
) -> Option<FocusHandle3d> {
    let b = bounds.clamped();
    let mut best_face: Option<(f32, FocusHandle3d)> = None;
    for axis in 0..3 {
        for is_max in [false, true] {
            let c = face_center_world(extent, b, axis, is_max);
            if let Some(p) = project_world_to_3d_screen(view, rect, c) {
                let d = pos.distance(p);
                if d <= 12.0 && best_face.is_none_or(|(bd, _)| d < bd) {
                    best_face = Some((d, FocusHandle3d::Face { axis, is_max }));
                }
            }
        }
    }
    if let Some((_, h)) = best_face {
        return Some(h);
    }
    if let Some(cp) = project_world_to_3d_screen(view, rect, box_center_world(extent, b))
        && pos.distance(cp) <= 10.0
    {
        return Some(FocusHandle3d::Center);
    }
    let corners = box_corners_world(extent, b);
    let mut best_edge: Option<(f32, usize)> = None;
    for (edge_idx, (i0, i1)) in BOX_EDGES.into_iter().enumerate() {
        if let (Some(p0), Some(p1)) = (
            project_world_to_3d_screen(view, rect, corners[i0]),
            project_world_to_3d_screen(view, rect, corners[i1]),
        ) {
            let d = point_to_segment_dist(pos, p0, p1);
            if d <= 8.0 && best_edge.is_none_or(|(bd, _)| d < bd) {
                best_edge = Some((d, edge_idx));
            }
        }
    }
    best_edge.map(|(_, edge_idx)| FocusHandle3d::Edge { edge_idx })
}

fn project_world_to_3d_screen(view: &CameraView, rect: Rect, world: DVec3) -> Option<Pos2> {
    let rel = (world - view.eye_world).as_vec3();
    let clip = view.camera_relative_view_proj() * Vec4::new(rel.x, rel.y, rel.z, 1.0);
    if clip.w <= 1e-5 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if ndc.z < -0.1 || ndc.z > 1.1 {
        return None;
    }
    let x = rect.left() + (ndc.x * 0.5 + 0.5) * rect.width();
    let y = rect.top() + (0.5 - ndc.y * 0.5) * rect.height();
    Some(Pos2::new(x, y))
}

fn box_corners_world(extent: DVec3, b: ClipBounds) -> [DVec3; 8] {
    let bmin = DVec3::new(
        extent.x * b.min_norm[0],
        extent.y * b.min_norm[1],
        extent.z * b.min_norm[2],
    );
    let bmax = DVec3::new(
        extent.x * b.max_norm[0],
        extent.y * b.max_norm[1],
        extent.z * b.max_norm[2],
    );
    [
        DVec3::new(bmin.x, bmin.y, bmin.z),
        DVec3::new(bmax.x, bmin.y, bmin.z),
        DVec3::new(bmax.x, bmax.y, bmin.z),
        DVec3::new(bmin.x, bmax.y, bmin.z),
        DVec3::new(bmin.x, bmin.y, bmax.z),
        DVec3::new(bmax.x, bmin.y, bmax.z),
        DVec3::new(bmax.x, bmax.y, bmax.z),
        DVec3::new(bmin.x, bmax.y, bmax.z),
    ]
}

fn box_center_world(extent: DVec3, b: ClipBounds) -> DVec3 {
    DVec3::new(
        extent.x * 0.5 * (b.min_norm[0] + b.max_norm[0]),
        extent.y * 0.5 * (b.min_norm[1] + b.max_norm[1]),
        extent.z * 0.5 * (b.min_norm[2] + b.max_norm[2]),
    )
}

fn face_center_world(extent: DVec3, b: ClipBounds, axis: usize, is_max: bool) -> DVec3 {
    let mut c = box_center_world(extent, b).to_array();
    let ext = extent.to_array();
    c[axis] = ext[axis]
        * if is_max {
            b.max_norm[axis]
        } else {
            b.min_norm[axis]
        };
    DVec3::from_array(c)
}

fn axis_unit_vec(axis: usize) -> DVec3 {
    match axis {
        0 => DVec3::X,
        1 => DVec3::Y,
        _ => DVec3::Z,
    }
}

fn closest_param_on_line(p1: DVec3, d1: DVec3, p2: DVec3, d2: DVec3) -> Option<f64> {
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let b = d1.dot(d2);
    let denom = a * e - b * b;
    if denom.abs() < 1e-9 {
        return None;
    }
    let c = d1.dot(r);
    let f = d2.dot(r);
    let t = (a * f - b * c) / denom;
    if t <= 0.0 {
        return None;
    }
    Some((b * f - c * e) / denom)
}

fn intersect_ray_plane(ro: DVec3, rd: DVec3, plane_pt: DVec3, plane_n: DVec3) -> Option<DVec3> {
    let denom = rd.dot(plane_n);
    if denom.abs() < 1e-7 {
        return None;
    }
    let t = (plane_pt - ro).dot(plane_n) / denom;
    (t > 0.0).then_some(ro + rd * t)
}

fn point_to_segment_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}
