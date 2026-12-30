use crate::lan::protocol::{BTN_GRIP, BTN_TRIGGER, ControllerSample};
use crate::rig::{DatasetRig, grip_contact_point, hand_rotation};
use glam::{DQuat, DVec3};
use m4d_render::{
    CameraView, GpuContext, LineVertex, OffscreenTarget, RenderError, SlicePlane, SlicePlane3d,
    SliceRenderArgs, VolumeRenderer, srgb_to_linear,
};
use serde::{Deserialize, Serialize};

pub const VR_SLICE_TEX_DIM: u32 = 512;
pub const VR_SLICE_ANTI_FLICKER_M: f64 = 0.01;
pub const VR_SLICE_DEFAULT_HALF_EXTENT_M: [f64; 2] = [0.24, 0.24];
pub const VR_SLICE_BAR_THICKNESS_M: f64 = 0.006;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VrSliceMode {
    #[default]
    Off,
    ClipAndSlice,
    ClipOnly,
    SliceOnly,
}

impl VrSliceMode {
    pub fn shows_slice_quad(self) -> bool {
        matches!(self, Self::ClipAndSlice | Self::SliceOnly)
    }

    pub fn clips_volume(self) -> bool {
        matches!(self, Self::ClipAndSlice | Self::ClipOnly)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::ClipAndSlice => "Clip + slice",
            Self::ClipOnly => "Clip only",
            Self::SliceOnly => "Slice only",
        }
    }
}

pub struct VrSliceRig {
    mode: VrSliceMode,
    origin_room: DVec3,
    rotation: DQuat,
    half_extent_m: [f64; 2],
    placing_active: bool,
    place_wait_release: bool,
    initialized: bool,
    target: OffscreenTarget,
}

impl VrSliceRig {
    pub fn new(gpu: &GpuContext) -> Result<Self, RenderError> {
        let target = OffscreenTarget::new(gpu, VR_SLICE_TEX_DIM, VR_SLICE_TEX_DIM, false)?;
        Ok(Self {
            mode: VrSliceMode::Off,
            origin_room: DVec3::new(0.0, 1.3, -0.5),
            rotation: DQuat::IDENTITY,
            half_extent_m: VR_SLICE_DEFAULT_HALF_EXTENT_M,
            placing_active: false,
            place_wait_release: false,
            initialized: false,
            target,
        })
    }

    pub fn mode(&self) -> VrSliceMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: VrSliceMode, rig: &DatasetRig) {
        self.mode = mode;
        if mode == VrSliceMode::Off {
            self.stop_place_gesture();
        } else if !self.initialized {
            self.reset_to_dataset_center(rig);
        }
    }

    pub fn is_placing(&self) -> bool {
        self.placing_active
    }

    pub fn begin_place_gesture(&mut self, rig: &DatasetRig) {
        if !self.initialized {
            self.reset_to_dataset_center(rig);
        }
        self.placing_active = true;
        self.place_wait_release = true;
        if self.mode == VrSliceMode::Off {
            self.mode = VrSliceMode::ClipAndSlice;
        }
    }

    pub fn stop_place_gesture(&mut self) {
        self.placing_active = false;
        self.place_wait_release = false;
    }

    pub fn reset_to_dataset_center(&mut self, rig: &DatasetRig) {
        self.origin_room = rig.pose().center_room;
        self.rotation = rig.pose().rotation;
        let ext_m = rig.extent_um() * rig.pose().meters_per_um;
        let half = (ext_m.x.max(ext_m.y).max(ext_m.z) * 0.55).clamp(0.12, 0.55);
        self.half_extent_m = [half, half];
        self.initialized = true;
    }

    pub fn update_from_hand(&mut self, right_hand: &ControllerSample, allow_place: bool) -> bool {
        if !allow_place || !right_hand.connected {
            return false;
        }
        let grip = right_hand.button(BTN_GRIP);
        let trigger = right_hand.button(BTN_TRIGGER);
        let contact = grip_contact_point(right_hand);
        let rot = hand_rotation(right_hand);
        if !contact.is_finite() || !rot.is_finite() {
            return false;
        }
        if self.placing_active {
            self.origin_room = contact;
            self.rotation = rot;
            self.initialized = true;
            if self.place_wait_release {
                if !trigger && !grip {
                    self.place_wait_release = false;
                }
            } else if trigger || grip {
                self.placing_active = false;
            }
            return true;
        }
        if self.mode != VrSliceMode::Off && grip {
            self.origin_room = contact;
            self.rotation = rot;
            self.initialized = true;
            return true;
        }
        false
    }

    pub fn nudge_depth_m(&mut self, delta_m: f64) {
        if self.mode == VrSliceMode::Off || !delta_m.is_finite() {
            return;
        }
        let normal_room = (self.rotation * DVec3::NEG_Z).normalize_or_zero();
        self.origin_room += normal_room * delta_m;
    }

    pub fn to_slice_plane(&self, rig: &DatasetRig) -> SlicePlane {
        let origin_world = rig.room_to_dataset(self.origin_room);
        let u_axis = rig.room_dir_to_dataset(self.rotation * DVec3::X);
        let v_axis = rig.room_dir_to_dataset(self.rotation * DVec3::Y);
        let um_per_m = rig.um_per_meter();
        SlicePlane {
            origin_world,
            u_axis,
            v_axis,
            half_extent_uv: [
                self.half_extent_m[0] * um_per_m,
                self.half_extent_m[1] * um_per_m,
            ],
            viewport: [VR_SLICE_TEX_DIM, VR_SLICE_TEX_DIM],
        }
    }

    pub fn clip_plane_world(&self, rig: &DatasetRig) -> Option<[f64; 4]> {
        if !self.mode.clips_volume() {
            return None;
        }
        let plane = self.to_slice_plane(rig);
        let n = -plane.normal();
        let offset = if self.mode == VrSliceMode::ClipAndSlice {
            VR_SLICE_ANTI_FLICKER_M * rig.um_per_meter()
        } else {
            0.0
        };
        let shifted_origin = plane.origin_world + n * offset;
        let d = -n.dot(shifted_origin);
        Some([n.x, n.y, n.z, d])
    }

    pub fn render_slice_texture(
        &self,
        gpu: &GpuContext,
        renderer: &VolumeRenderer,
        args: &SliceRenderArgs<'_>,
    ) {
        renderer.render_slice(gpu, args, &self.target);
    }

    pub fn slice_plane_3d(&self, plane: SlicePlane) -> SlicePlane3d<'_> {
        SlicePlane3d {
            plane,
            texture_view: self.target.color_view(),
            texture_id: self.target.unique_id(),
        }
    }

    pub fn build_frame_triangles(&self, rig: &DatasetRig, view: &CameraView) -> Vec<LineVertex> {
        if self.mode == VrSliceMode::Off {
            return Vec::new();
        }
        let plane = self.to_slice_plane(rig);
        let um_per_m = rig.um_per_meter();
        let bar_w = VR_SLICE_BAR_THICKNESS_M * um_per_m;
        let hu = plane.half_extent_uv[0];
        let hv = plane.half_extent_uv[1];
        let u = plane.u_axis;
        let v = plane.v_axis;
        let o = plane.origin_world;
        let col_srgb = match self.mode {
            VrSliceMode::ClipAndSlice => [0.25, 0.80, 1.0],
            VrSliceMode::ClipOnly => [1.0, 0.55, 0.25],
            VrSliceMode::SliceOnly => [0.35, 0.95, 0.55],
            VrSliceMode::Off => [0.5, 0.5, 0.5],
        };
        let color = [
            srgb_to_linear(col_srgb[0]),
            srgb_to_linear(col_srgb[1]),
            srgb_to_linear(col_srgb[2]),
        ];

        let mut verts = Vec::with_capacity(24);
        let mut push_quad = |p0: DVec3, p1: DVec3, p2: DVec3, p3: DVec3| {
            let v0 = (p0 - view.eye_world).as_vec3().to_array();
            let v1 = (p1 - view.eye_world).as_vec3().to_array();
            let v2 = (p2 - view.eye_world).as_vec3().to_array();
            let v3 = (p3 - view.eye_world).as_vec3().to_array();
            verts.push(LineVertex { pos: v0, color });
            verts.push(LineVertex { pos: v1, color });
            verts.push(LineVertex { pos: v2, color });
            verts.push(LineVertex { pos: v0, color });
            verts.push(LineVertex { pos: v2, color });
            verts.push(LineVertex { pos: v3, color });
        };

        let pt = |du: f64, dv: f64| o + u * du + v * dv;
        push_quad(
            pt(-hu - bar_w, hv),
            pt(hu + bar_w, hv),
            pt(hu + bar_w, hv + bar_w),
            pt(-hu - bar_w, hv + bar_w),
        );
        push_quad(
            pt(-hu - bar_w, -hv - bar_w),
            pt(hu + bar_w, -hv - bar_w),
            pt(hu + bar_w, -hv),
            pt(-hu - bar_w, -hv),
        );
        push_quad(
            pt(-hu - bar_w, -hv),
            pt(-hu, -hv),
            pt(-hu, hv),
            pt(-hu - bar_w, hv),
        );
        push_quad(
            pt(hu, -hv),
            pt(hu + bar_w, -hv),
            pt(hu + bar_w, hv),
            pt(hu, hv),
        );
        verts
    }
}
