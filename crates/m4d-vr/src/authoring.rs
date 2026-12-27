use crate::authoring_hover::{
    build_authoring_hover, find_nearest_editable_track, resolve_fill_source_channel,
    voxel_f64_to_u32, world_to_voxel_f64,
};
use crate::authoring_roi::{
    VrRoiDragState, VrRoiDrawState, VrRoiHandle, hit_test_vr_roi_handle, pick_saved_roi_3d,
    roi_tool_to_draw_kind,
};
use crate::authoring_roi_drag::{
    VrPendingRoiP0, VrSliceSig, project_point_onto_basis, snap_tip_to_vr_slice,
    step_active_roi_drag, step_active_roi_draw,
};
use crate::lan::protocol::{BTN_GRIP, BTN_TRIGGER, ControllerSample};
use crate::rig::{DatasetRig, grip_contact_point};
use crate::slice::VrSliceMode;
use glam::DVec3;
use m4d_annotations::ActiveRoi;
use m4d_render::{HoverAid, RenderMode, SlicePlane};
use m4d_viewer::{
    ActiveTool, FillSeedRequest, RoiPlaneBasis, SegToolKind, TrackToolKind, ViewerSession,
    build_roi_shape_from_points,
};
use std::sync::Arc;

pub fn is_shown_frame_synchronized(
    shown_timepoint: Option<u32>,
    shown_placement_seq: u32,
    current_timepoint: u32,
    current_placement_seq: u32,
) -> bool {
    shown_timepoint == Some(current_timepoint) && shown_placement_seq == current_placement_seq
}

pub struct VrAuthoringStepInput<'a> {
    pub rig: &'a DatasetRig,
    pub hands: &'a [ControllerSample; 2],
    pub allow_authoring: bool,
    pub shown_timepoint: Option<u32>,
    pub shown_placement_seq: u32,
    pub volume_lod: u32,
    pub rig_cancel_latched: bool,
    pub head_fwd_ds: DVec3,
    pub vr_slice: Option<(VrSliceMode, SlicePlane)>,
}

#[derive(Debug, Clone, Default)]
pub struct VrAuthoringOutcome {
    pub hover: Option<HoverAid>,
    pub mutated: bool,
    pub is_active_stroke: bool,
}

#[derive(Debug, Default)]
pub struct VrAuthoringState {
    prev_right_trigger: bool,
    press_armed: bool,
    right_trigger_tainted: bool,
    left_grip_consumed: bool,
    last_tool_epoch: u64,
    last_timepoint: Option<u32>,
    last_vr_slice_sig: Option<VrSliceSig>,
    seg_stroke_active: bool,
    seg_stroke_timepoint: Option<u32>,
    seg_cancel_latched: bool,
    active_track_drag: Option<(u32, u32)>,
    track_cancel_latched: bool,
    active_roi_drag: Option<VrRoiDragState>,
    active_roi_draw: Option<VrRoiDrawState>,
    pending_p0: Option<VrPendingRoiP0>,
    hovered_roi_ring: Option<usize>,
    active_placement_seq: u32,
}

impl VrAuthoringState {
    pub fn is_editing(&self) -> bool {
        self.seg_stroke_active
            || self.active_track_drag.is_some()
            || self.active_roi_drag.is_some()
            || self.active_roi_draw.is_some()
    }

    pub fn is_drawing_roi(&self) -> bool {
        self.active_roi_draw.is_some()
    }

    pub fn active_drag_ring(&self) -> Option<usize> {
        match self.active_roi_drag.as_ref().map(|d| d.handle) {
            Some(VrRoiHandle::Rotate { axis }) => Some(axis),
            _ => None,
        }
    }

    pub fn hovered_roi_ring(&self) -> Option<usize> {
        self.hovered_roi_ring
    }

    pub fn pending_p0(&self) -> Option<DVec3> {
        self.pending_p0.as_ref().map(|p| p.p0)
    }

    pub fn reset_input_state(&mut self) {
        self.prev_right_trigger = false;
        self.press_armed = false;
        self.right_trigger_tainted = false;
        self.left_grip_consumed = false;
        self.seg_cancel_latched = false;
        self.track_cancel_latched = false;
        self.hovered_roi_ring = None;
    }

    pub fn cancel_active_preserving_pin(&mut self, session: &mut ViewerSession) -> bool {
        let mut changed = false;
        if self.seg_stroke_active {
            let _ = session.annotations_mut().finish_seg_stroke(true);
            self.seg_stroke_active = false;
            self.seg_stroke_timepoint = None;
            changed = true;
        }
        if self.active_track_drag.take().is_some() {
            session.annotations_mut().drag_track_override = None;
            changed = true;
        }
        if let Some(drag) = self.active_roi_drag.take() {
            if let Some(store) = session.annotations_mut().rois_mut() {
                store.set_active_roi_live(Some(drag.start_roi));
            }
            changed = true;
        }
        if let Some(draw) = self.active_roi_draw.take() {
            if let Some(store) = session.annotations_mut().rois_mut() {
                store.set_active_roi_live(draw.prev_active);
            }
            changed = true;
        }
        self.press_armed = false;
        self.hovered_roi_ring = None;
        if self.prev_right_trigger {
            self.right_trigger_tainted = true;
        }
        if changed {
            session.mark_all_dirty();
        }
        changed
    }

    pub fn cancel_all(&mut self, session: &mut ViewerSession) -> bool {
        let mut changed = self.cancel_active_preserving_pin(session);
        if self.pending_p0.take().is_some() {
            changed = true;
            session.mark_all_dirty();
        }
        changed
    }

    pub fn step(
        &mut self,
        session: &mut ViewerSession,
        input: &VrAuthoringStepInput<'_>,
    ) -> VrAuthoringOutcome {
        let left = &input.hands[0];
        let right = &input.hands[1];
        let right_trigger = right.connected && right.button(BTN_TRIGGER);
        let left_grip = left.connected && left.button(BTN_GRIP);
        let trigger_rising = right_trigger && !self.prev_right_trigger;
        let trigger_falling = !right_trigger && self.prev_right_trigger;
        self.prev_right_trigger = right_trigger;

        if left_grip && input.rig_cancel_latched {
            self.left_grip_consumed = true;
        } else if !left_grip {
            self.left_grip_consumed = false;
        }

        let current_t = session.state().timepoint;
        let cur_epoch = session.state().tool_epoch;
        let dims = session.manifest().dimensions_xyz;
        let sp = session.manifest().effective_spacing_micrometers();
        let mut mutated = false;
        if cur_epoch != self.last_tool_epoch || self.last_timepoint.is_some_and(|t| t != current_t)
        {
            mutated |= self.cancel_all(session);
            self.last_tool_epoch = cur_epoch;
            self.last_timepoint = Some(current_t);
        } else if self.last_timepoint.is_none() {
            self.last_timepoint = Some(current_t);
        }

        let cur_slice_sig = VrSliceSig::from_input(input.vr_slice);
        let slice_changed = match (self.last_vr_slice_sig, cur_slice_sig) {
            (Some(a), Some(b)) => a.differs_from(b, sp),
            (None, None) => false,
            _ => true,
        };
        if slice_changed {
            if matches!(
                self.pending_p0.as_ref().map(|p| p.plane_basis),
                Some(RoiPlaneBasis::SlicePlane { .. })
            ) {
                self.pending_p0 = None;
                session.mark_all_dirty();
                mutated = true;
            }
            self.last_vr_slice_sig = cur_slice_sig;
        }

        if left_grip && !self.left_grip_consumed && !input.rig_cancel_latched {
            mutated |= self.cancel_all(session);
            self.seg_cancel_latched = right_trigger;
            self.track_cancel_latched = right_trigger;
        }

        let cur_placement = input.rig.placement_seq();
        let tip_room = grip_contact_point(right);
        let tip_finite = tip_room.is_finite();
        let tip_ds = if tip_finite {
            input.rig.room_to_dataset(tip_room)
        } else {
            DVec3::ZERO
        };
        let tip_valid = tip_finite && tip_ds.is_finite();
        let inside =
            right.connected && tip_valid && input.rig.distance_to_dataset_m(tip_room) <= 1e-4;
        let voxel_f64 = world_to_voxel_f64(session.manifest(), tip_ds);
        let voxel_u32 = voxel_f64_to_u32(dims, voxel_f64);
        let synchronized = is_shown_frame_synchronized(
            input.shown_timepoint,
            input.shown_placement_seq,
            current_t,
            cur_placement,
        );

        let active_tool = session.state().active_tool;
        let slice_snap =
            if matches!(active_tool, ActiveTool::Roi(_)) && right.connected && tip_valid {
                snap_tip_to_vr_slice(tip_ds, input.rig, input.vr_slice)
            } else {
                None
            };
        let is_slice_only_roi = matches!(active_tool, ActiveTool::Roi(_))
            && matches!(input.vr_slice, Some((VrSliceMode::SliceOnly, _)));
        let snapped_inside_proj = slice_snap.as_ref().filter(|s| s.inside).map(|s| s.point_ds);
        let draw_tip_ds = slice_snap.as_ref().map_or(tip_ds, |s| s.point_ds);
        let draw_basis = slice_snap
            .as_ref()
            .map_or(RoiPlaneBasis::Free3D, |s| s.basis);
        let inside_for_draw = if is_slice_only_roi {
            right.connected && tip_valid && slice_snap.as_ref().is_some_and(|s| s.inside)
        } else {
            inside
        };

        if trigger_rising
            && input.allow_authoring
            && synchronized
            && matches!(active_tool, ActiveTool::Hand | ActiveTool::Roi(_))
        {
            self.press_armed = true;
            self.right_trigger_tainted = false;
        }
        if right_trigger
            && (input.rig.is_grabbing()
                || left_grip
                || !input.allow_authoring
                || self.active_roi_drag.is_some()
                || self.active_roi_draw.is_some())
        {
            self.right_trigger_tainted = true;
        }

        if self.seg_stroke_active {
            let invalid_context = left_grip
                || !input.allow_authoring
                || !right.connected
                || !tip_valid
                || self.seg_stroke_timepoint != Some(current_t)
                || self.active_placement_seq != cur_placement;
            if invalid_context {
                let _ = session.annotations_mut().finish_seg_stroke(true);
                self.seg_stroke_active = false;
                self.seg_stroke_timepoint = None;
                self.seg_cancel_latched = right_trigger;
                session.mark_all_dirty();
                mutated = true;
            } else if !right_trigger {
                match session.annotations_mut().finish_seg_stroke(false) {
                    Ok(true) | Err(_) => {
                        session.mark_all_dirty();
                        mutated = true;
                    }
                    Ok(false) => {}
                }
                self.seg_stroke_active = false;
                self.seg_stroke_timepoint = None;
            } else if session
                .annotations_mut()
                .move_seg_stroke(voxel_f64)
                .unwrap_or(false)
            {
                session.mark_all_dirty();
                mutated = true;
            }
        }

        if let Some((tid, drag_t)) = self.active_track_drag {
            let invalid_context = left_grip
                || !input.allow_authoring
                || !right.connected
                || !tip_valid
                || drag_t != current_t
                || self.active_placement_seq != cur_placement;
            if invalid_context {
                session.annotations_mut().drag_track_override = None;
                self.active_track_drag = None;
                self.track_cancel_latched = right_trigger;
                session.mark_all_dirty();
                mutated = true;
            } else if !right_trigger {
                session.annotations_mut().drag_track_override = None;
                if let Some(tracks) = session.annotations_mut().tracks_mut()
                    && tracks
                        .set_point(tid, drag_t, [tip_ds.x, tip_ds.y, tip_ds.z])
                        .is_ok()
                {
                    session.mark_all_dirty();
                    mutated = true;
                }
                self.active_track_drag = None;
            } else {
                session.annotations_mut().drag_track_override = Some((tid, drag_t, tip_ds));
            }
        }

        if let Some(drag) = self.active_roi_drag.take() {
            let invalid = left_grip
                || !input.allow_authoring
                || !right.connected
                || !tip_valid
                || self.active_placement_seq != cur_placement;
            self.active_roi_drag = step_active_roi_drag(
                drag,
                invalid,
                right_trigger,
                tip_ds,
                input.rig,
                dims,
                sp,
                session,
            );
            mutated = true;
        }

        if let Some(draw) = self.active_roi_draw.take() {
            let invalid = left_grip
                || !input.allow_authoring
                || !right.connected
                || !tip_valid
                || self.active_placement_seq != cur_placement;
            let (next_draw, draw_mut) = step_active_roi_draw(
                draw,
                invalid,
                right_trigger,
                tip_ds,
                input.rig,
                dims,
                sp,
                session,
                &mut self.pending_p0,
            );
            self.active_roi_draw = next_draw;
            mutated |= draw_mut;
        }

        let pending_roi_click2 =
            self.pending_p0.is_some() && matches!(active_tool, ActiveTool::Roi(_));
        let roi_handle_hover = if input.allow_authoring
            && right.connected
            && tip_valid
            && !pending_roi_click2
            && matches!(active_tool, ActiveTool::Hand | ActiveTool::Roi(_))
        {
            hit_test_vr_roi_handle(
                session,
                input.rig,
                tip_ds,
                input.head_fwd_ds,
                self.active_roi_draw.is_none(),
            )
        } else {
            None
        };
        self.hovered_roi_ring = match roi_handle_hover {
            Some((VrRoiHandle::Rotate { axis }, _)) => Some(axis),
            _ => None,
        };

        let hover_visible = if is_slice_only_roi {
            roi_handle_hover.is_some() || snapped_inside_proj.is_some()
        } else {
            inside || roi_handle_hover.is_some()
        };
        let hover_tip = if roi_handle_hover.is_some() {
            tip_ds
        } else {
            snapped_inside_proj.unwrap_or(tip_ds)
        };
        let hover = if input.allow_authoring && hover_visible {
            build_authoring_hover(
                session,
                input.rig,
                hover_tip,
                synchronized,
                roi_handle_hover.is_some(),
            )
        } else {
            None
        };

        if input.allow_authoring
            && synchronized
            && trigger_rising
            && !left_grip
            && !self.is_editing()
            && !self.seg_cancel_latched
            && !self.track_cancel_latched
        {
            if let Some((handle, pos)) = roi_handle_hover
                && let Some(start_roi) = session.annotations().active_roi().cloned()
            {
                let (radial_dir, start_thickness) = match start_roi.shape {
                    m4d_annotations::RoiShape::Line {
                        p0,
                        p1,
                        thickness_voxels,
                    } => (
                        m4d_viewer::line_radial_dir_3d(
                            DVec3::from_array(p0),
                            DVec3::from_array(p1),
                            input.head_fwd_ds,
                        ),
                        thickness_voxels,
                    ),
                    _ => (DVec3::X, 1),
                };
                let rot_axis = match handle {
                    VrRoiHandle::Rotate { axis } => start_roi.shape.local_axes()[axis],
                    _ => DVec3::Z,
                };
                self.active_roi_drag = Some(VrRoiDragState {
                    handle,
                    start_roi,
                    start_tip_ds: pos,
                    start_world: pos,
                    rot_axis,
                    last_delta_rad: 0.0,
                    radial_dir,
                    start_thickness,
                });
                self.active_placement_seq = cur_placement;
                self.right_trigger_tainted = true;
            } else if inside_for_draw {
                match active_tool {
                    ActiveTool::Seg(seg_tool) => {
                        if self.handle_seg_trigger(
                            session, seg_tool, current_t, voxel_f64, voxel_u32, input,
                        ) {
                            mutated = true;
                        }
                    }
                    ActiveTool::Track(tr_tool) => {
                        if let Some(ch_id) = session.annotations().active_track_channel
                            && self.handle_track_trigger(
                                session, tr_tool, ch_id, current_t, tip_ds, input.rig,
                            )
                        {
                            mutated = true;
                        }
                    }
                    ActiveTool::Roi(roi_tool) => {
                        let kind = roi_tool_to_draw_kind(roi_tool);
                        if self.pending_p0.is_none() {
                            let prev_active = session.annotations().active_roi().cloned();
                            self.active_roi_draw = Some(VrRoiDrawState {
                                kind,
                                start_tip_ds: tip_ds,
                                p0: draw_tip_ds,
                                plane_basis: draw_basis,
                                prev_active,
                            });
                            self.active_placement_seq = cur_placement;
                            self.right_trigger_tainted = true;
                        }
                    }
                    ActiveTool::Hand | ActiveTool::FocusBox => {}
                }
            }
        }

        if trigger_falling
            && self.press_armed
            && !self.right_trigger_tainted
            && input.allow_authoring
            && synchronized
            && !left_grip
            && right.connected
            && tip_valid
        {
            if let Some(pending) = self.pending_p0.take()
                && let ActiveTool::Roi(roi_tool) = active_tool
            {
                let kind = roi_tool_to_draw_kind(roi_tool);
                let p1 = project_point_onto_basis(tip_ds, pending.plane_basis);
                if let Some(shape) =
                    build_roi_shape_from_points(kind, pending.p0, p1, pending.plane_basis, dims, sp)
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
                    mutated = true;
                }
            } else if matches!(active_tool, ActiveTool::Hand | ActiveTool::Roi(_)) {
                if let Some(rid) = pick_saved_roi_3d(session, input.rig, tip_ds) {
                    session.select_saved_roi(rid, false);
                    mutated = true;
                } else if session.annotations().active_roi().is_some() {
                    session.annotations_mut().dismiss_active_roi();
                    session.mark_all_dirty();
                    mutated = true;
                }
            }
        }

        if !right_trigger {
            self.seg_cancel_latched = false;
            self.track_cancel_latched = false;
            self.press_armed = false;
            self.right_trigger_tainted = false;
        }

        VrAuthoringOutcome {
            hover,
            mutated,
            is_active_stroke: self.is_editing(),
        }
    }

    fn handle_seg_trigger(
        &mut self,
        session: &mut ViewerSession,
        tool: SegToolKind,
        t: u32,
        voxel_f64: [f64; 3],
        voxel_u32: [u32; 3],
        input: &VrAuthoringStepInput<'_>,
    ) -> bool {
        match tool {
            SegToolKind::PaintBrush | SegToolKind::EraseBrush => {
                let erase = tool == SegToolKind::EraseBrush;
                if session
                    .annotations_mut()
                    .begin_seg_stroke_3d_sphere(t, voxel_f64, erase)
                    .is_ok()
                    && session.annotations().active_seg_stroke_panel().is_some()
                {
                    self.seg_stroke_active = true;
                    self.seg_stroke_timepoint = Some(t);
                    self.active_placement_seq = input.rig.placement_seq();
                    session.mark_all_dirty();
                    return true;
                }
                false
            }
            SegToolKind::PaintFill => {
                let source_channel = resolve_fill_source_channel(session);
                let iso_range = session
                    .state()
                    .channels
                    .get(source_channel as usize)
                    .filter(|c| c.mode == RenderMode::Iso)
                    .map(|c| [c.iso_low, c.iso_high]);
                let displayed_scale = f64::from(1u32 << input.volume_lod.min(16));
                let reader = Arc::clone(session.reader());
                let req = FillSeedRequest {
                    source_channel,
                    t,
                    voxel: voxel_u32,
                    iso_range,
                    seed_ray_voxel: None,
                    displayed_scale,
                };
                session.annotations_mut().start_fill_at(reader, &req)
            }
            SegToolKind::EraseFill => {
                let erased = session
                    .annotations_mut()
                    .erase_component_at(t, voxel_u32)
                    .unwrap_or(0);
                if erased > 0 {
                    session.mark_all_dirty();
                    true
                } else {
                    false
                }
            }
            SegToolKind::PickLabel => {
                let picked = session
                    .annotations_mut()
                    .pick_label_at(t, voxel_u32)
                    .unwrap_or(0);
                picked != 0
            }
            SegToolKind::ExpandShrink => false,
        }
    }

    fn handle_track_trigger(
        &mut self,
        session: &mut ViewerSession,
        tool: TrackToolKind,
        ch_id: u32,
        t: u32,
        tip_ds: DVec3,
        rig: &DatasetRig,
    ) -> bool {
        match tool {
            TrackToolKind::Place => {
                let ann = session.annotations_mut();
                let current_active = ann.active_track_id;
                let Some(tracks) = ann.tracks_mut() else {
                    return false;
                };
                let existing = current_active
                    .and_then(|tid| tracks.get_track(tid).ok().flatten())
                    .filter(|tr| tr.channel_id == ch_id && !tr.locked)
                    .map(|tr| tr.id);
                let (track_id, created) = match existing {
                    Some(tid) => (tid, false),
                    None => match tracks.create_track(ch_id, None, None) {
                        Ok(tr) => (tr.id, true),
                        Err(_) => return false,
                    },
                };
                let ok = tracks
                    .set_point(track_id, t, [tip_ds.x, tip_ds.y, tip_ds.z])
                    .is_ok();
                if created {
                    ann.active_track_id = Some(track_id);
                }
                if ok {
                    session.mark_all_dirty();
                    true
                } else {
                    false
                }
            }
            TrackToolKind::Edit => {
                let Some(tid) = find_nearest_editable_track(session, ch_id, t, tip_ds, rig) else {
                    return false;
                };
                let ann = session.annotations_mut();
                ann.active_track_id = Some(tid);
                ann.drag_track_override = Some((tid, t, tip_ds));
                self.active_track_drag = Some((tid, t));
                self.active_placement_seq = rig.placement_seq();
                session.mark_all_dirty();
                true
            }
            TrackToolKind::Erase => {
                let Some(tid) = find_nearest_editable_track(session, ch_id, t, tip_ds, rig) else {
                    return false;
                };
                let ok = session
                    .annotations_mut()
                    .tracks_mut()
                    .is_some_and(|tracks| tracks.delete_point(tid, t).is_ok());
                if ok {
                    session.mark_all_dirty();
                }
                ok
            }
        }
    }
}
