use crate::state::{AxisSnap, PanelKind};
use glam::{DQuat, DVec3};
use m4d_format::{Manifest, dataset_physical_center, dataset_physical_extent};
use m4d_render::{CameraView, Projection, SlicePlane};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCameraState {
    pub target_world: DVec3,
    pub orientation: DQuat,
    pub distance: f64,
    pub fov_rad: f64,
    pub orthographic: bool,
    pub ortho_half_height: f64,
}

pub fn orientation_from_angles(yaw: f64, pitch: f64, roll: f64) -> DQuat {
    let right0 = DVec3::new(yaw.cos(), 0.0, -yaw.sin());
    let forward = DVec3::new(
        yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    )
    .normalize();
    let down0 = forward.cross(right0).normalize();
    let right = (right0 * roll.cos() + down0 * roll.sin()).normalize();
    let down = (down0 * roll.cos() - right0 * roll.sin()).normalize();
    let rot = glam::DMat3::from_cols(right, -down, -forward);
    DQuat::from_mat3(&rot).normalize()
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
            orientation: (ref_rot * orientation_from_angles(0.0, 0.0, 0.0)).normalize(),
            distance,
            fov_rad,
            orthographic: false,
            ortho_half_height: half_front,
        }
    }

    pub fn angles(&self, ref_rot: DQuat) -> (f64, f64, f64) {
        let local_q = (ref_rot.normalize().inverse() * self.orientation).normalize();
        let forward = (local_q * DVec3::NEG_Z).normalize();
        let right_cur = (local_q * DVec3::X).normalize();
        let horiz = forward.x.hypot(forward.z);
        let yaw = if horiz < 1e-9 {
            (-right_cur.z).atan2(right_cur.x)
        } else {
            forward.x.atan2(forward.z)
        };
        let pitch = (-forward.y).atan2(horiz);
        let right0 = DVec3::new(yaw.cos(), 0.0, -yaw.sin());
        let down0 = forward.cross(right0).normalize();
        let roll = right_cur.dot(down0).atan2(right_cur.dot(right0));
        (yaw, pitch, roll)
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
        let ref_rot = ref_rot.normalize();
        let min_dim = f64::from(viewport[0].min(viewport[1]).max(1));
        let sens = std::f64::consts::PI / min_dim;
        let (yaw, pitch, roll) = self.angles(ref_rot);
        let limit = std::f64::consts::FRAC_PI_2 - 0.001;
        let next_yaw = yaw + dx_px * sens;
        let next_pitch = (pitch - dy_px * sens).clamp(-limit, limit);
        self.orientation =
            (ref_rot * orientation_from_angles(next_yaw, next_pitch, roll)).normalize();
    }

    pub fn roll(&mut self, rad: f64) {
        let right = (self.orientation * DVec3::X).normalize();
        let down = -(self.orientation * DVec3::Y).normalize();
        let forward = (self.orientation * DVec3::NEG_Z).normalize();
        let next_right = (right * rad.cos() + down * rad.sin()).normalize();
        let next_down = (down * rad.cos() - right * rad.sin()).normalize();
        let rot = glam::DMat3::from_cols(next_right, -next_down, -forward);
        self.orientation = DQuat::from_mat3(&rot).normalize();
    }

    pub fn move_local(&mut self, local_xyz: DVec3, speed_world: f64, dt: f64, ref_rot: DQuat) {
        let len = local_xyz.length();
        if len <= 1e-12 {
            return;
        }
        let ref_rot = ref_rot.normalize();
        let dir = local_xyz / len;
        let (yaw, _, _) = self.angles(ref_rot);
        let right = DVec3::new(yaw.cos(), 0.0, -yaw.sin());
        let down = DVec3::Y;
        let forward = DVec3::new(yaw.sin(), 0.0, yaw.cos());
        let delta_local = (right * dir.x + down * dir.y + forward * dir.z) * (speed_world * dt);
        self.target_world += ref_rot * delta_local;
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
        let (right, down, forward) = match axis {
            AxisSnap::PosZ => (DVec3::X, DVec3::Y, DVec3::Z),
            AxisSnap::NegZ => (DVec3::NEG_X, DVec3::Y, DVec3::NEG_Z),
            AxisSnap::PosX => (DVec3::NEG_Z, DVec3::Y, DVec3::X),
            AxisSnap::NegX => (DVec3::Z, DVec3::Y, DVec3::NEG_X),
            AxisSnap::PosY => (DVec3::X, DVec3::NEG_Z, DVec3::Y),
            AxisSnap::NegY => (DVec3::X, DVec3::Z, DVec3::NEG_Y),
        };
        let rot = glam::DMat3::from_cols(right, -down, -forward);
        let local_q = DQuat::from_mat3(&rot).normalize();
        self.orientation = (ref_rot.normalize() * local_q).normalize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceGroupState {
    pub cursor_world: DVec3,
    pub rotation: DQuat,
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
            pan_uv_xy: [0.0, 0.0],
            pan_uv_xz: [0.0, 0.0],
            pan_uv_yz: [0.0, 0.0],
            half_height_xy: init_hh,
            half_height_xz: init_hh,
            half_height_yz: init_hh,
        }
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

    pub fn rotate_oblique(
        &mut self,
        kind: PanelKind,
        dx_px: f64,
        dy_px: f64,
        viewport: [u32; 2],
        anchor_px: Option<[f64; 2]>,
    ) {
        if !kind.is_slice() {
            return;
        }
        let (u_axis, v_axis, n_axis) = self.axes_for(kind);
        let w = f64::from(viewport[0].max(1));
        let h = f64::from(viewport[1].max(1));
        let radius = (w.min(h) * 0.5).max(1.0);
        let p1 = anchor_px.unwrap_or([w * 0.5, h * 0.5]);
        let p0 = [p1[0] - dx_px, p1[1] - dy_px];
        let tb = |pt: [f64; 2]| -> DVec3 {
            let x = (pt[0] - w * 0.5) / radius;
            let y = -(pt[1] - h * 0.5) / radius;
            let sq = x * x + y * y;
            let local = if sq <= 1.0 {
                DVec3::new(x, y, (1.0 - sq).sqrt())
            } else {
                DVec3::new(x, y, 0.0).normalize()
            };
            (u_axis * local.x - v_axis * local.y + n_axis * local.z).normalize()
        };
        let from = tb(p0);
        let to = tb(p1);
        let q = DQuat::from_rotation_arc(from, to);
        self.rotation = (q * self.rotation).normalize();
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
