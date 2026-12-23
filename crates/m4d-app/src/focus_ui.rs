use crate::resource_ui::format_bytes;
use crate::theme::{UiPalette, section_heading};
use crate::widgets::{segmented_button, show_dual_range_slider};
use egui::{Color32, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use glam::DVec3;
use m4d_format::dataset_physical_extent;
use m4d_render::{ClipBounds, SlicePlane};
use m4d_viewer::{PanelKind, ViewerCommand, ViewerSession, project_world_to_slice};

pub(crate) const FOCUS_COLOR: Color32 = Color32::from_rgb(38, 230, 255);
pub(crate) const FOCUS_HOVER_COLOR: Color32 = Color32::from_rgb(210, 252, 255);
const FOCUS_GHOST_COLOR: Color32 = Color32::from_rgba_premultiplied(30, 175, 195, 115);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusHandle2d {
    Corner { u_max: bool, v_max: bool },
    EdgeU { is_max: bool },
    EdgeV { is_max: bool },
    Interior,
}

#[derive(Debug, Clone, Copy)]
enum FocusDrag2d {
    Handle {
        handle: FocusHandle2d,
        start_bounds: ClipBounds,
        anchor_world: DVec3,
    },
    DrawNew {
        start_u_norm: f64,
        start_v_norm: f64,
        n_half: f64,
    },
}

pub fn show_focus_section(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    atlas_slot_capacity: usize,
) {
    let pal = UiPalette::from_visuals(ui.visuals());
    section_heading(ui, "Focus View");

    let focus = session.state().focus_roi;
    let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(ui, "Edit ROI", focus.editing, half_w).clicked() {
            session.dispatch(ViewerCommand::SetFocusRoiEditing(!focus.editing));
        }
        let focus_lbl = if focus.active { "Exit Focus" } else { "Focus" };
        ui.add_enabled_ui(focus.has_box || focus.active, |ui| {
            if segmented_button(ui, focus_lbl, focus.active, half_w).clicked() {
                session.dispatch(ViewerCommand::SetFocusRoiActive(!focus.active));
            }
        });
    });

    ui.add_space(4.0);
    let third_w = ((ui.available_width() - 8.0) / 3.0).max(48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(ui, "From Clip", false, third_w).clicked() {
            session.dispatch(ViewerCommand::CopyClipToFocusRoi);
        }
        if segmented_button(ui, "Wireframe", focus.show_box, third_w).clicked() {
            session.dispatch(ViewerCommand::SetFocusRoiShowBox(!focus.show_box));
        }
        ui.add_enabled_ui(focus.has_box, |ui| {
            if segmented_button(ui, "Clear", false, third_w).clicked() {
                session.dispatch(ViewerCommand::ClearFocusRoi);
            }
        });
    });

    if !focus.has_box {
        return;
    }

    let est = session.estimate_focus_roi(atlas_slot_capacity);
    ui.add_space(4.0);
    let est_color = if est.fits_l0 {
        pal.text_secondary
    } else {
        pal.warn
    };
    ui.label(
        RichText::new(format!(
            "Target L{} · {} bricks ({})",
            est.target_lod,
            est.brick_count,
            format_bytes(est.estimated_bytes)
        ))
        .monospace()
        .size(11.5)
        .color(est_color),
    );

    let dims = session.manifest().dimensions_xyz;
    let mut bounds = focus.display_bounds();
    let mut changed = false;
    for (axis, lbl) in [(0usize, "X"), (1, "Y"), (2, "Z")] {
        let max_v = dims[axis].max(1) as f32;
        let mut lo_v = (bounds.min_norm[axis] as f32) * max_v;
        let mut hi_v = (bounds.max_norm[axis] as f32) * max_v;
        ui.horizontal(|ui| {
            ui.label(RichText::new(lbl).color(pal.text_secondary));
            let mut lo_i = lo_v.round() as u32;
            let mut hi_i = hi_v.round() as u32;
            if ui
                .add(egui::DragValue::new(&mut lo_i).range(0..=dims[axis]))
                .changed()
            {
                lo_v = lo_i.min(hi_i.saturating_sub(1)) as f32;
                changed = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::DragValue::new(&mut hi_i).range(0..=dims[axis]))
                    .changed()
                {
                    hi_v = hi_i.max(lo_i.saturating_add(1).min(dims[axis])) as f32;
                    changed = true;
                }
            });
        });
        if show_dual_range_slider(
            ui,
            match axis {
                0 => "focus-x",
                1 => "focus-y",
                _ => "focus-z",
            },
            &mut lo_v,
            &mut hi_v,
            0.0,
            max_v,
        ) {
            changed = true;
        }
        let min_span = min_axis_span_norm(dims[axis]);
        let lo_n = (f64::from(lo_v) / f64::from(max_v)).clamp(0.0, 1.0 - min_span);
        let hi_n = (f64::from(hi_v) / f64::from(max_v)).clamp(lo_n + min_span, 1.0);
        bounds.min_norm[axis] = lo_n;
        bounds.max_norm[axis] = hi_n;
    }
    let pointer_down = ui.input(|i| i.pointer.primary_down());
    if changed {
        if focus.active && pointer_down {
            session.dispatch(ViewerCommand::SetFocusRoiDraftBounds(bounds));
        } else {
            session.dispatch(ViewerCommand::SetFocusRoiBounds(bounds));
        }
    } else if !pointer_down && focus.active && focus.draft_bounds.is_some() {
        session.dispatch(ViewerCommand::CommitFocusRoiBounds);
    }
}

pub fn handle_focus_2d_input(
    ui: &egui::Ui,
    session: &mut ViewerSession,
    kind: PanelKind,
    rect: Rect,
    resp: &egui::Response,
    vp: [u32; 2],
    atlas_slot_capacity: usize,
) -> bool {
    let focus = session.state().focus_roi;
    if !focus.editing || !is_axis_aligned_slice(session) {
        let drag_id = ui.scope_id().with(("focus_drag_2d", kind));
        ui.data_mut(|d| d.remove::<FocusDrag2d>(drag_id));
        return false;
    }

    let drag_id = ui.scope_id().with(("focus_drag_2d", kind));
    let (primary_down, primary_pressed, shift_held, ctrl_held, latest_pos) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.primary_pressed(),
            i.modifiers.shift,
            i.modifiers.ctrl || i.modifiers.command,
            i.pointer.latest_pos(),
        )
    });

    let plane = session.state().slices.to_slice_plane(kind, vp);
    let extent = dataset_physical_extent(session.manifest());
    let dims = session.manifest().dimensions_xyz;
    let (u_ax, v_ax, n_ax) = slice_axis_indices(kind);
    let ext_arr = [extent.x.max(1e-9), extent.y.max(1e-9), extent.z.max(1e-9)];
    let display_bounds = focus.display_bounds();

    let screen_to_world = |pos: Pos2| -> DVec3 {
        let px = f64::from((pos.x - rect.left()) / rect.width().max(1.0) * vp[0].max(1) as f32);
        let py = f64::from((pos.y - rect.top()) / rect.height().max(1.0) * vp[1].max(1) as f32);
        plane.pixel_to_world(px, py)
    };

    let active_drag: Option<FocusDrag2d> = ui.data_mut(|d| d.get_temp(drag_id));
    if let Some(drag) = active_drag {
        if !primary_down {
            ui.data_mut(|d| d.remove::<FocusDrag2d>(drag_id));
            if focus.active {
                session.dispatch(ViewerCommand::CommitFocusRoiBounds);
            }
            return true;
        }
        if let Some(pos) = latest_pos {
            let world = screen_to_world(pos);
            let w_arr = [world.x, world.y, world.z];
            let mut next = display_bounds;
            match drag {
                FocusDrag2d::Handle {
                    handle,
                    start_bounds,
                    anchor_world,
                } => {
                    let u_n = (w_arr[u_ax] / ext_arr[u_ax]).clamp(0.0, 1.0);
                    let v_n = (w_arr[v_ax] / ext_arr[v_ax]).clamp(0.0, 1.0);
                    let u_min_span = min_axis_span_norm(dims[u_ax]);
                    let v_min_span = min_axis_span_norm(dims[v_ax]);
                    match handle {
                        FocusHandle2d::EdgeU { is_max } => {
                            if is_max {
                                next.max_norm[u_ax] =
                                    u_n.clamp(next.min_norm[u_ax] + u_min_span, 1.0);
                            } else {
                                next.min_norm[u_ax] =
                                    u_n.clamp(0.0, next.max_norm[u_ax] - u_min_span);
                            }
                        }
                        FocusHandle2d::EdgeV { is_max } => {
                            if is_max {
                                next.max_norm[v_ax] =
                                    v_n.clamp(next.min_norm[v_ax] + v_min_span, 1.0);
                            } else {
                                next.min_norm[v_ax] =
                                    v_n.clamp(0.0, next.max_norm[v_ax] - v_min_span);
                            }
                        }
                        FocusHandle2d::Corner { u_max, v_max } => {
                            if u_max {
                                next.max_norm[u_ax] =
                                    u_n.clamp(next.min_norm[u_ax] + u_min_span, 1.0);
                            } else {
                                next.min_norm[u_ax] =
                                    u_n.clamp(0.0, next.max_norm[u_ax] - u_min_span);
                            }
                            if v_max {
                                next.max_norm[v_ax] =
                                    v_n.clamp(next.min_norm[v_ax] + v_min_span, 1.0);
                            } else {
                                next.min_norm[v_ax] =
                                    v_n.clamp(0.0, next.max_norm[v_ax] - v_min_span);
                            }
                        }
                        FocusHandle2d::Interior => {
                            let a_arr = [anchor_world.x, anchor_world.y, anchor_world.z];
                            let du = (w_arr[u_ax] - a_arr[u_ax]) / ext_arr[u_ax];
                            let dv = (w_arr[v_ax] - a_arr[v_ax]) / ext_arr[v_ax];
                            next = start_bounds;
                            shift_axis_bounds(&mut next, u_ax, du);
                            shift_axis_bounds(&mut next, v_ax, dv);
                        }
                    }
                }
                FocusDrag2d::DrawNew {
                    start_u_norm,
                    start_v_norm,
                    n_half,
                } => {
                    let cur_u = (w_arr[u_ax] / ext_arr[u_ax]).clamp(0.0, 1.0);
                    let cur_v = (w_arr[v_ax] / ext_arr[v_ax]).clamp(0.0, 1.0);
                    let u_min_span = min_axis_span_norm(dims[u_ax]);
                    let v_min_span = min_axis_span_norm(dims[v_ax]);
                    let (ulo, uhi) = ordered_range(start_u_norm, cur_u, u_min_span);
                    let (vlo, vhi) = ordered_range(start_v_norm, cur_v, v_min_span);
                    let cur_world = session.state().slices.cursor_world;
                    let c_arr = [cur_world.x, cur_world.y, cur_world.z];
                    let cn = (c_arr[n_ax] / ext_arr[n_ax]).clamp(0.0, 1.0);
                    let span = (n_half * 2.0).clamp(min_axis_span_norm(dims[n_ax]), 1.0);
                    let nlo = (cn - span * 0.5).clamp(0.0, 1.0 - span);
                    let nhi = (nlo + span).min(1.0);
                    next.min_norm[u_ax] = ulo;
                    next.max_norm[u_ax] = uhi;
                    next.min_norm[v_ax] = vlo;
                    next.max_norm[v_ax] = vhi;
                    next.min_norm[n_ax] = nlo;
                    next.max_norm[n_ax] = nhi;
                }
            }
            if focus.active {
                session.dispatch(ViewerCommand::SetFocusRoiDraftBounds(next));
            } else {
                session.dispatch(ViewerCommand::SetFocusRoiBounds(next));
            }
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        return true;
    }

    if focus.has_box
        && !ctrl_held
        && slice_intersects_focus_box(session, kind, extent, display_bounds)
        && resp.hovered()
        && let Some(pos) = resp.hover_pos()
    {
        let box_rect = focus_rect_on_2d_slice(&plane, rect, vp, extent, display_bounds, u_ax, v_ax);
        if let Some(handle) = hit_test_2d_rect(pos, box_rect) {
            ui.ctx().set_cursor_icon(match handle {
                FocusHandle2d::EdgeU { .. } => CursorIcon::ResizeHorizontal,
                FocusHandle2d::EdgeV { .. } => CursorIcon::ResizeVertical,
                FocusHandle2d::Corner { .. } => CursorIcon::ResizeNwSe,
                FocusHandle2d::Interior => CursorIcon::Grab,
            });
            if primary_pressed && !shift_held {
                let anchor_world = screen_to_world(pos);
                ui.data_mut(|d| {
                    d.insert_temp(
                        drag_id,
                        FocusDrag2d::Handle {
                            handle,
                            start_bounds: display_bounds,
                            anchor_world,
                        },
                    )
                });
                return true;
            }
        }
    }

    if (!focus.has_box || shift_held)
        && !ctrl_held
        && primary_pressed
        && resp.hovered()
        && let Some(pos) = resp.hover_pos()
    {
        let world = screen_to_world(pos);
        let w_arr = [world.x, world.y, world.z];
        let start_u_norm = (w_arr[u_ax] / ext_arr[u_ax]).clamp(0.0, 1.0);
        let start_v_norm = (w_arr[v_ax] / ext_arr[v_ax]).clamp(0.0, 1.0);
        let n_half = session.default_focus_half_extent_norm(atlas_slot_capacity)[n_ax];
        ui.data_mut(|d| {
            d.insert_temp(
                drag_id,
                FocusDrag2d::DrawNew {
                    start_u_norm,
                    start_v_norm,
                    n_half,
                },
            )
        });
        return true;
    }

    false
}

pub fn draw_focus_2d_overlay(
    painter: &egui::Painter,
    session: &ViewerSession,
    kind: PanelKind,
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
) {
    let Some(fb) = session.state().visible_focus_box() else {
        return;
    };
    let extent = dataset_physical_extent(session.manifest());
    let editing = session.state().focus_roi.editing;

    let stroke_w = if editing { 1.8 } else { 1.3 };
    if !is_axis_aligned_slice(session) {
        draw_oblique_focus_polygon(painter, plane, rect, vp, extent, fb, stroke_w);
        return;
    }

    let (u_ax, v_ax, _) = slice_axis_indices(kind);
    let intersects_slice = slice_intersects_focus_box(session, kind, extent, fb);
    let box_rect = focus_rect_on_2d_slice(plane, rect, vp, extent, fb, u_ax, v_ax);

    if intersects_slice {
        painter.rect_stroke(
            box_rect,
            0.0,
            Stroke::new(stroke_w, FOCUS_COLOR),
            egui::StrokeKind::Middle,
        );
        if editing {
            for corner in [
                box_rect.left_top(),
                box_rect.right_top(),
                box_rect.right_bottom(),
                box_rect.left_bottom(),
            ] {
                let hr = Rect::from_center_size(corner, Vec2::splat(7.0));
                painter.rect_filled(hr, 1.0, FOCUS_HOVER_COLOR);
                painter.rect_stroke(
                    hr,
                    1.0,
                    Stroke::new(1.0, Color32::BLACK),
                    egui::StrokeKind::Outside,
                );
            }
        }
    } else {
        draw_dashed_rect(painter, box_rect, FOCUS_GHOST_COLOR);
    }
}

pub fn is_axis_aligned_slice(session: &ViewerSession) -> bool {
    session.state().slices.rotation.w.abs() > 0.9999
}

fn draw_oblique_focus_polygon(
    painter: &egui::Painter,
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    extent: DVec3,
    fb: ClipBounds,
    stroke_w: f32,
) {
    let n = plane.u_axis.cross(plane.v_axis).normalize_or_zero();
    if n.length_squared() < 1e-9 {
        return;
    }
    let bmin = DVec3::new(
        extent.x * fb.min_norm[0],
        extent.y * fb.min_norm[1],
        extent.z * fb.min_norm[2],
    );
    let bmax = DVec3::new(
        extent.x * fb.max_norm[0],
        extent.y * fb.max_norm[1],
        extent.z * fb.max_norm[2],
    );
    let corners = [
        DVec3::new(bmin.x, bmin.y, bmin.z),
        DVec3::new(bmax.x, bmin.y, bmin.z),
        DVec3::new(bmax.x, bmax.y, bmin.z),
        DVec3::new(bmin.x, bmax.y, bmin.z),
        DVec3::new(bmin.x, bmin.y, bmax.z),
        DVec3::new(bmax.x, bmin.y, bmax.z),
        DVec3::new(bmax.x, bmax.y, bmax.z),
        DVec3::new(bmin.x, bmax.y, bmax.z),
    ];
    const EDGES: [(usize, usize); 12] = [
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
    let eps = extent.length().max(1.0) * 1e-6;
    let dup_sq = (eps * 10.0) * (eps * 10.0);
    let mut hits: Vec<DVec3> = Vec::with_capacity(6);
    let mut push_unique = |pt: DVec3| {
        if !hits.iter().any(|h| h.distance_squared(pt) <= dup_sq) {
            hits.push(pt);
        }
    };
    for (i0, i1) in EDGES {
        let p0 = corners[i0];
        let p1 = corners[i1];
        let d0 = (p0 - plane.origin_world).dot(n);
        let d1 = (p1 - plane.origin_world).dot(n);
        if d0.abs() <= eps {
            push_unique(p0);
        }
        if d1.abs() <= eps {
            push_unique(p1);
        }
        if (d0 < -eps && d1 > eps) || (d0 > eps && d1 < -eps) {
            let t = d0 / (d0 - d1);
            push_unique(p0 + (p1 - p0) * t);
        }
    }
    if hits.len() < 3 {
        return;
    }
    let vw = vp[0].max(1) as f32;
    let vh = vp[1].max(1) as f32;
    let mut pts: Vec<Pos2> = hits
        .into_iter()
        .map(|w| {
            let (px, _) = project_world_to_slice(plane, w);
            Pos2::new(
                rect.left() + (px[0] / vw) * rect.width(),
                rect.top() + (px[1] / vh) * rect.height(),
            )
        })
        .collect();
    let inv_n = 1.0 / (pts.len() as f32);
    let cx = pts.iter().map(|p| p.x).sum::<f32>() * inv_n;
    let cy = pts.iter().map(|p| p.y).sum::<f32>() * inv_n;
    pts.sort_by(|a, b| {
        let aa = (a.y - cy).atan2(a.x - cx);
        let ba = (b.y - cy).atan2(b.x - cx);
        aa.total_cmp(&ba)
    });
    painter.add(egui::Shape::closed_line(
        pts,
        Stroke::new(stroke_w, FOCUS_COLOR),
    ));
}

fn slice_intersects_focus_box(
    session: &ViewerSession,
    kind: PanelKind,
    extent: DVec3,
    fb: ClipBounds,
) -> bool {
    let (_, _, n_ax) = slice_axis_indices(kind);
    let ext_arr = [extent.x.max(1e-9), extent.y.max(1e-9), extent.z.max(1e-9)];
    let cur = session.state().slices.cursor_world;
    let c_arr = [cur.x, cur.y, cur.z];
    let n_norm = c_arr[n_ax] / ext_arr[n_ax];
    n_norm >= fb.min_norm[n_ax] - 1e-6 && n_norm <= fb.max_norm[n_ax] + 1e-6
}

fn slice_axis_indices(kind: PanelKind) -> (usize, usize, usize) {
    match kind {
        PanelKind::Xy | PanelKind::Volume3D => (0, 1, 2),
        PanelKind::Xz => (0, 2, 1),
        PanelKind::Yz => (2, 1, 0),
    }
}

fn focus_rect_on_2d_slice(
    plane: &SlicePlane,
    rect: Rect,
    vp: [u32; 2],
    extent: DVec3,
    fb: ClipBounds,
    u_ax: usize,
    v_ax: usize,
) -> Rect {
    let p0_arr = [
        extent.x * fb.min_norm[0],
        extent.y * fb.min_norm[1],
        extent.z * fb.min_norm[2],
    ];
    let mut p1_arr = p0_arr;
    p1_arr[u_ax] = match u_ax {
        0 => extent.x * fb.max_norm[0],
        1 => extent.y * fb.max_norm[1],
        _ => extent.z * fb.max_norm[2],
    };
    p1_arr[v_ax] = match v_ax {
        0 => extent.x * fb.max_norm[0],
        1 => extent.y * fb.max_norm[1],
        _ => extent.z * fb.max_norm[2],
    };
    let (px0, _) = project_world_to_slice(plane, DVec3::from_array(p0_arr));
    let (px1, _) = project_world_to_slice(plane, DVec3::from_array(p1_arr));
    let to_screen = |px: [f32; 2]| -> Pos2 {
        Pos2::new(
            rect.left() + (px[0] / (vp[0].max(1) as f32)) * rect.width(),
            rect.top() + (px[1] / (vp[1].max(1) as f32)) * rect.height(),
        )
    };
    let s0 = to_screen(px0);
    let s1 = to_screen(px1);
    Rect::from_two_pos(s0, s1)
}

fn hit_test_2d_rect(pos: Pos2, box_rect: Rect) -> Option<FocusHandle2d> {
    let corner_tol = 9.0;
    let corners = [
        (box_rect.left_top(), false, false),
        (box_rect.right_top(), true, false),
        (box_rect.right_bottom(), true, true),
        (box_rect.left_bottom(), false, true),
    ];
    for (pt, u_max, v_max) in corners {
        if pos.distance(pt) <= corner_tol {
            return Some(FocusHandle2d::Corner { u_max, v_max });
        }
    }
    let edge_tol = 7.0;
    if pos.y >= box_rect.top() - edge_tol && pos.y <= box_rect.bottom() + edge_tol {
        if (pos.x - box_rect.left()).abs() <= edge_tol {
            return Some(FocusHandle2d::EdgeU { is_max: false });
        }
        if (pos.x - box_rect.right()).abs() <= edge_tol {
            return Some(FocusHandle2d::EdgeU { is_max: true });
        }
    }
    if pos.x >= box_rect.left() - edge_tol && pos.x <= box_rect.right() + edge_tol {
        if (pos.y - box_rect.top()).abs() <= edge_tol {
            return Some(FocusHandle2d::EdgeV { is_max: false });
        }
        if (pos.y - box_rect.bottom()).abs() <= edge_tol {
            return Some(FocusHandle2d::EdgeV { is_max: true });
        }
    }
    if box_rect.contains(pos) {
        return Some(FocusHandle2d::Interior);
    }
    None
}

fn draw_dashed_rect(painter: &egui::Painter, rect: Rect, color: Color32) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let stroke = Stroke::new(1.1, color);
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        let len = a.distance(b);
        if len < 1.0 {
            continue;
        }
        let dir = (b - a) / len;
        let mut d = 0.0;
        let dash = 6.0;
        let gap = 4.0;
        while d < len {
            let end = (d + dash).min(len);
            painter.line_segment([a + dir * d, a + dir * end], stroke);
            d += dash + gap;
        }
    }
}

pub fn clear_focus_2d_drag(ui: &egui::Ui, kind: PanelKind) {
    let drag_id = ui.scope_id().with(("focus_drag_2d", kind));
    ui.data_mut(|d| d.remove::<FocusDrag2d>(drag_id));
}

pub(crate) fn shift_axis_bounds(bounds: &mut ClipBounds, axis: usize, delta: f64) {
    let span = (bounds.max_norm[axis] - bounds.min_norm[axis]).clamp(0.0, 1.0);
    let lo = (bounds.min_norm[axis] + delta).clamp(0.0, 1.0 - span);
    bounds.min_norm[axis] = lo;
    bounds.max_norm[axis] = (lo + span).min(1.0);
}

fn ordered_range(a: f64, b: f64, min_span: f64) -> (f64, f64) {
    let lo = a.min(b);
    let hi = a.max(b);
    if hi - lo >= min_span {
        (lo, hi)
    } else if lo + min_span <= 1.0 {
        (lo, lo + min_span)
    } else {
        ((1.0 - min_span).max(0.0), 1.0)
    }
}

pub(crate) fn min_axis_span_norm(dim: u32) -> f64 {
    (2.0 / f64::from(dim.max(1))).clamp(0.002, 0.25)
}
