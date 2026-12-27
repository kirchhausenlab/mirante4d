use crate::lan::protocol::{BTN_GRIP, BTN_TRIGGER, ControllerSample, EyePoseFrustum};
use glam::{DQuat, DVec3};
use m4d_format::{Manifest, dataset_physical_extent};
use m4d_render::{CameraView, Projection};

pub const GRIP_CONTACT_OFFSET_M: DVec3 = DVec3::new(0.0, -0.018208, -0.054841);
pub const MIN_GRAB_SPAN_M: f64 = 0.10;
pub const INITIAL_FIT_AHEAD_M: f64 = 0.50;
pub const INITIAL_FIT_MIN_Y_M: f64 = 0.80;
pub const INITIAL_FIT_MAX_Y_M: f64 = 1.80;
pub const INITIAL_FIT_TARGET_SPAN_M: f64 = 0.68;
pub const FOVEATION_STRONG_STRENGTH: f32 = 3.0;
pub const FOVEATION_STRONG_OVERSCAN: f32 = 1.18;

pub fn project_head_forward_ndc(head_rot: DQuat, eye: &EyePoseFrustum, overscan: f64) -> [f32; 2] {
    let eye_rot = DQuat::from_xyzw(
        f64::from(eye.rot[0]),
        f64::from(eye.rot[1]),
        f64::from(eye.rot[2]),
        f64::from(eye.rot[3]),
    );
    let eye_rot = if eye_rot.is_finite() && eye_rot.length_squared() > 1e-12 {
        eye_rot.normalize()
    } else {
        DQuat::IDENTITY
    };
    let head_rot = if head_rot.is_finite() && head_rot.length_squared() > 1e-12 {
        head_rot.normalize()
    } else {
        DQuat::IDENTITY
    };
    let local_fwd = eye_rot.inverse() * (head_rot * DVec3::NEG_Z);
    if !local_fwd.is_finite() || local_fwd.z >= -1e-4 {
        return [0.0, 0.0];
    }
    let tx = local_fwd.x / (-local_fwd.z);
    let ty = local_fwd.y / (-local_fwd.z);
    let os = if overscan.is_finite() {
        overscan.max(1.0)
    } else {
        1.0
    };
    let tl = f64::from(eye.tan_left) * os;
    let tr = f64::from(eye.tan_right) * os;
    let tb = f64::from(eye.tan_bottom) * os;
    let tt = f64::from(eye.tan_top) * os;
    if !(tl.is_finite() && tr.is_finite() && tb.is_finite() && tt.is_finite()) {
        return [0.0, 0.0];
    }
    let nx = ((2.0 * tx - (tr + tl)) / (tr - tl).max(1e-6)).clamp(-0.5, 0.5);
    let ny = ((2.0 * ty - (tt + tb)) / (tt - tb).max(1e-6)).clamp(-0.5, 0.5);
    [nx as f32, ny as f32]
}

pub fn grip_contact_point(hand: &ControllerSample) -> DVec3 {
    let pos = DVec3::new(
        f64::from(hand.grip_pos[0]),
        f64::from(hand.grip_pos[1]),
        f64::from(hand.grip_pos[2]),
    );
    let rot = hand_rotation(hand);
    pos + rot * GRIP_CONTACT_OFFSET_M
}

pub fn hand_rotation(hand: &ControllerSample) -> DQuat {
    let q = DQuat::from_xyzw(
        f64::from(hand.grip_rot[0]),
        f64::from(hand.grip_rot[1]),
        f64::from(hand.grip_rot[2]),
        f64::from(hand.grip_rot[3]),
    );
    if q.is_finite() && q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        DQuat::IDENTITY
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigPose {
    pub center_room: DVec3,
    pub rotation: DQuat,
    pub meters_per_um: f64,
}

#[derive(Debug, Clone)]
struct ActiveGrab {
    pre_grab: RigPose,
    anchor_mid_ds: DVec3,
    start_span_m: f64,
    start_meters_per_um: f64,
    prev_axis_room: DVec3,
    prev_left_rot: DQuat,
    prev_right_rot: DQuat,
    reanchor: bool,
}

#[derive(Debug, Clone)]
pub struct DatasetRig {
    extent_um: DVec3,
    pose: RigPose,
    initialized: bool,
    placement_seq: u32,
    last_ref_reset_seq: u32,
    grab: Option<ActiveGrab>,
    cancel_latched: bool,
}

impl DatasetRig {
    pub fn new(manifest: &Manifest) -> Self {
        let extent_um = dataset_physical_extent(manifest);
        let max_dim = extent_um.x.max(extent_um.y).max(extent_um.z).max(1e-6);
        let meters_per_um = INITIAL_FIT_TARGET_SPAN_M / max_dim;
        Self {
            extent_um,
            pose: RigPose {
                center_room: DVec3::new(0.0, 1.30, -INITIAL_FIT_AHEAD_M),
                rotation: DQuat::IDENTITY,
                meters_per_um,
            },
            initialized: false,
            placement_seq: 1,
            last_ref_reset_seq: 0,
            grab: None,
            cancel_latched: false,
        }
    }

    pub fn pose(&self) -> RigPose {
        self.pose
    }

    pub fn placement_seq(&self) -> u32 {
        self.placement_seq
    }

    pub fn is_grabbing(&self) -> bool {
        self.grab.is_some()
    }

    pub fn is_cancel_latched(&self) -> bool {
        self.cancel_latched
    }

    pub fn reset_interaction(&mut self) {
        self.grab = None;
        self.cancel_latched = false;
    }

    pub fn um_per_meter(&self) -> f64 {
        1.0 / self.pose.meters_per_um.max(1e-12)
    }

    pub fn extent_um(&self) -> DVec3 {
        self.extent_um
    }

    pub fn dataset_center_um(&self) -> DVec3 {
        self.extent_um * 0.5
    }

    pub fn fit_in_front_of_head(&mut self, head_pos: DVec3, head_rot: DQuat) {
        if !head_pos.is_finite() || !head_rot.is_finite() {
            if !self.initialized {
                self.initialized = true;
            }
            self.grab = None;
            return;
        }
        let head_rot = if head_rot.length_squared() > 1e-12 {
            head_rot.normalize()
        } else {
            DQuat::IDENTITY
        };
        let fwd = head_rot * DVec3::NEG_Z;
        let horiz = DVec3::new(fwd.x, 0.0, fwd.z);
        let horiz_fwd = if horiz.length_squared() > 1e-8 {
            horiz.normalize()
        } else {
            DVec3::NEG_Z
        };
        let yaw = (-horiz_fwd.x).atan2(-horiz_fwd.z);
        let max_dim = self
            .extent_um
            .x
            .max(self.extent_um.y)
            .max(self.extent_um.z)
            .max(1e-6);
        let max_height_span = (INITIAL_FIT_MAX_Y_M - INITIAL_FIT_MIN_Y_M) * 0.85;
        let target_span = INITIAL_FIT_TARGET_SPAN_M.min(max_height_span);
        let meters_per_um = target_span / max_dim;
        let half_h_m = (self.extent_um.y * 0.5) * meters_per_um;
        let min_cy = INITIAL_FIT_MIN_Y_M + half_h_m;
        let max_cy = (INITIAL_FIT_MAX_Y_M - half_h_m).max(min_cy);
        let center_y = (head_pos.y - 0.12).clamp(min_cy, max_cy);
        let center_room = DVec3::new(
            head_pos.x + horiz_fwd.x * INITIAL_FIT_AHEAD_M,
            center_y,
            head_pos.z + horiz_fwd.z * INITIAL_FIT_AHEAD_M,
        );
        self.pose = RigPose {
            center_room,
            rotation: DQuat::from_rotation_y(yaw),
            meters_per_um,
        };
        self.initialized = true;
        self.grab = None;
        self.placement_seq = self.placement_seq.wrapping_add(1).max(1);
    }

    pub fn room_to_dataset(&self, p_room: DVec3) -> DVec3 {
        let rel_room = p_room - self.pose.center_room;
        let rel_ds = self.pose.rotation.inverse() * rel_room * self.um_per_meter();
        self.dataset_center_um() + rel_ds
    }

    pub fn dataset_to_room(&self, p_ds: DVec3) -> DVec3 {
        let rel_ds = p_ds - self.dataset_center_um();
        self.pose.center_room + self.pose.rotation * (rel_ds * self.pose.meters_per_um)
    }

    pub fn room_dir_to_dataset(&self, dir_room: DVec3) -> DVec3 {
        (self.pose.rotation.inverse() * dir_room).normalize_or_zero()
    }

    pub fn room_rot_to_dataset(&self, rot_room: DQuat) -> DQuat {
        (self.pose.rotation.inverse() * rot_room).normalize()
    }

    pub fn point_inside_dataset(&self, p_ds: DVec3) -> bool {
        p_ds.x >= 0.0
            && p_ds.y >= 0.0
            && p_ds.z >= 0.0
            && p_ds.x <= self.extent_um.x
            && p_ds.y <= self.extent_um.y
            && p_ds.z <= self.extent_um.z
    }

    pub fn distance_to_dataset_m(&self, p_room: DVec3) -> f64 {
        let p_ds = self.room_to_dataset(p_room);
        let clamped = DVec3::new(
            p_ds.x.clamp(0.0, self.extent_um.x),
            p_ds.y.clamp(0.0, self.extent_um.y),
            p_ds.z.clamp(0.0, self.extent_um.z),
        );
        (p_ds - clamped).length() * self.pose.meters_per_um
    }

    pub fn eye_to_camera_view(
        &self,
        eye: &EyePoseFrustum,
        viewport: [u32; 2],
        overscan: f64,
    ) -> CameraView {
        let eye_room = DVec3::new(
            f64::from(eye.pos[0]),
            f64::from(eye.pos[1]),
            f64::from(eye.pos[2]),
        );
        let eye_rot_room = DQuat::from_xyzw(
            f64::from(eye.rot[0]),
            f64::from(eye.rot[1]),
            f64::from(eye.rot[2]),
            f64::from(eye.rot[3]),
        );
        let eye_rot_room = if eye_rot_room.is_finite() && eye_rot_room.length_squared() > 1e-12 {
            eye_rot_room.normalize()
        } else {
            DQuat::IDENTITY
        };
        let eye_room = if eye_room.is_finite() {
            eye_room
        } else {
            DVec3::new(0.0, 1.5, 0.0)
        };
        let um_per_m = self.um_per_meter();
        let near = (0.04 * um_per_m).max(1e-9);
        let far = (40.0 * um_per_m).max(near * 100.0);
        let os = if overscan.is_finite() {
            overscan.max(1.0)
        } else {
            1.0
        };
        let tl = f64::from(eye.tan_left);
        let tr = f64::from(eye.tan_right);
        let tb = f64::from(eye.tan_bottom);
        let tt = f64::from(eye.tan_top);
        let (tan_left, tan_right, tan_bottom, tan_top) = if tl.is_finite()
            && tr.is_finite()
            && tb.is_finite()
            && tt.is_finite()
            && tl < tr
            && tb < tt
        {
            (tl * os, tr * os, tb * os, tt * os)
        } else {
            (-os, os, -os, os)
        };
        CameraView {
            eye_world: self.room_to_dataset(eye_room),
            orientation: self.room_rot_to_dataset(eye_rot_room),
            projection: Projection::Frustum {
                tan_left,
                tan_right,
                tan_bottom,
                tan_top,
            },
            viewport,
            near,
            far,
        }
    }

    pub fn update(
        &mut self,
        head_pos: DVec3,
        head_rot: DQuat,
        hands: &[ControllerSample; 2],
        reference_reset_seq: u32,
        allow_grab: bool,
    ) -> bool {
        if !self.initialized || reference_reset_seq != self.last_ref_reset_seq {
            if head_pos.is_finite() && head_rot.is_finite() {
                self.last_ref_reset_seq = reference_reset_seq;
                self.fit_in_front_of_head(head_pos, head_rot);
                return true;
            }
            if !self.initialized {
                self.last_ref_reset_seq = reference_reset_seq;
                self.fit_in_front_of_head(DVec3::new(0.0, 1.5, 0.0), DQuat::IDENTITY);
                return true;
            }
            return false;
        }

        let left = &hands[0];
        let right = &hands[1];
        let both_triggers_down = left.connected
            && right.connected
            && left.button(BTN_TRIGGER)
            && right.button(BTN_TRIGGER);
        let left_grip = left.connected && left.button(BTN_GRIP);

        if !both_triggers_down {
            self.grab = None;
            self.cancel_latched = false;
            return false;
        }

        if self.cancel_latched {
            return false;
        }

        if self.grab.is_none() && !allow_grab {
            return false;
        }

        if left_grip {
            if let Some(active) = self.grab.take() {
                self.pose = active.pre_grab;
                self.placement_seq = self.placement_seq.wrapping_add(1).max(1);
                self.cancel_latched = true;
                return true;
            }
            self.cancel_latched = true;
            return false;
        }

        let p_l = grip_contact_point(left);
        let p_r = grip_contact_point(right);
        if !p_l.is_finite() || !p_r.is_finite() {
            return false;
        }
        let vec_lr = p_r - p_l;
        let span = vec_lr.length();
        if !span.is_finite() || span < MIN_GRAB_SPAN_M {
            if let Some(ref mut active) = self.grab {
                active.reanchor = true;
            }
            return false;
        }
        let axis = vec_lr / span;
        let mid_room = (p_l + p_r) * 0.5;
        let l_rot = hand_rotation(left);
        let r_rot = hand_rotation(right);

        if self.grab.is_none() {
            let anchor_mid_ds = self.room_to_dataset(mid_room);
            if !anchor_mid_ds.is_finite() {
                return false;
            }
            self.grab = Some(ActiveGrab {
                pre_grab: self.pose,
                anchor_mid_ds,
                start_span_m: span,
                start_meters_per_um: self.pose.meters_per_um,
                prev_axis_room: axis,
                prev_left_rot: l_rot,
                prev_right_rot: r_rot,
                reanchor: false,
            });
            return false;
        }

        let ds_center = self.dataset_center_um();
        let max_dim = self
            .extent_um
            .x
            .max(self.extent_um.y)
            .max(self.extent_um.z)
            .max(1e-6);
        let active_reanchor = self
            .grab
            .as_ref()
            .is_some_and(|a| a.reanchor || a.prev_axis_room.dot(axis) < -0.5);
        if active_reanchor {
            let anchor_mid_ds = self.room_to_dataset(mid_room);
            if !anchor_mid_ds.is_finite() {
                return false;
            }
            let active = self.grab.as_mut().unwrap();
            active.anchor_mid_ds = anchor_mid_ds;
            active.start_span_m = span;
            active.start_meters_per_um = self.pose.meters_per_um;
            active.prev_axis_room = axis;
            active.prev_left_rot = l_rot;
            active.prev_right_rot = r_rot;
            active.reanchor = false;
            return false;
        }
        let active = self.grab.as_mut().unwrap();
        let step_swing = DQuat::from_rotation_arc(active.prev_axis_room, axis);
        let delta_l = (l_rot * (step_swing * active.prev_left_rot).inverse()).normalize();
        let delta_r = (r_rot * (step_swing * active.prev_right_rot).inverse()).normalize();
        let delta_twist =
            0.5 * (signed_twist_about_axis(delta_l, axis) + signed_twist_about_axis(delta_r, axis));
        if !step_swing.is_finite() || !delta_twist.is_finite() {
            return false;
        }

        let min_mpu = 0.05 / max_dim;
        let max_mpu = 25.0 / max_dim;
        let new_mpu =
            (active.start_meters_per_um * (span / active.start_span_m)).clamp(min_mpu, max_mpu);

        let step_twist = DQuat::from_axis_angle(axis, delta_twist);
        let new_rot = (step_twist * step_swing * self.pose.rotation).normalize();

        let anchor_offset_ds = active.anchor_mid_ds - ds_center;
        let new_center = mid_room - new_rot * (anchor_offset_ds * new_mpu);
        if !new_center.is_finite() || !new_rot.is_finite() || !new_mpu.is_finite() {
            return false;
        }

        active.prev_axis_room = axis;
        active.prev_left_rot = l_rot;
        active.prev_right_rot = r_rot;

        self.pose = RigPose {
            center_room: new_center,
            rotation: new_rot,
            meters_per_um: new_mpu,
        };
        self.placement_seq = self.placement_seq.wrapping_add(1).max(1);
        true
    }
}

fn signed_twist_about_axis(q: DQuat, axis: DVec3) -> f64 {
    let q = if q.w < 0.0 { -q } else { q };
    let s = DVec3::new(q.x, q.y, q.z).dot(axis);
    2.0 * s.atan2(q.w)
}
