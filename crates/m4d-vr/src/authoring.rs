use crate::input::active_annotation_color_srgb;
use crate::lan::protocol::{BTN_GRIP, BTN_TRIGGER, ControllerSample};
use crate::rig::{DatasetRig, grip_contact_point};
use glam::DVec3;
use m4d_render::{HoverAid, RenderMode};
use m4d_viewer::{ChannelSelection, FillSeedRequest, SegTool, TrackTool, ViewerSession};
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
    seg_stroke_active: bool,
    seg_stroke_timepoint: Option<u32>,
    seg_cancel_latched: bool,
    active_track_drag: Option<(u32, u32)>,
    track_cancel_latched: bool,
    active_placement_seq: u32,
}

impl VrAuthoringState {
    pub fn is_editing(&self) -> bool {
        self.seg_stroke_active || self.active_track_drag.is_some()
    }

    pub fn reset_input_state(&mut self) {
        self.prev_right_trigger = false;
        self.seg_cancel_latched = false;
        self.track_cancel_latched = false;
    }

    pub fn cancel_active(&mut self, session: &mut ViewerSession) -> bool {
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
        if changed {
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
        self.prev_right_trigger = right_trigger;

        if !right_trigger {
            self.seg_cancel_latched = false;
            self.track_cancel_latched = false;
        }

        let current_t = session.state().timepoint;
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
        let voxel_u32 = voxel_f64_to_u32(session.manifest().dimensions_xyz, voxel_f64);

        let mut mutated = false;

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

        let synchronized = is_shown_frame_synchronized(
            input.shown_timepoint,
            input.shown_placement_seq,
            current_t,
            cur_placement,
        );

        let hover = if input.allow_authoring && inside {
            build_authoring_hover(session, input.rig, tip_ds, synchronized)
        } else {
            None
        };

        if input.allow_authoring
            && inside
            && synchronized
            && trigger_rising
            && !self.seg_stroke_active
            && self.active_track_drag.is_none()
            && !self.seg_cancel_latched
            && !self.track_cancel_latched
        {
            match session.state().selection {
                ChannelSelection::Segmentation(_) => {
                    if self.handle_seg_trigger(session, current_t, voxel_f64, voxel_u32, input) {
                        mutated = true;
                    }
                }
                ChannelSelection::Tracks(ch_id) => {
                    if self.handle_track_trigger(session, ch_id, current_t, tip_ds, input.rig) {
                        mutated = true;
                    }
                }
                ChannelSelection::Intensity(_) => {}
            }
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
        t: u32,
        voxel_f64: [f64; 3],
        voxel_u32: [u32; 3],
        input: &VrAuthoringStepInput<'_>,
    ) -> bool {
        let tool = session.annotations().seg_tool;
        match tool {
            SegTool::PaintBrush | SegTool::EraseBrush => {
                let erase = tool == SegTool::EraseBrush;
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
            SegTool::PaintFill => {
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
            SegTool::EraseFill => {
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
            SegTool::PickLabel => {
                let picked = session
                    .annotations_mut()
                    .pick_label_at(t, voxel_u32)
                    .unwrap_or(0);
                picked != 0
            }
            SegTool::Hand | SegTool::ExpandShrink => false,
        }
    }

    fn handle_track_trigger(
        &mut self,
        session: &mut ViewerSession,
        ch_id: u32,
        t: u32,
        tip_ds: DVec3,
        rig: &DatasetRig,
    ) -> bool {
        let tool = session.annotations().track_tool;
        match tool {
            TrackTool::Place => {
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
            TrackTool::Edit => {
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
            TrackTool::Erase => {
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
            TrackTool::Hand => false,
        }
    }
}

fn world_to_voxel_f64(manifest: &m4d_format::Manifest, world_um: DVec3) -> [f64; 3] {
    let sp = manifest.effective_spacing_micrometers();
    [
        world_um.x / sp[0].max(1e-9),
        world_um.y / sp[1].max(1e-9),
        world_um.z / sp[2].max(1e-9),
    ]
}

fn voxel_f64_to_u32(dims: [u32; 3], voxel: [f64; 3]) -> [u32; 3] {
    let clamp_axis = |v: f64, dim: u32| -> u32 {
        let hi = dim.saturating_sub(1) as f64;
        v.floor().clamp(0.0, hi) as u32
    };
    [
        clamp_axis(voxel[0], dims[0]),
        clamp_axis(voxel[1], dims[1]),
        clamp_axis(voxel[2], dims[2]),
    ]
}

fn resolve_fill_source_channel(session: &ViewerSession) -> u32 {
    if let Some(ch) = session.annotations().fill_source_channel
        && ch < session.state().channels.len()
    {
        return ch as u32;
    }
    session
        .state()
        .channels
        .iter()
        .position(|c| c.visible)
        .unwrap_or(0) as u32
}

fn find_nearest_editable_track(
    session: &ViewerSession,
    ch_id: u32,
    t: u32,
    tip_ds: DVec3,
    rig: &DatasetRig,
) -> Option<u32> {
    let ann = session.annotations();
    let tracks = ann.tracks()?;
    let ch = tracks
        .list_channels()
        .ok()?
        .into_iter()
        .find(|c| c.id == ch_id)?;
    let threshold = (f64::from(ch.point_radius.max(0.5)) * 2.5).max(0.04 * rig.um_per_meter());
    let track_list = tracks.list_tracks(ch_id).ok()?;
    let points = tracks.points_for_channel(ch_id).ok()?;

    let mut best: Option<(u32, f64)> = None;
    for p in points {
        if p.t != t {
            continue;
        }
        let Some(tr) = track_list.iter().find(|tr| tr.id == p.track_id) else {
            continue;
        };
        if !tr.visible || tr.locked {
            continue;
        }
        let d = DVec3::new(p.x, p.y, p.z).distance(tip_ds);
        if d <= threshold && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((p.track_id, d));
        }
    }
    best.map(|(tid, _)| tid)
}

fn build_authoring_hover(
    session: &ViewerSession,
    rig: &DatasetRig,
    tip_ds: DVec3,
    synchronized: bool,
) -> Option<HoverAid> {
    let ann = session.annotations();
    let sp = session.manifest().effective_spacing_micrometers();
    let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-6);
    let dim_scale = if synchronized { 1.0 } else { 0.4 };

    match session.state().selection {
        ChannelSelection::Segmentation(_) => {
            let (radius_world, base_col) = match ann.seg_tool {
                SegTool::PaintBrush => {
                    let r = if ann.brush_physical {
                        ann.brush_radius
                    } else {
                        ann.brush_radius * min_sp
                    };
                    let col = active_annotation_color_srgb(session).unwrap_or([0.2, 0.95, 0.45]);
                    (r.max(min_sp * 0.5), col)
                }
                SegTool::EraseBrush => {
                    let r = if ann.brush_physical {
                        ann.brush_radius
                    } else {
                        ann.brush_radius * min_sp
                    };
                    (r.max(min_sp * 0.5), [1.0, 0.35, 0.30])
                }
                SegTool::PaintFill => {
                    let r = (2.0 * min_sp).max(0.008 * rig.um_per_meter());
                    let col = active_annotation_color_srgb(session).unwrap_or([0.2, 0.95, 0.45]);
                    (r, col)
                }
                SegTool::EraseFill => {
                    let r = (2.0 * min_sp).max(0.008 * rig.um_per_meter());
                    (r, [1.0, 0.35, 0.30])
                }
                SegTool::PickLabel => {
                    let r = (1.5 * min_sp).max(0.007 * rig.um_per_meter());
                    (r, [0.35, 0.85, 1.0])
                }
                SegTool::Hand | SegTool::ExpandShrink => return None,
            };
            Some(HoverAid {
                world_pos: tip_ds,
                radius_world,
                color_srgb: [
                    base_col[0] * dim_scale,
                    base_col[1] * dim_scale,
                    base_col[2] * dim_scale,
                ],
                tangent_normal: None,
            })
        }
        ChannelSelection::Tracks(ch_id) => {
            let base_col = match ann.track_tool {
                TrackTool::Place | TrackTool::Edit => {
                    active_annotation_color_srgb(session).unwrap_or([1.0, 0.85, 0.25])
                }
                TrackTool::Erase => [1.0, 0.35, 0.30],
                TrackTool::Hand => return None,
            };
            let point_radius = ann
                .tracks()
                .and_then(|t| t.list_channels().ok())
                .and_then(|list| list.into_iter().find(|c| c.id == ch_id))
                .map(|c| f64::from(c.point_radius.max(0.5)))
                .unwrap_or(1.5);
            Some(HoverAid {
                world_pos: tip_ds,
                radius_world: point_radius,
                color_srgb: [
                    base_col[0] * dim_scale,
                    base_col[1] * dim_scale,
                    base_col[2] * dim_scale,
                ],
                tangent_normal: None,
            })
        }
        ChannelSelection::Intensity(_) => None,
    }
}
