use crate::focus_3d::{clear_focus_3d_drag, handle_focus_3d_input};
use crate::focus_ui::{clear_focus_2d_drag, handle_focus_2d_input};
use crate::icons::{Icon, overlay_icon_button};
use crate::roi_interact_2d::handle_roi_2d_input;
use crate::roi_interact_3d::handle_roi_3d_input;
use crate::roi_interact_state::RoiInteractState;
use crate::theme::{UiPalette, semibold_family};
use crate::tooltips::{InteractiveSense, tip_interact};
use crate::viewer_input::handle_panel_input;
use crate::viewer_overlays::draw_panel_overlays;
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, TextureId, Vec2};
use m4d_viewer::{ActiveTool, LayoutMode, PanelKind, PanelViewports, ViewerCommand, ViewerSession};
use std::time::Instant;

pub struct ViewportResult {
    pub viewports: PanelViewports,
    pub panel_rects: [Option<Rect>; 4],
    pub pixels_per_point: f32,
    pub status_error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn show_viewports(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    roi_interact: &mut RoiInteractState,
    tex_ids: [TextureId; 4],
    atlas_slot_capacity: usize,
    max_tex_dim: u32,
    now: Instant,
) -> ViewportResult {
    let ppp = ui.ctx().pixels_per_point().clamp(0.5, 8.0);
    let mut result = ViewportResult {
        viewports: PanelViewports {
            xy: [0, 0],
            xz: [0, 0],
            yz: [0, 0],
            vol3d: [0, 0],
        },
        panel_rects: [None; 4],
        pixels_per_point: ppp,
        status_error: None,
    };
    let mut any_hovered = false;
    let avail = ui.available_size();
    let layout = session.state().layout;
    let gap = 1.0;

    let (
        primary_down_in,
        primary_pressed_in,
        primary_released_in,
        shift_held_in,
        ctrl_held_in,
        secondary_down_in,
    ) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.primary_pressed(),
            i.pointer.primary_released(),
            i.modifiers.shift,
            i.modifiers.ctrl || i.modifiers.command,
            i.pointer.secondary_down(),
        )
    });
    if (!primary_down_in
        || primary_pressed_in
        || primary_released_in
        || !shift_held_in
        || ctrl_held_in
        || secondary_down_in
        || ui.ctx().dragged_id().is_none())
        && session.state().has_rotation_drag_latch()
    {
        session.dispatch(ViewerCommand::EndNavigationDrag);
    }

    match layout {
        LayoutMode::FourPanelRight | LayoutMode::FourPanelLeft => {
            let (top, bot) = if layout == LayoutMode::FourPanelRight {
                (
                    [PanelKind::Xy, PanelKind::Yz],
                    [PanelKind::Xz, PanelKind::Volume3D],
                )
            } else {
                (
                    [PanelKind::Xy, PanelKind::Xz],
                    [PanelKind::Volume3D, PanelKind::Yz],
                )
            };
            let w = ((avail.x - gap) * 0.5).max(80.0);
            let h = ((avail.y - gap) * 0.5).max(80.0);
            for (row_idx, row) in [top, bot].into_iter().enumerate() {
                if row_idx > 0 {
                    ui.add_space(gap);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                    for kind in row {
                        any_hovered |= draw_panel(
                            ui,
                            session,
                            roi_interact,
                            kind,
                            tex_ids[kind.index()],
                            [w, h],
                            atlas_slot_capacity,
                            max_tex_dim,
                            &mut result,
                            now,
                        );
                    }
                });
            }
        }
        LayoutMode::Xy | LayoutMode::Xz | LayoutMode::Yz | LayoutMode::Volume3D => {
            let kind = match layout {
                LayoutMode::Xy => PanelKind::Xy,
                LayoutMode::Xz => PanelKind::Xz,
                LayoutMode::Yz => PanelKind::Yz,
                _ => PanelKind::Volume3D,
            };
            any_hovered |= draw_panel(
                ui,
                session,
                roi_interact,
                kind,
                tex_ids[kind.index()],
                [avail.x.max(80.0), avail.y.max(80.0)],
                atlas_slot_capacity,
                max_tex_dim,
                &mut result,
                now,
            );
        }
        LayoutMode::Xy3D | LayoutMode::Xz3D | LayoutMode::Yz3D => {
            let left = match layout {
                LayoutMode::Xy3D => PanelKind::Xy,
                LayoutMode::Xz3D => PanelKind::Xz,
                _ => PanelKind::Yz,
            };
            let w = ((avail.x - gap) * 0.5).max(80.0);
            let h = avail.y.max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                for kind in [left, PanelKind::Volume3D] {
                    any_hovered |= draw_panel(
                        ui,
                        session,
                        roi_interact,
                        kind,
                        tex_ids[kind.index()],
                        [w, h],
                        atlas_slot_capacity,
                        max_tex_dim,
                        &mut result,
                        now,
                    );
                }
            });
        }
    }

    let (primary_down, secondary_down) =
        ui.input(|i| (i.pointer.primary_down(), i.pointer.secondary_down()));
    if session.annotations().active_seg_stroke_panel().is_some() && !secondary_down {
        if let Err(err) = session.annotations_mut().finish_seg_stroke(false) {
            result.status_error = Some(format!("Failed to commit stroke: {err}"));
        }
        session.mark_all_dirty();
    }
    if !secondary_down
        && let Some((tid, drag_t, final_pos)) = session.annotations_mut().drag_track_override.take()
    {
        if let Some(tracks) = session.annotations_mut().tracks_mut() {
            let _ = tracks.set_point(tid, drag_t, [final_pos.x, final_pos.y, final_pos.z]);
        }
        session.mark_all_dirty();
    }
    if !primary_down && !secondary_down {
        if session.state().is_interacting {
            session.dispatch(ViewerCommand::SetInteracting(false));
        }
        if session.state().focus_roi.draft_bounds.is_some() {
            session.dispatch(ViewerCommand::CommitFocusRoiBounds);
        }
    }
    roi_interact.clear_latches_if_released(primary_down, secondary_down);

    if !any_hovered && session.annotations().active_seg_stroke_panel().is_none() {
        session.set_hover(None);
        session.annotations_mut().hovered_track_id = None;
    }

    result
}

#[allow(clippy::too_many_arguments)]
fn draw_panel(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    roi_interact: &mut RoiInteractState,
    kind: PanelKind,
    tex_id: TextureId,
    size: [f32; 2],
    atlas_slot_capacity: usize,
    max_tex_dim: u32,
    out: &mut ViewportResult,
    now: Instant,
) -> bool {
    let pal = UiPalette::from_visuals(ui.visuals());
    #[allow(clippy::disallowed_methods)]
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size[0], size[1]), Sense::click_and_drag());
    out.panel_rects[kind.index()] = Some(rect);

    ui.painter().rect_filled(rect, 0.0, pal.canvas_bg);

    let res_scale = if kind == PanelKind::Volume3D {
        session.state().resolution_scale
    } else {
        1.0
    };
    let max_dim = max_tex_dim.max(1);
    let ppp = out.pixels_per_point;
    let px_w = ((rect.width() * ppp * res_scale).round() as u32).clamp(1, max_dim);
    let px_h = ((rect.height() * ppp * res_scale).round() as u32).clamp(1, max_dim);
    let full_w = (rect.width().round() as u32).max(1);
    let full_h = (rect.height().round() as u32).max(1);
    let vp = [px_w, px_h];
    match kind {
        PanelKind::Xy => out.viewports.xy = vp,
        PanelKind::Xz => out.viewports.xz = vp,
        PanelKind::Yz => out.viewports.yz = vp,
        PanelKind::Volume3D => out.viewports.vol3d = vp,
    }

    if tex_id != TextureId::default() {
        ui.painter().image(
            tex_id,
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    let overlay_consumed = draw_floating_panel_chrome(ui, session, kind, rect);

    let (primary_pressed, ctrl_held) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.modifiers.ctrl || i.modifiers.command,
        )
    });
    let panel_can_press =
        !overlay_consumed && resp.hovered() && ui.ctx().dragged_id().is_none_or(|id| id == resp.id);
    if panel_can_press && primary_pressed && ctrl_held {
        roi_interact.ctrl_press_latched = true;
    }

    let focus_consumed = if !overlay_consumed {
        if kind == PanelKind::Volume3D {
            handle_focus_3d_input(
                ui,
                session,
                roi_interact,
                rect,
                &resp,
                [full_w, full_h],
                atlas_slot_capacity,
            )
        } else {
            handle_focus_2d_input(
                ui,
                session,
                roi_interact,
                kind,
                rect,
                &resp,
                [full_w, full_h],
                atlas_slot_capacity,
            )
        }
    } else {
        if !ui.input(|i| i.pointer.secondary_down())
            || session.state().active_tool != ActiveTool::FocusBox
        {
            if kind == PanelKind::Volume3D {
                clear_focus_3d_drag(roi_interact);
            } else {
                clear_focus_2d_drag(roi_interact, kind);
            }
        }
        false
    };

    let roi_consumed = if !overlay_consumed && !focus_consumed {
        if kind == PanelKind::Volume3D {
            handle_roi_3d_input(
                ui,
                session,
                roi_interact,
                rect,
                &resp,
                [full_w, full_h],
                now,
            )
        } else {
            handle_roi_2d_input(
                ui,
                session,
                roi_interact,
                kind,
                rect,
                &resp,
                [full_w, full_h],
            )
        }
    } else {
        false
    };

    if !overlay_consumed && !focus_consumed && !roi_consumed {
        handle_panel_input(
            ui,
            session,
            roi_interact,
            kind,
            rect,
            &resp,
            [full_w, full_h],
            now,
        );
    }
    draw_panel_overlays(
        ui,
        session,
        roi_interact,
        kind,
        rect,
        [full_w, full_h],
        &resp,
        now,
    );

    ui.painter()
        .rect_stroke(rect, 0.0, Stroke::new(1.0, pal.border), StrokeKind::Inside);

    resp.hovered() && resp.hover_pos().is_some() && !overlay_consumed
}

fn draw_floating_panel_chrome(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    kind: PanelKind,
    rect: Rect,
) -> bool {
    let pad = 8.0;
    let badge_w = 30.0;
    let badge_h = 22.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.left() + pad, rect.top() + pad),
        Vec2::new(badge_w, badge_h),
    );
    ui.painter().rect(
        badge_rect,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(18, 20, 22, 185),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(92, 100, 106, 130)),
        StrokeKind::Inside,
    );
    ui.painter().text(
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        kind.title(),
        FontId::new(11.5, semibold_family()),
        Color32::from_rgb(230, 234, 236),
    );

    let layout = session.state().layout;
    let btn_sz = 24.0;
    let btn_gap = 4.0;
    let mut hovered_any = false;

    let r_right = Rect::from_min_size(
        Pos2::new(rect.right() - pad - btn_sz, rect.top() + pad),
        Vec2::splat(btn_sz),
    );
    let r_left = Rect::from_min_size(
        Pos2::new(r_right.left() - btn_gap - btn_sz, rect.top() + pad),
        Vec2::splat(btn_sz),
    );

    if kind == PanelKind::Volume3D {
        if layout == LayoutMode::Volume3D {
            let b_left = overlay_icon_button(
                ui,
                r_left,
                ui.scope_id().with(("panel-4l", kind)),
                Icon::FourPanelLeft,
                false,
                "4-panel (3D bottom-left)",
            );
            hovered_any |= b_left.hovered();
            if b_left.clicked() {
                session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelLeft));
            }
            let b_right = overlay_icon_button(
                ui,
                r_right,
                ui.scope_id().with(("panel-4r", kind)),
                Icon::FourPanelRight,
                false,
                "4-panel (3D bottom-right)",
            );
            hovered_any |= b_right.hovered();
            if b_right.clicked() {
                session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
            }
        } else {
            let flip_icon = if layout == LayoutMode::FourPanelRight {
                Icon::FourPanelLeft
            } else {
                Icon::FourPanelRight
            };
            let flip_tip = if layout.is_four_panel() {
                "Flip 3D panel side"
            } else {
                "4-panel layout"
            };
            let b_flip = overlay_icon_button(
                ui,
                r_left,
                ui.scope_id().with(("panel-flip", kind)),
                flip_icon,
                false,
                flip_tip,
            );
            hovered_any |= b_flip.hovered();
            if b_flip.clicked() {
                if layout.is_four_panel() {
                    session.dispatch(ViewerCommand::FlipFourPanel);
                } else {
                    session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
                }
            }
            let b_max = overlay_icon_button(
                ui,
                r_right,
                ui.scope_id().with(("panel-max", kind)),
                Icon::Maximize,
                false,
                "Maximize 3D",
            );
            hovered_any |= b_max.hovered();
            if b_max.clicked() {
                session.dispatch(ViewerCommand::ToggleMaximizePanel(kind));
            }
        }

        if !layout.is_single() {
            let sec_active = session.state().show_slice_planes_3d;
            let pill_w = 68.0;
            let pill_h = 22.0;
            let pill_rect = Rect::from_min_size(
                Pos2::new(rect.right() - pad - pill_w, rect.bottom() - pad - pill_h),
                Vec2::new(pill_w, pill_h),
            );
            let ((), sec_resp) = tip_interact(
                ui,
                pill_rect,
                ui.scope_id().with("panel-3d-sections"),
                InteractiveSense::Click,
                "Toggle 2D slice plane intersections in 3D view",
                |ui, sec_resp| {
                    let bg = if sec_active && sec_resp.hovered() {
                        Color32::from_rgba_unmultiplied(78, 92, 100, 232)
                    } else if sec_active {
                        Color32::from_rgba_unmultiplied(59, 68, 72, 220)
                    } else if sec_resp.hovered() {
                        Color32::from_rgba_unmultiplied(44, 48, 52, 210)
                    } else {
                        Color32::from_rgba_unmultiplied(18, 20, 22, 180)
                    };
                    let border = if sec_active && sec_resp.hovered() {
                        Color32::from_rgba_unmultiplied(215, 226, 232, 235)
                    } else if sec_active {
                        Color32::from_rgba_unmultiplied(169, 186, 194, 220)
                    } else if sec_resp.hovered() {
                        Color32::from_rgba_unmultiplied(140, 152, 160, 185)
                    } else {
                        Color32::from_rgba_unmultiplied(92, 100, 106, 140)
                    };
                    ui.painter().rect(
                        pill_rect,
                        CornerRadius::same(3),
                        bg,
                        Stroke::new(1.0, border),
                        StrokeKind::Inside,
                    );
                    ui.painter().text(
                        pill_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Sections",
                        FontId::new(11.5, semibold_family()),
                        if sec_active || sec_resp.hovered() {
                            Color32::from_rgb(235, 240, 244)
                        } else {
                            Color32::from_rgb(185, 194, 200)
                        },
                    );
                    (
                        (),
                        egui::WidgetInfo::labeled(egui::Role::CheckBox, true, "Sections"),
                    )
                },
            );
            hovered_any |= sec_resp.hovered();
            if sec_resp.clicked() {
                session.dispatch(ViewerCommand::SetShowSlicePlanes3D(!sec_active));
            }
        }
    } else {
        let is_max = layout == LayoutMode::single_for(kind);
        let is_paired = layout == LayoutMode::paired_with_3d(kind);

        let (pair_icon, pair_tip) = if is_paired {
            (Icon::FourPanelRight, "4-panel layout")
        } else {
            (Icon::Pair3D, "Pair with 3D")
        };
        let b_pair = overlay_icon_button(
            ui,
            r_left,
            ui.scope_id().with(("panel-pair", kind)),
            pair_icon,
            is_paired,
            pair_tip,
        );
        hovered_any |= b_pair.hovered();
        if b_pair.clicked() {
            session.dispatch(ViewerCommand::PairPanelWith3D(kind));
        }

        let (max_icon, max_tip) = if is_max {
            (Icon::FourPanelRight, "Restore 4-panel")
        } else {
            (Icon::Maximize, "Maximize panel")
        };
        let b_max = overlay_icon_button(
            ui,
            r_right,
            ui.scope_id().with(("panel-max", kind)),
            max_icon,
            is_max,
            max_tip,
        );
        hovered_any |= b_max.hovered();
        if b_max.clicked() {
            session.dispatch(ViewerCommand::ToggleMaximizePanel(kind));
        }
    }

    hovered_any
}
