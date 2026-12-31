use crate::state::{AxisSnap, PanelKind};
use glam::{DMat3, DQuat, DVec3};
use m4d_format::{Manifest, dataset_physical_center, dataset_physical_extent};
use m4d_render::{CameraView, Projection, SlicePlane};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCameraState {
    pub target_world: DVec3,
    orientation: DQuat,
    local_base: DQuat,
    yaw: f64,
    pitch: f64,
    yaw_sign_latch: Option<f64>,
    pub distance: f64,
    pub fov_rad: f64,
    pub orthographic: bool,
    pub ortho_half_height: f64,
}

fn base_camera_orientation() -> DQuat {
    let rot = DMat3::from_cols(DVec3::X, DVec3::NEG_Y, DVec3::NEG_Z);
    DQuat::from_mat3(&rot).normalize()
}

fn turntable_quat(yaw: f64, pitch: f64) -> DQuat {
    (DQuat::from_rotation_y(yaw) * DQuat::from_rotation_x(pitch)).normalize()
}

fn wrap_angle(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

fn panel_basis_quat(kind: PanelKind) -> DQuat {
    match kind {
        PanelKind::Xy | PanelKind::Volume3D => DQuat::IDENTITY,
        PanelKind::Xz => {
            DQuat::from_mat3(&DMat3::from_cols(DVec3::X, DVec3::Z, DVec3::NEG_Y)).normalize()
        }
        PanelKind::Yz => {
            DQuat::from_mat3(&DMat3::from_cols(DVec3::Z, DVec3::Y, DVec3::NEG_X)).normalize()
        }
    }
}

fn camera_quat(ref_rot: DQuat, local_base: DQuat, yaw: f64, pitch: f64) -> DQuat {
    (ref_rot.normalize()
        * local_base.normalize()
        * turntable_quat(yaw, pitch)
        * base_camera_orientation())
    .normalize()
}

fn slice_quat(kind: PanelKind, ref_rot: DQuat, rot_base: DQuat, yaw: f64, pitch: f64) -> DQuat {
    let b = panel_basis_quat(kind);
    (ref_rot.normalize() * rot_base.normalize() * b * turntable_quat(yaw, pitch) * b.inverse())
        .normalize()
}

fn projected_extent_in_ref(extent: DVec3, ref_rot: DQuat) -> DVec3 {
    let ax = ref_rot * DVec3::X;
    let ay = ref_rot * DVec3::Y;
    let az = ref_rot * DVec3::Z;
    DVec3::new(
        ax.x.abs() * extent.x + ax.y.abs() * extent.y + ax.z.abs() * extent.z,
        ay.x.abs() * extent.x + ay.y.abs() * extent.y + ay.z.abs() * extent.z,
        az.x.abs() * extent.x + az.y.abs() * extent.y + az.z.abs() * extent.z,
    )
}

impl OrbitCameraState {
    pub fn for_manifest(manifest: &Manifest, ref_rot: DQuat) -> Self {
        let ref_rot = ref_rot.normalize();
        let center = dataset_physical_center(manifest);
        let extent = projected_extent_in_ref(dataset_physical_extent(manifest), ref_rot);
        let fov_rad = 38.0_f64.to_radians();
        let half_front = extent.x.max(extent.y).max(1.0) * 0.56;
        let distance = (half_front / (fov_rad * 0.5).tan()) + extent.z * 0.5;
        Self {
            target_world: center,
            orientation: camera_quat(ref_rot, DQuat::IDENTITY, 0.0, 0.0),
            local_base: DQuat::IDENTITY,
            yaw: 0.0,
            pitch: 0.0,
            yaw_sign_latch: None,
            distance,
            fov_rad,
            orthographic: false,
            ortho_half_height: half_front,
        }
    }

    pub fn orientation(&self) -> DQuat {
        self.orientation
    }

    pub fn has_drag_latch(&self) -> bool {
        self.yaw_sign_latch.is_some()
    }

    pub(crate) fn end_drag(&mut self) {
        self.yaw_sign_latch = None;
    }

    pub(crate) fn sync_reference(&mut self, new_rot: DQuat) {
        self.orientation = camera_quat(new_rot, self.local_base, self.yaw, self.pitch);
    }

    pub fn axes(&self) -> (DVec3, DVec3, DVec3) {
        let right = (self.orientation * DVec3::X).normalize();
        let down = -(self.orientation * DVec3::Y).normalize();
        let forward = (self.orientation * DVec3::NEG_Z).normalize();
        (right, down, forward)
    }

    pub fn to_camera_view(&self, viewport: [u32; 2]) -> CameraView {
        let forward = (self.orientation * DVec3::NEG_Z).normalize();
        let eye_world = self.target_world - forward * self.distance;
        let near = (self.distance * 0.005).max(1e-3);
        let far = (self.distance * 20.0).max(near + 10.0);
        let projection = if self.orthographic {
            Projection::Orthographic {
                half_height: self.ortho_half_height.max(1e-3),
            }
        } else {
            Projection::Perspective {
                vertical_fov_rad: self.fov_rad,
            }
        };
        CameraView {
            eye_world,
            orientation: self.orientation,
            projection,
            viewport,
            near,
            far,
        }
    }

    pub fn orbit(&mut self, dx_px: f64, dy_px: f64, viewport: [u32; 2], ref_rot: DQuat) {
        if !dx_px.is_finite() || !dy_px.is_finite() || (dx_px == 0.0 && dy_px == 0.0) {
            return;
        }
        let min_dim = f64::from(viewport[0].min(viewport[1]).max(1));
        let sens = PI / min_dim;
        let d_pitch = dy_px * sens;
        let d_yaw_mag = dx_px * sens;
        if !d_pitch.is_finite() || !d_yaw_mag.is_finite() {
            return;
        }
        self.pitch = wrap_angle(self.pitch - wrap_angle(d_pitch));
        if dx_px != 0.0 {
            let yaw_sign = *self
                .yaw_sign_latch
                .get_or_insert_with(|| if self.pitch.cos() >= 0.0 { 1.0 } else { -1.0 });
            self.yaw = wrap_angle(self.yaw + yaw_sign * wrap_angle(d_yaw_mag));
        }
        self.orientation = camera_quat(ref_rot, self.local_base, self.yaw, self.pitch);
    }

    pub fn roll(&mut self, rad: f64, ref_rot: DQuat) {
        if !rad.is_finite() || rad == 0.0 {
            return;
        }
        let local_fwd =
            (self.local_base * turntable_quat(self.yaw, self.pitch) * DVec3::Z).normalize();
        self.local_base = (DQuat::from_axis_angle(local_fwd, rad) * self.local_base).normalize();
        self.orientation = camera_quat(ref_rot, self.local_base, self.yaw, self.pitch);
    }

    pub fn move_local(&mut self, local_xyz: DVec3, speed_world: f64, dt: f64) {
        let len = local_xyz.length();
        if len <= 1e-12 {
            return;
        }
        let dir = local_xyz / len;
        let (right, down, forward) = self.axes();
        let delta = (right * dir.x + down * dir.y + forward * dir.z) * (speed_world * dt);
        self.target_world += delta;
    }

    pub fn scroll_depth(&mut self, delta_world: f64) {
        if !delta_world.is_finite() || delta_world == 0.0 {
            return;
        }
        let (_, _, forward) = self.axes();
        self.target_world += forward * delta_world;
    }

    pub fn center_on(&mut self, world_pos: DVec3) {
        self.target_world = world_pos;
    }

    pub fn frame_bounds(&mut self, bmin: DVec3, bmax: DVec3) {
        let center = (bmin + bmax) * 0.5;
        let extent = (bmax - bmin).abs();
        let radius = (extent.length() * 0.5).max(1e-3);
        let half_fov = (self.fov_rad * 0.5).tan().max(1e-3);
        self.target_world = center;
        self.distance = (radius / half_fov) * 1.15;
        self.ortho_half_height = radius * 1.15;
    }

    pub fn pan(&mut self, dx_px: f64, dy_px: f64, viewport: [u32; 2]) {
        let h = f64::from(viewport[1].max(1));
        let world_height = if self.orthographic {
            self.ortho_half_height * 2.0
        } else {
            2.0 * self.distance * (self.fov_rad * 0.5).tan()
        };
        let scale = world_height / h;
        let right = (self.orientation * DVec3::X).normalize();
        let down = -(self.orientation * DVec3::Y).normalize();
        self.target_world -= right * (dx_px * scale) + down * (dy_px * scale);
    }

    pub fn zoom(&mut self, factor: f64, min_dist: f64, max_dist: f64) {
        let f = factor.clamp(0.1, 10.0);
        self.distance = (self.distance * f).clamp(min_dist, max_dist);
        self.ortho_half_height = (self.ortho_half_height * f).clamp(min_dist * 0.2, max_dist);
    }

    pub fn snap_axis(&mut self, axis: AxisSnap, manifest: &Manifest, ref_rot: DQuat) {
        self.target_world = dataset_physical_center(manifest);
        let (yaw, pitch) = match axis {
            AxisSnap::PosZ => (0.0, 0.0),
            AxisSnap::NegZ => (PI, 0.0),
            AxisSnap::PosX => (FRAC_PI_2, 0.0),
            AxisSnap::NegX => (-FRAC_PI_2, 0.0),
            AxisSnap::PosY => (0.0, -FRAC_PI_2),
            AxisSnap::NegY => (0.0, FRAC_PI_2),
        };
        self.local_base = DQuat::IDENTITY;
        self.yaw = yaw;
        self.pitch = pitch;
        self.yaw_sign_latch = None;
        self.orientation = camera_quat(ref_rot, self.local_base, self.yaw, self.pitch);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceGroupState {
    pub cursor_world: DVec3,
    rotation: DQuat,
    rot_panel: Option<PanelKind>,
    rot_base: DQuat,
    rot_yaw: f64,
    rot_pitch: f64,
    yaw_sign_latch: Option<f64>,
    pub pan_uv_xy: [f64; 2],
    pub pan_uv_xz: [f64; 2],
    pub pan_uv_yz: [f64; 2],
    pub half_height_xy: f64,
    pub half_height_xz: f64,
    pub half_height_yz: f64,
}

impl SliceGroupState {
    pub fn for_manifest(manifest: &Manifest, ref_rot: DQuat) -> Self {
        let ref_rot = ref_rot.normalize();
        let center = dataset_physical_center(manifest);
        let ext = projected_extent_in_ref(dataset_physical_extent(manifest), ref_rot);
        let init_hh = (ext.y.max(ext.x) * 0.55).max(1.0);
        Self {
            cursor_world: center,
            rotation: ref_rot,
            rot_panel: None,
            rot_base: DQuat::IDENTITY,
            rot_yaw: 0.0,
            rot_pitch: 0.0,
            yaw_sign_latch: None,
            pan_uv_xy: [0.0, 0.0],
            pan_uv_xz: [0.0, 0.0],
            pan_uv_yz: [0.0, 0.0],
            half_height_xy: init_hh,
            half_height_xz: init_hh,
            half_height_yz: init_hh,
        }
    }

    pub fn rotation(&self) -> DQuat {
        self.rotation
    }

    pub fn has_drag_latch(&self) -> bool {
        self.yaw_sign_latch.is_some()
    }

    pub(crate) fn end_drag(&mut self) {
        self.yaw_sign_latch = None;
    }

    pub(crate) fn set_rotation(&mut self, rotation: DQuat) {
        let len_sq = rotation.length_squared();
        if !rotation.is_finite() || !len_sq.is_finite() || len_sq <= 1e-12 {
            return;
        }
        self.rotation = rotation.normalize();
        self.rot_panel = None;
        self.rot_base = DQuat::IDENTITY;
        self.rot_yaw = 0.0;
        self.rot_pitch = 0.0;
        self.yaw_sign_latch = None;
    }

    pub(crate) fn apply_reference_delta(&mut self, old_rot: DQuat, new_rot: DQuat) {
        if let Some(kind) = self.rot_panel {
            self.rotation = slice_quat(kind, new_rot, self.rot_base, self.rot_yaw, self.rot_pitch);
        } else {
            let delta = (new_rot.normalize() * old_rot.normalize().inverse()).normalize();
            self.rotation = (delta * self.rotation).normalize();
        }
    }

    fn ensure_rot_panel(&mut self, kind: PanelKind, ref_rot: DQuat) {
        if self.rot_panel == Some(kind) {
            return;
        }
        self.rot_base = (ref_rot.normalize().inverse() * self.rotation).normalize();
        self.rot_panel = Some(kind);
        self.rot_yaw = 0.0;
        self.rot_pitch = 0.0;
        self.yaw_sign_latch = None;
    }

    pub fn axes_for(&self, kind: PanelKind) -> (DVec3, DVec3, DVec3) {
        let (u0, v0, n0) = match kind {
            PanelKind::Xy | PanelKind::Volume3D => (DVec3::X, DVec3::Y, DVec3::Z),
            PanelKind::Xz => (DVec3::X, DVec3::Z, DVec3::NEG_Y),
            PanelKind::Yz => (DVec3::Z, DVec3::Y, DVec3::NEG_X),
        };
        (
            (self.rotation * u0).normalize(),
            (self.rotation * v0).normalize(),
            (self.rotation * n0).normalize(),
        )
    }

    pub fn pan_uv_mut(&mut self, kind: PanelKind) -> &mut [f64; 2] {
        match kind {
            PanelKind::Xy | PanelKind::Volume3D => &mut self.pan_uv_xy,
            PanelKind::Xz => &mut self.pan_uv_xz,
            PanelKind::Yz => &mut self.pan_uv_yz,
        }
    }

    pub fn pan_uv(&self, kind: PanelKind) -> [f64; 2] {
        match kind {
            PanelKind::Xy | PanelKind::Volume3D => self.pan_uv_xy,
            PanelKind::Xz => self.pan_uv_xz,
            PanelKind::Yz => self.pan_uv_yz,
        }
    }

    pub fn half_height(&self, kind: PanelKind) -> f64 {
        match kind {
            PanelKind::Xy | PanelKind::Volume3D => self.half_height_xy,
            PanelKind::Xz => self.half_height_xz,
            PanelKind::Yz => self.half_height_yz,
        }
    }

    pub fn to_slice_plane(&self, kind: PanelKind, viewport: [u32; 2]) -> SlicePlane {
        let (u_axis, v_axis, _) = self.axes_for(kind);
        let pan = self.pan_uv(kind);
        let hh = self.half_height(kind);
        let aspect = f64::from(viewport[0].max(1)) / f64::from(viewport[1].max(1));
        SlicePlane {
            origin_world: self.cursor_world + u_axis * pan[0] + v_axis * pan[1],
            u_axis,
            v_axis,
            half_extent_uv: [hh * aspect, hh],
            viewport,
        }
    }

    pub fn pan(
        &mut self,
        kind: PanelKind,
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
        manifest: &Manifest,
    ) {
        if !kind.is_slice() {
            return;
        }
        let plane = self.to_slice_plane(kind, viewport);
        let w = f64::from(viewport[0].max(1));
        let h = f64::from(viewport[1].max(1));
        let du = -(dx_px / w) * 2.0 * plane.half_extent_uv[0];
        let dv = -(dy_px / h) * 2.0 * plane.half_extent_uv[1];
        let next = self.cursor_world + plane.u_axis * du + plane.v_axis * dv;
        self.set_cursor_world(next, manifest);
    }

    pub fn rotate(
        &mut self,
        kind: PanelKind,
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
        ref_rot: DQuat,
    ) {
        if !kind.is_slice()
            || !dx_px.is_finite()
            || !dy_px.is_finite()
            || (dx_px == 0.0 && dy_px == 0.0)
        {
            return;
        }
        let min_dim = f64::from(viewport[0].min(viewport[1]).max(1));
        let sens = PI / min_dim;
        let d_pitch = dy_px * sens;
        let d_yaw_mag = dx_px * sens;
        if !d_pitch.is_finite() || !d_yaw_mag.is_finite() {
            return;
        }
        self.ensure_rot_panel(kind, ref_rot);
        self.rot_pitch = wrap_angle(self.rot_pitch - wrap_angle(d_pitch));
        if dx_px != 0.0 {
            let yaw_sign = *self.yaw_sign_latch.get_or_insert_with(|| {
                if self.rot_pitch.cos() >= 0.0 {
                    1.0
                } else {
                    -1.0
                }
            });
            self.rot_yaw = wrap_angle(self.rot_yaw + yaw_sign * wrap_angle(d_yaw_mag));
        }
        self.rotation = slice_quat(kind, ref_rot, self.rot_base, self.rot_yaw, self.rot_pitch);
    }

    pub fn roll(&mut self, kind: PanelKind, rad: f64, ref_rot: DQuat) {
        if !kind.is_slice() || !rad.is_finite() || rad == 0.0 {
            return;
        }
        self.ensure_rot_panel(kind, ref_rot);
        let b = panel_basis_quat(kind);
        let local_n = (self.rot_base * b * turntable_quat(self.rot_yaw, self.rot_pitch) * DVec3::Z)
            .normalize();
        self.rot_base = (DQuat::from_axis_angle(local_n, rad) * self.rot_base).normalize();
        self.rotation = slice_quat(kind, ref_rot, self.rot_base, self.rot_yaw, self.rot_pitch);
    }

    pub fn zoom(
        &mut self,
        kind: PanelKind,
        factor: f64,
        anchor_px: Option<[f64; 2]>,
        viewport: [u32; 2],
        manifest: &Manifest,
    ) {
        if !kind.is_slice() {
            return;
        }
        let ext = dataset_physical_extent(manifest);
        let max_hh = ext.max_element().max(1.0) * 4.0;
        let sp = manifest.effective_spacing_micrometers();
        let min_hh = sp[0].min(sp[1]).min(sp[2]).max(1e-4) * 2.0;
        let f = factor.clamp(0.1, 10.0);

        let before =
            anchor_px.map(|[px, py]| self.to_slice_plane(kind, viewport).pixel_to_world(px, py));
        let next_hh = (self.half_height(kind) * f).clamp(min_hh, max_hh);
        self.half_height_xy = next_hh;
        self.half_height_xz = next_hh;
        self.half_height_yz = next_hh;
        if let (Some(w0), Some([px, py])) = (before, anchor_px) {
            let plane1 = self.to_slice_plane(kind, viewport);
            let w1 = plane1.pixel_to_world(px, py);
            let next = self.cursor_world + (w0 - w1);
            self.set_cursor_world(next, manifest);
        }
    }

    pub fn scroll_depth(&mut self, kind: PanelKind, delta_voxels: f64, manifest: &Manifest) {
        if !kind.is_slice() {
            return;
        }
        let (_, _, normal) = self.axes_for(kind);
        let sp = manifest.effective_spacing_micrometers();
        let step =
            (normal.x.abs() * sp[0] + normal.y.abs() * sp[1] + normal.z.abs() * sp[2]).max(1e-6);
        let next = self.cursor_world + normal * (delta_voxels * step);
        self.set_cursor_world(next, manifest);
    }

    pub fn move_local(
        &mut self,
        kind: PanelKind,
        local_xyz: DVec3,
        speed_world: f64,
        dt: f64,
        manifest: &Manifest,
    ) {
        if !kind.is_slice() {
            return;
        }
        let len = local_xyz.length();
        if len <= 1e-12 {
            return;
        }
        let dir = local_xyz / len;
        let (u_axis, v_axis, normal) = self.axes_for(kind);
        let delta = (u_axis * dir.x + v_axis * dir.y + normal * dir.z) * (speed_world * dt);
        self.set_cursor_world(self.cursor_world + delta, manifest);
    }

    pub fn center_on(&mut self, world: DVec3, manifest: &Manifest) {
        self.set_cursor_world(world, manifest);
        self.pan_uv_xy = [0.0, 0.0];
        self.pan_uv_xz = [0.0, 0.0];
        self.pan_uv_yz = [0.0, 0.0];
    }

    pub fn set_cursor_world(&mut self, world: DVec3, manifest: &Manifest) {
        let ext = dataset_physical_extent(manifest);
        self.cursor_world = DVec3::new(
            world.x.clamp(0.0, ext.x),
            world.y.clamp(0.0, ext.y),
            world.z.clamp(0.0, ext.z),
        );
    }
}
