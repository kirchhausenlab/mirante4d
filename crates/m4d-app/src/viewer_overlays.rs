use crate::focus_3d::draw_focus_3d_handles;
use crate::focus_ui::{draw_focus_2d_overlay, is_axis_aligned_slice};
use crate::roi_interact_state::RoiInteractState;
use crate::roi_overlay_3d::draw_roi_3d_overlays;
use crate::roi_overlay_draw::draw_roi_2d_overlays;
use crate::widgets::srgb_to_color32;
use egui::{Color32, Pos2, Rect, Stroke};
use glam::DVec3;
use m4d_format::dataset_physical_extent;
use m4d_render::{SlicePlane, compute_scale_bar};
use m4d_viewer::{ActiveTool, PanelKind, SegToolKind, ViewerSession, project_world_to_slice};
use std::time::Instant;

#[allow(clippy::too_many_arguments)]
pub fn draw_panel_overlays(
    ui: &egui::Ui,
    session: &ViewerSession,
    roi_interact: &RoiInteractState,
    kind: PanelKind,
    rect: Rect,
    vp: [u32; 2],
    resp: &egui::Response,
    now: Instant,
) {
    let painter = ui.painter_at(rect);
    let state = session.state();
    let unit = state.effective_physical_unit(session.manifest());

    let ctrl_held = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);

    if kind == PanelKind::Volume3D {
        if state.show_scale_bar && state.camera.orthographic {
            let um_per_pt = (state.camera.ortho_half_height.max(1e-3) * 2.0)
                / f64::from(rect.height().max(1.0));
            draw_scale_bar(&painter, rect, um_per_pt, unit);
        }
        draw_focus_3d_handles(&painter, session, roi_interact, rect, vp);
        draw_roi_3d_overlays(&painter, session, roi_interact, rect, vp, ctrl_held);
        return;
    }

    let plane = state.slices.to_slice_plane(kind, vp);
    let to_screen = |px: [f32; 2]| -> Pos2 {
        Pos2::new(
            rect.left() + (px[0] / (vp[0].max(1) as f32)) * rect.width(),
            rect.top() + (px[1] / (vp[1].max(1) as f32)) * rect.height(),
        )
    };

    let ext = dataset_physical_extent(session.manifest());
    if state.volume_params.show_bounding_box {
        draw_box_intersection(
            &painter,
            &plane,
            DVec3::ZERO,
            ext,
            Color32::from_rgb(240, 225, 40),
            &to_screen,
        );
    }
    if state.volume_params.show_clipping_box {
        let clip = state.volume_params.clip;
        let cmin = DVec3::new(
            ext.x * clip.min_norm[0],
            ext.y * clip.min_norm[1],
            ext.z * clip.min_norm[2],
        );
        let cmax = DVec3::new(
            ext.x * clip.max_norm[0],
            ext.y * clip.max_norm[1],
            ext.z * clip.max_norm[2],
        );
        draw_box_intersection(
            &painter,
            &plane,
            cmin,
            cmax,
            Color32::from_rgb(240, 65, 65),
            &to_screen,
        );
    }
    if let Some(fb) = state.visible_focus_box() {
        if is_axis_aligned_slice(session) {
            draw_focus_2d_overlay(&painter, session, kind, &plane, rect, vp);
        } else {
            let fmin = DVec3::new(
                ext.x * fb.min_norm[0],
                ext.y * fb.min_norm[1],
                ext.z * fb.min_norm[2],
            );
            let fmax = DVec3::new(
                ext.x * fb.max_norm[0],
                ext.y * fb.max_norm[1],
                ext.z * fb.max_norm[2],
            );
            draw_box_intersection(
                &painter,
                &plane,
                fmin,
                fmax,
                Color32::from_rgb(38, 230, 255),
                &to_screen,
            );
        }
    }

    let (cur_px, _) = project_world_to_slice(&plane, state.slices.cursor_world);
    let cur_screen = to_screen(cur_px);
    if state.show_crosshairs {
        let cross_col = Color32::from_rgba_unmultiplied(120, 200, 255, 130);
        painter.line_segment(
            [
                Pos2::new(rect.left(), cur_screen.y),
                Pos2::new(rect.right(), cur_screen.y),
            ],
            Stroke::new(1.0, cross_col),
        );
        painter.line_segment(
            [
                Pos2::new(cur_screen.x, rect.top()),
                Pos2::new(cur_screen.x, rect.bottom()),
            ],
            Stroke::new(1.0, cross_col),
        );
    }

    if state.volume_params.show_axes {
        let axis_len = ext.max_element().max(1.0) * 0.08;
        for (dir, col) in [
            (DVec3::X, Color32::from_rgb(240, 70, 70)),
            (DVec3::Y, Color32::from_rgb(70, 235, 90)),
            (DVec3::Z, Color32::from_rgb(80, 145, 250)),
        ] {
            let (end_px, _) =
                project_world_to_slice(&plane, state.slices.cursor_world + dir * axis_len);
            painter.line_segment([cur_screen, to_screen(end_px)], Stroke::new(1.6, col));
        }
    }

    let tracks_2d = session.annotations().build_2d_track_overlay(
        &plane,
        session.displayed_timepoint(),
        session.pulse_phase_secs(now),
    );
    for tr in tracks_2d {
        let col = srgb_to_color32(tr.color_srgb);
        if tr.trail_px.len() >= 2 {
            let pts: Vec<Pos2> = tr.trail_px.iter().map(|&p| to_screen(p)).collect();
            painter.add(egui::Shape::line(pts, Stroke::new(tr.line_width, col)));
        }
        for p in tr.past_centroids_px {
            painter.circle_filled(to_screen(p), 2.5, col);
        }
        if let Some(cp) = tr.current_px {
            let s = to_screen(cp);
            painter.circle_filled(s, tr.current_radius_px, col);
            if tr.is_selected {
                painter.circle_stroke(
                    s,
                    tr.current_radius_px + 2.0,
                    Stroke::new(1.5, Color32::WHITE),
                );
            }
        }
    }

    draw_roi_2d_overlays(&painter, session, roi_interact, kind, rect, vp, ctrl_held);

    let brush_cursor_active = resp.hovered()
        && matches!(
            state.active_tool,
            ActiveTool::Seg(SegToolKind::PaintBrush | SegToolKind::EraseBrush)
        );

    if brush_cursor_active && let Some(pos) = resp.hover_pos() {
        let um_per_px = plane.micrometers_per_pixel().max(1e-6);
        let sp = session.manifest().effective_spacing_micrometers();
        let u_sp = plane.u_axis.x.abs() * sp[0]
            + plane.u_axis.y.abs() * sp[1]
            + plane.u_axis.z.abs() * sp[2];
        let v_sp = plane.v_axis.x.abs() * sp[0]
            + plane.v_axis.y.abs() * sp[1]
            + plane.v_axis.z.abs() * sp[2];
        let rad_um = if session.annotations().brush_physical {
            session.annotations().brush_radius
        } else {
            session.annotations().brush_radius * (u_sp + v_sp) * 0.5
        };
        let rad_px = ((rad_um / um_per_px) as f32).clamp(2.5, 240.0);
        painter.circle_stroke(pos, rad_px + 1.0, Stroke::new(1.5, Color32::BLACK));
        painter.circle_stroke(pos, rad_px, Stroke::new(1.5, Color32::WHITE));
    }

    if state.show_hover_aid
        && state.hover_panel == Some(kind)
        && resp.hovered()
        && !brush_cursor_active
        && let Some(h) = state.hover.as_ref().filter(|h| h.hit)
    {
        let sp = session.manifest().effective_spacing_micrometers();
        let v0 = DVec3::new(
            h.voxel_pos.x.floor() * sp[0],
            h.voxel_pos.y.floor() * sp[1],
            h.voxel_pos.z.floor() * sp[2],
        );
        let v1 = v0 + DVec3::new(sp[0], sp[1], sp[2]);
        draw_box_intersection_stroked(
            &painter,
            &plane,
            v0,
            v1,
            Stroke::new(2.5, Color32::BLACK),
            Stroke::new(1.2, Color32::WHITE),
            &to_screen,
        );
    }

    if state.show_scale_bar {
        let um_per_pt = (plane.half_extent_uv[1] * 2.0) / f64::from(rect.height().max(1.0));
        draw_scale_bar(&painter, rect, um_per_pt, unit);
    }
}

fn draw_box_intersection(
    painter: &egui::Painter,
    plane: &SlicePlane,
    bmin: DVec3,
    bmax: DVec3,
    color: Color32,
    to_screen: &impl Fn([f32; 2]) -> Pos2,
) {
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
    let edges = [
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
    let n = plane.normal();
    let d0 = plane.origin_world.dot(n);
    let mut hits = Vec::new();
    for (a, b) in edges {
        let da = corners[a].dot(n) - d0;
        let db = corners[b].dot(n) - d0;
        if (da <= 0.0 && db >= 0.0) || (da >= 0.0 && db <= 0.0) {
            let denom = da - db;
            if denom.abs() > 1e-9 {
                let t = (da / denom).clamp(0.0, 1.0);
                hits.push(corners[a].lerp(corners[b], t));
            }
        }
    }
    if hits.len() < 3 {
        return;
    }
    let center = hits.iter().copied().sum::<DVec3>() / (hits.len() as f64);
    hits.sort_by(|p, q| {
        let dp = *p - center;
        let dq = *q - center;
        let ap = dp.dot(plane.v_axis).atan2(dp.dot(plane.u_axis));
        let aq = dq.dot(plane.v_axis).atan2(dq.dot(plane.u_axis));
        ap.partial_cmp(&aq).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut screen_pts: Vec<Pos2> = hits
        .iter()
        .map(|&p| to_screen(project_world_to_slice(plane, p).0))
        .collect();
    if let Some(&first) = screen_pts.first() {
        screen_pts.push(first);
    }
    painter.add(egui::Shape::line(screen_pts, Stroke::new(1.2, color)));
}

fn draw_box_intersection_stroked(
    painter: &egui::Painter,
    plane: &SlicePlane,
    bmin: DVec3,
    bmax: DVec3,
    outer: Stroke,
    inner: Stroke,
    to_screen: &impl Fn([f32; 2]) -> Pos2,
) {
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
    let edges = [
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
    let n = plane.normal();
    let d0 = plane.origin_world.dot(n);
    let mut hits = Vec::new();
    for (a, b) in edges {
        let da = corners[a].dot(n) - d0;
        let db = corners[b].dot(n) - d0;
        if (da <= 0.0 && db >= 0.0) || (da >= 0.0 && db <= 0.0) {
            let denom = da - db;
            if denom.abs() > 1e-9 {
                let t = (da / denom).clamp(0.0, 1.0);
                hits.push(corners[a].lerp(corners[b], t));
            }
        }
    }
    if hits.len() < 3 {
        return;
    }
    let center = hits.iter().copied().sum::<DVec3>() / (hits.len() as f64);
    hits.sort_by(|p, q| {
        let dp = *p - center;
        let dq = *q - center;
        let ap = dp.dot(plane.v_axis).atan2(dp.dot(plane.u_axis));
        let aq = dq.dot(plane.v_axis).atan2(dq.dot(plane.u_axis));
        ap.partial_cmp(&aq).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut screen_pts: Vec<Pos2> = hits
        .iter()
        .map(|&p| to_screen(project_world_to_slice(plane, p).0))
        .collect();
    if let Some(&first) = screen_pts.first() {
        screen_pts.push(first);
    }
    painter.add(egui::Shape::line(screen_pts.clone(), outer));
    painter.add(egui::Shape::line(screen_pts, inner));
}

fn draw_scale_bar(
    painter: &egui::Painter,
    rect: Rect,
    um_per_pt: f64,
    unit: Option<m4d_format::PhysicalUnit>,
) {
    let Some(bar) = compute_scale_bar(um_per_pt, rect.width().max(0.0) as u32, unit) else {
        return;
    };
    let margin = 10.0;
    let pad_x = 6.0;
    let font = egui::FontId::new(11.0, crate::theme::semibold_family());
    let label_w = crate::viewer_bar::measure_text_width(painter, &bar.label, &font);
    let max_inner_w = (rect.width() - 2.0 * margin - 2.0 * pad_x).max(20.0);
    let bar_w = bar.pixel_width.min(max_inner_w);
    let content_w = bar_w.max(label_w).min(max_inner_w);
    let pill_left = rect.left() + margin;
    let pill_right = (pill_left + content_w + 2.0 * pad_x).min(rect.right() - margin);
    let cx = (pill_left + pill_right) * 0.5;
    let x0 = cx - bar_w * 0.5;
    let x1 = cx + bar_w * 0.5;
    let y = rect.bottom() - margin - 6.0;
    let pill = Rect::from_min_max(
        Pos2::new(pill_left, y - 20.0),
        Pos2::new(pill_right, y + 6.0),
    );
    painter.rect_filled(
        pill,
        egui::CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(12, 14, 16, 150),
    );
    painter.line_segment(
        [Pos2::new(x0, y), Pos2::new(x1, y)],
        Stroke::new(4.0, Color32::WHITE),
    );
    painter.text(
        Pos2::new(cx, y - 5.0),
        egui::Align2::CENTER_BOTTOM,
        bar.label,
        font,
        Color32::WHITE,
    );
}
