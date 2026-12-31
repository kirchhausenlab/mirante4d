use crate::roi_interact_2d::{hits_active_roi_2d, pick_roi_2d};
use crate::roi_interact_3d::{hits_active_roi_3d, pick_roi_3d};
use crate::roi_interact_state::RoiInteractState;
use egui::Rect;
use m4d_format::physical_to_voxel;
use m4d_viewer::{
    ActiveTool, ChannelSelection, FillSeedRequest, PanelKind, SegToolKind, TrackToolKind,
    ViewerCommand, ViewerSession,
};
use std::time::Instant;

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_panel_input(
    ui: &egui::Ui,
    session: &mut ViewerSession,
    roi_interact: &mut RoiInteractState,
    kind: PanelKind,
    rect: Rect,
    resp: &egui::Response,
    vp: [u32; 2],
    now: Instant,
) {
    if resp.hovered() || resp.dragged() || resp.clicked() || resp.secondary_clicked() {
        session.dispatch(ViewerCommand::SetActivePanel(kind));
    }

    let (
        modifiers,
        wheel_px,
        raw_scroll_y,
        wheel_x_px,
        raw_scroll_x,
        pinch_zoom,
        pointer_moved,
        primary_down,
        secondary_pressed,
        secondary_down,
        latest_pos,
        press_origin,
    ) = ui.input(|i| {
        let mut w_px = 0.0f32;
        let mut raw_y = 0.0f32;
        let mut wx_px = 0.0f32;
        let mut raw_x = 0.0f32;
        let mut pinch = 1.0f32;
        for ev in &i.events {
            match ev {
                egui::Event::MouseWheel { unit, delta, .. } => {
                    let scale = match unit {
                        egui::MouseWheelUnit::Point => 1.0,
                        egui::MouseWheelUnit::Line => 40.0,
                        egui::MouseWheelUnit::Page => 120.0,
                    };
                    raw_y += delta.y;
                    w_px += delta.y * scale;
                    raw_x += delta.x;
                    wx_px += delta.x * scale;
                }
                egui::Event::Zoom(z) => {
                    pinch *= *z;
                }
                _ => {}
            }
        }
        (
            i.modifiers,
            w_px,
            raw_y,
            wx_px,
            raw_x,
            pinch,
            i.pointer.delta().length_sq() > 0.0,
            i.pointer.primary_down(),
            i.pointer.secondary_pressed(),
            i.pointer.secondary_down(),
            i.pointer.latest_pos(),
            i.pointer.press_origin(),
        )
    });
    let ctrl_held = modifiers.ctrl || modifiers.command;
    let can_start_pointer = resp.hovered() && ui.ctx().dragged_id().is_none_or(|id| id == resp.id);

    let stroke_on_this_panel = session.annotations().active_seg_stroke_panel() == Some(kind);
    let epoch_id = ui.scope_id().with(("hover_epoch", kind));
    let time_id = ui.scope_id().with(("hover_3d_time", kind));
    let last_epoch: u64 = ui.data_mut(|d| d.get_temp(epoch_id).unwrap_or(0));
    let cur_epoch = session.state().view_epoch;

    let dragging_primary = resp.dragged_by(egui::PointerButton::Primary);
    let dragging_track = session.annotations().drag_track_override.is_some();
    if (dragging_primary || dragging_track) && !stroke_on_this_panel {
        session.set_hover_on_panel(None, None);
    } else if resp.hovered()
        && !dragging_primary
        && !dragging_track
        && !stroke_on_this_panel
        && let Some(pos) = resp.hover_pos()
    {
        let need_repick = pointer_moved
            || session.state().hover.is_none()
            || session.state().hover_panel != Some(kind)
            || last_epoch != cur_epoch;
        let throttled_3d =
            if kind == PanelKind::Volume3D && pointer_moved && last_epoch == cur_epoch {
                let last_t: Option<Instant> = ui.data_mut(|d| d.get_temp(time_id));
                last_t.is_some_and(|t| {
                    now.saturating_duration_since(t) < std::time::Duration::from_millis(33)
                })
            } else {
                false
            };
        if need_repick && !throttled_3d {
            let px = f64::from(pos.x - rect.left());
            let py = f64::from(pos.y - rect.top());
            let pick = session.pick_panel(kind, px, py, vp);
            session.set_hover_on_panel(Some(kind), Some(pick));
            ui.data_mut(|d| {
                d.insert_temp(epoch_id, cur_epoch);
                if kind == PanelKind::Volume3D {
                    d.insert_temp(time_id, now);
                }
            });
            let cur_t = session.displayed_timepoint();
            let hovered_tr = if kind.is_slice() {
                let plane = session.state().slices.to_slice_plane(kind, vp);
                session.annotations().pick_track_2d(&plane, px, py, cur_t)
            } else {
                let view = session.state().camera.to_camera_view(vp);
                session.annotations().pick_track_3d(&view, px, py, cur_t)
            };
            session.annotations_mut().hovered_track_id = hovered_tr.map(|(_, tid)| tid);
        }
    }

    let bare_click_ok = resp.clicked()
        && !ctrl_held
        && !modifiers.shift
        && !modifiers.alt
        && !secondary_down
        && !roi_interact.ctrl_press_latched
        && !roi_interact.esc_canceled_primary
        && !roi_interact.primary_drag_moved
        && !roi_interact.has_pending_p0();
    if bare_click_ok
        && let Some(pos) = resp.interact_pointer_pos()
        && press_origin.is_none_or(|orig| orig.distance(pos) <= 3.0)
    {
        let px = f64::from(pos.x - rect.left());
        let py = f64::from(pos.y - rect.top());
        let active_tool = session.state().active_tool;
        let roi_priority = matches!(active_tool, ActiveTool::Hand | ActiveTool::Roi(_));
        let cur_t = session.displayed_timepoint();

        if roi_priority {
            let hit_active = if kind.is_slice() {
                hits_active_roi_2d(session, kind, rect, vp, pos)
            } else {
                hits_active_roi_3d(session, rect, vp, pos)
            };
            let picked_roi = if kind.is_slice() {
                pick_roi_2d(session, kind, rect, vp, pos)
            } else {
                pick_roi_3d(session, rect, vp, pos)
            };
            if let Some(rid) = picked_roi {
                if !hit_active {
                    session.select_saved_roi(rid, false);
                }
            } else if !hit_active {
                let picked_tr = if kind.is_slice() {
                    let plane = session.state().slices.to_slice_plane(kind, vp);
                    session.annotations().pick_track_2d(&plane, px, py, cur_t)
                } else {
                    let view = session.state().camera.to_camera_view(vp);
                    session.annotations().pick_track_3d(&view, px, py, cur_t)
                };
                if let Some((ch_id, tid)) = picked_tr {
                    if session
                        .annotations()
                        .active_roi()
                        .is_some_and(|a| a.linked_saved_id.is_none())
                    {
                        session.annotations_mut().dismiss_active_roi();
                    }
                    session.annotations_mut().active_track_channel = Some(ch_id);
                    session.annotations_mut().active_track_id = Some(tid);
                    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(ch_id)));
                    session.mark_all_dirty();
                } else if session.annotations().active_roi().is_some() {
                    session.annotations_mut().dismiss_active_roi();
                    session.mark_all_dirty();
                }
            }
        } else {
            let picked_tr = if kind.is_slice() {
                let plane = session.state().slices.to_slice_plane(kind, vp);
                session.annotations().pick_track_2d(&plane, px, py, cur_t)
            } else {
                let view = session.state().camera.to_camera_view(vp);
                session.annotations().pick_track_3d(&view, px, py, cur_t)
            };
            if let Some((ch_id, tid)) = picked_tr {
                session.annotations_mut().active_track_channel = Some(ch_id);
                session.annotations_mut().active_track_id = Some(tid);
                session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(ch_id)));
                session.mark_all_dirty();
            }
        }
    }

    let stroke_plane_id = ui.scope_id().with("seg_stroke_3d_plane");
    if stroke_on_this_panel && secondary_down {
        if let Some(pos) = resp
            .hover_pos()
            .or(resp.interact_pointer_pos())
            .or(latest_pos)
        {
            let clamped_x = pos.x.clamp(rect.left(), rect.right());
            let clamped_y = pos.y.clamp(rect.top(), rect.bottom());
            let px = f64::from(clamped_x - rect.left());
            let py = f64::from(clamped_y - rect.top());
            let drag_world = if kind == PanelKind::Volume3D {
                let anchor: Option<(glam::DVec3, glam::DVec3)> =
                    ui.data_mut(|d| d.get_temp(stroke_plane_id));
                if let Some((plane_pt, plane_n)) = anchor {
                    let view = session.state().camera.to_camera_view(vp);
                    let (ro_rel, rd_f32) = view.pixel_ray_camera_relative(px, py);
                    let ro = view.eye_world + ro_rel.as_dvec3();
                    let rd = rd_f32.as_dvec3().normalize();
                    let denom = rd.dot(plane_n);
                    if denom.abs() > 1e-9 {
                        let t_hit = (plane_pt - ro).dot(plane_n) / denom;
                        (t_hit > 0.0).then_some(ro + rd * t_hit)
                    } else {
                        None
                    }
                } else {
                    let pick = session.pick_panel(kind, px, py, vp);
                    pick.hit.then_some(pick.world_pos)
                }
            } else {
                let pick = session.pick_panel(kind, px, py, vp);
                if pick.hit {
                    session.set_hover_on_panel(Some(kind), Some(pick.clone()));
                    Some(pick.world_pos)
                } else {
                    None
                }
            };
            if let Some(world_pos) = drag_world {
                let v = physical_to_voxel(session.manifest(), world_pos);
                if session
                    .annotations_mut()
                    .move_seg_stroke([v.x, v.y, v.z])
                    .unwrap_or(false)
                {
                    session.mark_all_dirty();
                }
            }
        }
    } else if !ctrl_held
        && !primary_down
        && secondary_pressed
        && can_start_pointer
        && !roi_interact.esc_canceled_secondary
    {
        if let Some(pos) = resp
            .hover_pos()
            .or(resp.interact_pointer_pos())
            .or(latest_pos)
        {
            let px = f64::from(pos.x - rect.left());
            let py = f64::from(pos.y - rect.top());
            let pick = session.pick_panel(kind, px, py, vp);
            if pick.hit {
                if kind == PanelKind::Volume3D {
                    let fwd =
                        (session.state().camera.orientation() * glam::DVec3::NEG_Z).normalize();
                    let plane_n = pick.surface_normal.unwrap_or(-fwd);
                    ui.data_mut(|d| d.insert_temp(stroke_plane_id, (pick.world_pos, plane_n)));
                }
                execute_active_tool_press(session, kind, &pick, [px, py], vp);
                session.set_hover_on_panel(Some(kind), Some(pick));
            }
        }
    } else if let Some((tid, drag_t, _)) = session.annotations().drag_track_override
        && secondary_down
        && resp.dragged_by(egui::PointerButton::Secondary)
        && let ChannelSelection::Tracks(ch_id) = session.state().selection
        && session.state().active_tool == ActiveTool::Track(TrackToolKind::Edit)
        && let Some(pos) = resp.interact_pointer_pos().or(latest_pos)
    {
        let px = f64::from(pos.x - rect.left());
        let py = f64::from(pos.y - rect.top());
        let pick = session.pick_panel(kind, px, py, vp);
        if pick.hit
            && session
                .annotations()
                .track_record(tid)
                .is_some_and(|r| r.channel_id == ch_id && !r.locked)
        {
            session.annotations_mut().drag_track_override = Some((tid, drag_t, pick.world_pos));
            session.mark_all_dirty();
        }
    }

    if resp.drag_stopped_by(egui::PointerButton::Secondary)
        && let Some((tid, drag_t, final_pos)) = session.annotations_mut().drag_track_override.take()
    {
        if let Some(tracks) = session.annotations_mut().tracks_mut() {
            let _ = tracks.set_point(tid, drag_t, [final_pos.x, final_pos.y, final_pos.z]);
        }
        session.mark_all_dirty();
    }

    let logical_vp = [
        rect.width().round().max(1.0) as u32,
        rect.height().round().max(1.0) as u32,
    ];
    if resp.dragged_by(egui::PointerButton::Primary)
        && !ctrl_held
        && !secondary_down
        && !roi_interact.ctrl_press_latched
        && !roi_interact.esc_canceled_primary
        && !stroke_on_this_panel
        && session.annotations().drag_track_override.is_none()
    {
        let d = resp.drag_delta();
        let dx = f64::from(d.x);
        let dy = f64::from(d.y);
        let moved_past_thresh = roi_interact.primary_drag_moved
            || press_origin
                .zip(resp.interact_pointer_pos().or(latest_pos))
                .map_or(dx.hypot(dy) > 3.0, |(orig, cur)| orig.distance(cur) > 3.0);
        if moved_past_thresh {
            roi_interact.primary_drag_moved = true;
            if dx.abs() > 0.0 || dy.abs() > 0.0 {
                if kind == PanelKind::Volume3D {
                    session.dispatch(ViewerCommand::SetInteracting(true));
                    if modifiers.shift {
                        session.dispatch(ViewerCommand::Orbit3D {
                            dx_px: dx,
                            dy_px: dy,
                            viewport: logical_vp,
                        });
                    } else {
                        session.dispatch(ViewerCommand::Pan3D {
                            dx_px: dx,
                            dy_px: dy,
                            viewport: logical_vp,
                        });
                    }
                } else if modifiers.shift {
                    session.dispatch(ViewerCommand::RotateSlice {
                        kind,
                        dx_px: dx,
                        dy_px: dy,
                        viewport: logical_vp,
                    });
                } else {
                    session.dispatch(ViewerCommand::PanSlice {
                        kind,
                        dx_px: dx,
                        dy_px: dy,
                        viewport: logical_vp,
                    });
                }
            }
        }
    } else if resp.drag_stopped_by(egui::PointerButton::Primary) && !secondary_down {
        session.dispatch(ViewerCommand::SetInteracting(false));
    }

    if can_start_pointer {
        let scroll_raw = if modifiers.shift && raw_scroll_y.abs() <= 1e-4 {
            raw_scroll_x
        } else {
            raw_scroll_y
        };
        let scroll_px = if modifiers.shift && wheel_px.abs() <= 1e-4 {
            wheel_x_px
        } else {
            wheel_px
        };
        let zoom_factor = if (pinch_zoom - 1.0).abs() > 1e-4 {
            Some(1.0 / f64::from(pinch_zoom))
        } else if ctrl_held && scroll_px.abs() > 0.1 {
            Some((-f64::from(scroll_px) * 0.0022).exp())
        } else {
            None
        };
        if let Some(factor) = zoom_factor {
            if kind == PanelKind::Volume3D {
                session.dispatch(ViewerCommand::Zoom3D { factor });
            } else {
                let anchor = resp
                    .hover_pos()
                    .map(|p| [f64::from(p.x - rect.left()), f64::from(p.y - rect.top())]);
                session.dispatch(ViewerCommand::ZoomSlice {
                    kind,
                    factor,
                    anchor_px: anchor,
                    viewport: vp,
                });
            }
        } else if kind.is_slice() && !ctrl_held && scroll_raw.abs() > 0.01 {
            let step = if modifiers.shift { 10.0 } else { 1.0 };
            let dir = if scroll_raw > 0.0 { 1.0 } else { -1.0 };
            session.dispatch(ViewerCommand::ScrollSliceDepth {
                kind,
                delta_voxels: dir * step,
            });
        } else if kind == PanelKind::Volume3D && !ctrl_held && scroll_px.abs() > 0.1 {
            let mult = if modifiers.shift { 5.0 } else { 1.0 };
            let delta_steps = (f64::from(scroll_px) / 40.0) * mult;
            session.dispatch(ViewerCommand::ScrollCameraDepth { delta_steps });
        }
    }
}

fn execute_active_tool_press(
    session: &mut ViewerSession,
    kind: PanelKind,
    pick: &m4d_render::PickResult,
    click_px: [f64; 2],
    vp: [u32; 2],
) {
    let t = session.displayed_timepoint();
    let dims = session.manifest().dimensions_xyz;
    let v_ijk = [
        (pick.voxel_pos.x.floor() as i64).clamp(0, i64::from(dims[0].saturating_sub(1))) as u32,
        (pick.voxel_pos.y.floor() as i64).clamp(0, i64::from(dims[1].saturating_sub(1))) as u32,
        (pick.voxel_pos.z.floor() as i64).clamp(0, i64::from(dims[2].saturating_sub(1))) as u32,
    ];
    match session.state().active_tool {
        ActiveTool::Seg(tool)
            if matches!(session.state().selection, ChannelSelection::Segmentation(_)) =>
        {
            let slice_rot = session.state().slices.rotation();
            let sp = session.manifest().effective_spacing_micrometers();
            let world_normal = if kind.is_slice() {
                session.state().slices.axes_for(kind).2
            } else {
                (session.state().camera.orientation() * glam::DVec3::NEG_Z).normalize_or_zero()
            };
            let plane_normal = Some(
                glam::DVec3::new(
                    world_normal.x * sp[0],
                    world_normal.y * sp[1],
                    world_normal.z * sp[2],
                )
                .normalize_or_zero(),
            );
            match tool {
                SegToolKind::PaintBrush | SegToolKind::EraseBrush => {
                    let erase = tool == SegToolKind::EraseBrush;
                    let v = physical_to_voxel(session.manifest(), pick.world_pos);
                    if session
                        .annotations_mut()
                        .begin_seg_stroke(kind, t, [v.x, v.y, v.z], erase, slice_rot, plane_normal)
                        .unwrap_or(false)
                    {
                        session.mark_all_dirty();
                    }
                }
                SegToolKind::PaintFill => {
                    let reader = std::sync::Arc::clone(session.reader());
                    let ch_max = session.state().channels.len().saturating_sub(1);
                    let src_ch = session
                        .annotations()
                        .fill_source_channel
                        .unwrap_or(pick.winning_channel as usize)
                        .min(ch_max);
                    let max_val = f32::from(session.manifest().intensity_type.max_value());
                    let iso_range = session
                        .state()
                        .channels
                        .get(src_ch)
                        .filter(|c| c.mode == m4d_render::RenderMode::Iso)
                        .map(|c| {
                            let lo = c.iso_low.round().clamp(0.0, max_val);
                            let hi = c.iso_high.round().clamp(lo, max_val);
                            [lo, hi]
                        });
                    let displayed_scale = if kind == PanelKind::Volume3D {
                        let lod = session.last_published_volume_lod() as usize;
                        session
                            .manifest()
                            .levels
                            .get(lod)
                            .map(|l| {
                                f64::from(l.scale_xyz[0].max(l.scale_xyz[1]).max(l.scale_xyz[2]))
                            })
                            .unwrap_or(1.0)
                    } else {
                        1.0
                    };
                    let seed_ray_voxel = if kind == PanelKind::Volume3D {
                        let view = session.state().camera.to_camera_view(vp);
                        let (_, rd_f32) = view.pixel_ray_camera_relative(click_px[0], click_px[1]);
                        let rd = rd_f32.as_dvec3();
                        let rv = [rd.x / sp[0], rd.y / sp[1], rd.z / sp[2]];
                        Some(([pick.voxel_pos.x, pick.voxel_pos.y, pick.voxel_pos.z], rv))
                    } else {
                        None
                    };
                    if session.annotations_mut().start_fill_at(
                        reader,
                        &FillSeedRequest {
                            source_channel: src_ch as u32,
                            t,
                            voxel: v_ijk,
                            iso_range,
                            seed_ray_voxel,
                            displayed_scale,
                        },
                    ) {
                        session.mark_all_dirty();
                    }
                }
                SegToolKind::EraseFill => {
                    if session
                        .annotations_mut()
                        .erase_component_at(t, v_ijk)
                        .unwrap_or(0)
                        > 0
                    {
                        session.mark_all_dirty();
                    }
                }
                SegToolKind::ExpandShrink => {
                    if !session.annotations().is_seg_job_running()
                        && session.annotations().expand_shrink_voxels != 0
                    {
                        let picked = session
                            .annotations_mut()
                            .pick_label_at(t, v_ijk)
                            .unwrap_or(0);
                        if picked != 0
                            && session
                                .annotations_mut()
                                .start_expand_shrink(t)
                                .unwrap_or(false)
                        {
                            session.mark_all_dirty();
                        }
                    }
                }
                SegToolKind::PickLabel => {
                    let _ = session.annotations_mut().pick_label_at(t, v_ijk);
                }
            }
        }
        ActiveTool::Track(tool)
            if matches!(session.state().selection, ChannelSelection::Tracks(_)) =>
        {
            let ChannelSelection::Tracks(ch_id) = session.state().selection else {
                return;
            };
            let p = [pick.world_pos.x, pick.world_pos.y, pick.world_pos.z];
            let valid_tid = session.annotations().active_track_id.filter(|&tid| {
                session
                    .annotations()
                    .track_record(tid)
                    .is_some_and(|r| r.channel_id == ch_id)
            });
            match tool {
                TrackToolKind::Place => {
                    let tid = if let Some(tid) = valid_tid {
                        Some(tid)
                    } else if let Some(tracks) = session.annotations_mut().tracks_mut() {
                        tracks.create_track(ch_id, None, None).ok().map(|r| r.id)
                    } else {
                        None
                    };
                    if let Some(tid) = tid {
                        session.annotations_mut().active_track_channel = Some(ch_id);
                        session.annotations_mut().active_track_id = Some(tid);
                        if let Some(tracks) = session.annotations_mut().tracks_mut() {
                            let _ = tracks.set_point(tid, t, p);
                        }
                        session.mark_all_dirty();
                    }
                }
                TrackToolKind::Edit => {
                    let picked_tr = if kind.is_slice() {
                        let plane = session.state().slices.to_slice_plane(kind, vp);
                        session
                            .annotations()
                            .pick_track_2d(&plane, click_px[0], click_px[1], t)
                    } else {
                        let view = session.state().camera.to_camera_view(vp);
                        session
                            .annotations()
                            .pick_track_3d(&view, click_px[0], click_px[1], t)
                    };
                    let target = if let Some((picked_ch, picked_tid)) = picked_tr {
                        if session
                            .annotations()
                            .track_record(picked_tid)
                            .is_some_and(|r| !r.locked)
                        {
                            if picked_ch != ch_id {
                                session.dispatch(ViewerCommand::SetSelection(
                                    ChannelSelection::Tracks(picked_ch),
                                ));
                            }
                            session.annotations_mut().active_track_channel = Some(picked_ch);
                            session.annotations_mut().active_track_id = Some(picked_tid);
                            Some(picked_tid)
                        } else {
                            None
                        }
                    } else {
                        valid_tid.filter(|&tid| {
                            session
                                .annotations()
                                .track_record(tid)
                                .is_some_and(|r| !r.locked)
                        })
                    };
                    if let Some(tid) = target {
                        session.annotations_mut().drag_track_override =
                            Some((tid, t, pick.world_pos));
                        session.mark_all_dirty();
                    }
                }
                TrackToolKind::Erase => {
                    if let Some(tid) = valid_tid
                        && let Some(tracks) = session.annotations_mut().tracks_mut()
                    {
                        let _ = tracks.delete_point(tid, t);
                        session.mark_all_dirty();
                    }
                }
            }
        }
        _ => {}
    }
}
