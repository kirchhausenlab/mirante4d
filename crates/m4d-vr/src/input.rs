use crate::backend::VrPoseSnapshot;
use crate::lan::protocol::{
    BTN_PRIMARY, BTN_SECONDARY, ControllerSample, IndicatorSphere, SceneOverlayPacket,
};
use crate::menu::{LaserHit, MenuQuadPose, VR_MENU_SIZE_M};
use crate::rig::{DatasetRig, grip_contact_point, hand_rotation};
use crate::slice::{VrSliceMode, VrSliceRig};
use glam::{DVec3, Vec3};
use m4d_viewer::{
    ActiveTool, ChannelSelection, DEFAULT_ACTIVE_ROI_COLOR, ViewerCommand, ViewerSession,
};
use std::time::{Duration, Instant};

const STICK_STEP_DEADZONE: f32 = 0.55;
const STICK_RELEASE_DEADZONE: f32 = 0.35;
const STICK_ANALOG_DEADZONE: f32 = 0.20;
const SCRUB_REPEAT_INTERVAL: Duration = Duration::from_millis(180);
const LABEL_REPEAT_INTERVAL: Duration = Duration::from_millis(250);
const SLICE_NUDGE_SPEED_MPS: f64 = 0.25;
const LABEL_SPHERE_OFFSET_M: f64 = 0.022;

pub struct InputStepArgs<'a> {
    pub session: &'a mut ViewerSession,
    pub slice: &'a mut VrSliceRig,
    pub right_hand: &'a ControllerSample,
    pub allow_shortcuts: bool,
    pub now: Instant,
}

#[derive(Debug, Default)]
pub struct VrInputRouter {
    prev_primary: bool,
    prev_secondary: bool,
    last_scrub_at: Option<Instant>,
    last_label_step_at: Option<Instant>,
    last_tick_at: Option<Instant>,
    last_undo_or_redo: bool,
}

impl VrInputRouter {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn did_undo_or_redo(&self) -> bool {
        self.last_undo_or_redo
    }

    pub fn step(&mut self, args: &mut InputStepArgs<'_>) -> bool {
        self.last_undo_or_redo = false;
        let dt = self
            .last_tick_at
            .map(|prev| {
                args.now
                    .saturating_duration_since(prev)
                    .as_secs_f64()
                    .clamp(0.0, 0.1)
            })
            .unwrap_or(1.0 / 72.0);
        self.last_tick_at = Some(args.now);

        let hand = args.right_hand;
        let primary = hand.connected && hand.button(BTN_PRIMARY);
        let secondary = hand.connected && hand.button(BTN_SECONDARY);
        let primary_rising = primary && !self.prev_primary;
        let secondary_rising = secondary && !self.prev_secondary;
        self.prev_primary = primary;
        self.prev_secondary = secondary;

        if !args.allow_shortcuts || !hand.connected {
            self.last_scrub_at = None;
            self.last_label_step_at = None;
            return false;
        }

        let mut changed = false;

        let stick_x = hand.thumbstick[0];
        if stick_x.is_finite()
            && stick_x.abs() > STICK_STEP_DEADZONE
            && args.session.state().timepoint_count > 1
        {
            let ready = self
                .last_scrub_at
                .is_none_or(|t| args.now.saturating_duration_since(t) >= SCRUB_REPEAT_INTERVAL);
            if ready {
                if args.session.playback().is_playing() {
                    args.session.playback_mut().pause();
                }
                let delta = if stick_x > 0.0 { 1 } else { -1 };
                args.session.dispatch(ViewerCommand::StepTimepoint(delta));
                self.last_scrub_at = Some(args.now);
                changed = true;
            }
        } else if !stick_x.is_finite() || stick_x.abs() < STICK_RELEASE_DEADZONE {
            self.last_scrub_at = None;
        }

        let stick_y = hand.thumbstick[1];
        if !stick_y.is_finite() {
            self.last_label_step_at = None;
        } else if args.slice.mode() != VrSliceMode::Off {
            self.last_label_step_at = None;
            if stick_y.abs() > STICK_ANALOG_DEADZONE {
                args.slice
                    .nudge_depth_m(-f64::from(stick_y) * dt * SLICE_NUDGE_SPEED_MPS);
                changed = true;
            }
        } else if matches!(
            args.session.state().selection,
            ChannelSelection::Segmentation(_)
        ) {
            if stick_y.abs() > STICK_STEP_DEADZONE {
                let ready = self
                    .last_label_step_at
                    .is_none_or(|t| args.now.saturating_duration_since(t) >= LABEL_REPEAT_INTERVAL);
                if ready {
                    let step = if stick_y < 0.0 { 1 } else { -1 };
                    if cycle_active_label(args.session, step) {
                        changed = true;
                    }
                    self.last_label_step_at = Some(args.now);
                }
            } else if stick_y.abs() < STICK_RELEASE_DEADZONE {
                self.last_label_step_at = None;
            }
        } else {
            self.last_label_step_at = None;
        }

        if primary_rising && apply_undo(args.session) {
            self.last_undo_or_redo = true;
            changed = true;
        }
        if secondary_rising && apply_redo(args.session) {
            self.last_undo_or_redo = true;
            changed = true;
        }

        changed
    }
}

fn cycle_active_label(session: &mut ViewerSession, step: isize) -> bool {
    let ann = session.annotations_mut();
    let Some(ch) = ann.active_seg_channel else {
        return false;
    };
    let Some(seg) = ann.seg() else {
        return false;
    };
    let Ok(labels) = seg.list_labels(ch) else {
        return false;
    };
    if labels.is_empty() {
        return false;
    }
    let cur = labels
        .iter()
        .position(|l| l.label_id == ann.active_label_id)
        .unwrap_or(0) as isize;
    let len = labels.len() as isize;
    let next = (cur + step).rem_euclid(len) as usize;
    let next_id = labels[next].label_id;
    if next_id != ann.active_label_id {
        ann.active_label_id = next_id;
        return true;
    }
    false
}

fn apply_undo(session: &mut ViewerSession) -> bool {
    let changed = session.annotations_mut().undo_any().unwrap_or(false);
    if changed {
        session.mark_all_dirty();
    }
    changed
}

fn apply_redo(session: &mut ViewerSession) -> bool {
    let changed = session.annotations_mut().redo_any().unwrap_or(false);
    if changed {
        session.mark_all_dirty();
    }
    changed
}

pub struct SceneOverlayInput<'a> {
    pub generation: u32,
    pub rig: &'a DatasetRig,
    pub pose: &'a VrPoseSnapshot,
    pub menu_quad: Option<&'a MenuQuadPose>,
    pub laser_allowed: bool,
    pub laser_hit: Option<LaserHit>,
    pub laser_origin: Vec3,
    pub laser_dir: Vec3,
    pub session: &'a ViewerSession,
}

pub fn detached_room_light_dir(direction: [f32; 3]) -> DVec3 {
    let v = DVec3::new(
        f64::from(direction[0]),
        f64::from(direction[1]),
        f64::from(direction[2]),
    );
    if v.is_finite() && v.length_squared() > 1e-12 {
        v.normalize()
    } else {
        DVec3::new(0.25, 0.90, 0.35).normalize()
    }
}

pub fn active_annotation_color_srgb(session: &ViewerSession) -> Option<[f32; 3]> {
    match session.state().active_tool {
        ActiveTool::Roi(_) => return Some(DEFAULT_ACTIVE_ROI_COLOR),
        ActiveTool::FocusBox => return None,
        ActiveTool::Hand | ActiveTool::Seg(_) | ActiveTool::Track(_) => {}
    }
    let ann = session.annotations();
    match session.state().selection {
        ChannelSelection::Segmentation(ch_id) => {
            if let Some(col) = ann.label_color_srgb(ann.active_label_id) {
                return Some(col);
            }
            let seg = ann.seg()?;
            let labels = seg.list_labels(ch_id).ok()?;
            labels
                .iter()
                .find(|l| l.label_id == ann.active_label_id)
                .or_else(|| labels.first())
                .map(|l| l.color_srgb)
        }
        ChannelSelection::Tracks(ch_id) => {
            let tracks = ann.tracks()?;
            let ch = tracks
                .list_channels()
                .ok()?
                .into_iter()
                .find(|c| c.id == ch_id)?;
            if !ch.override_color
                && let Some(tid) = ann.active_track_id
                && let Ok(Some(tr)) = tracks.get_track(tid)
                && tr.channel_id == ch_id
                && let Some(col) = tr.color_override
            {
                return Some(col);
            }
            Some(ch.color_srgb)
        }
        ChannelSelection::Intensity(_) => None,
    }
}

pub fn build_scene_overlay(input: &SceneOverlayInput<'_>) -> SceneOverlayPacket {
    let hand_indicator = |hand: &ControllerSample| -> IndicatorSphere {
        if !hand.connected {
            return IndicatorSphere::default();
        }
        let tip = grip_contact_point(hand);
        let dist = input.rig.distance_to_dataset_m(tip);
        let color = if dist <= 1e-4 {
            [0.2, 0.95, 0.45, 1.0]
        } else if dist <= 0.15 {
            [1.0, 0.85, 0.2, 1.0]
        } else {
            [0.55, 0.62, 0.72, 0.7]
        };
        IndicatorSphere {
            visible: true,
            pos: [tip.x as f32, tip.y as f32, tip.z as f32],
            radius_m: 0.006,
            color_rgba: color,
        }
    };

    let label_indicator = if input.pose.hands[1].connected
        && let Some(col) = active_annotation_color_srgb(input.session)
    {
        let tip = grip_contact_point(&input.pose.hands[1]);
        let right_axis = hand_rotation(&input.pose.hands[1]) * DVec3::X;
        let p = tip + right_axis * LABEL_SPHERE_OFFSET_M;
        IndicatorSphere {
            visible: true,
            pos: [p.x as f32, p.y as f32, p.z as f32],
            radius_m: 0.0075,
            color_rgba: [col[0], col[1], col[2], 1.0],
        }
    } else {
        IndicatorSphere::default()
    };

    let (menu_visible, menu_pose_pos, menu_pose_rot, menu_size_m) = match input.menu_quad {
        Some(q) => (true, q.pos.to_array(), q.rot.to_array(), q.size_m),
        None => (false, [0.0; 3], [0.0, 0.0, 0.0, 1.0], VR_MENU_SIZE_M),
    };

    let laser_active = menu_visible && input.laser_allowed && input.pose.hands[1].connected;
    let (laser_hit_pos, laser_hit_valid) = match input.laser_hit {
        Some(h) if laser_active => (h.hit_world.to_array(), true),
        _ => (
            (input.laser_origin + input.laser_dir * 1.2).to_array(),
            false,
        ),
    };

    let lighting = input.session.state().volume_params.lighting;
    let ceiling_light = if !lighting.tied_to_camera {
        let dir = detached_room_light_dir(lighting.direction_view);
        let p = input.rig.pose().center_room + dir * 0.95;
        IndicatorSphere {
            visible: true,
            pos: [p.x as f32, p.y as f32, p.z as f32],
            radius_m: 0.025,
            color_rgba: [1.0, 0.97, 0.85, 1.0],
        }
    } else {
        IndicatorSphere::default()
    };

    SceneOverlayPacket {
        generation: input.generation,
        menu_visible,
        menu_pose_pos,
        menu_pose_rot,
        menu_size_m,
        laser_active,
        laser_origin: input.laser_origin.to_array(),
        laser_hit: laser_hit_pos,
        laser_hit_valid,
        left_indicator: hand_indicator(&input.pose.hands[0]),
        right_indicator: hand_indicator(&input.pose.hands[1]),
        label_indicator,
        ceiling_light,
    }
}
