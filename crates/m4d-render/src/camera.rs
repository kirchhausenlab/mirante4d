use glam::{DMat4, DQuat, DVec3, DVec4, Mat4, Vec3};
use m4d_format::PhysicalUnit;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Projection {
    Perspective {
        vertical_fov_rad: f64,
    },
    Orthographic {
        half_height: f64,
    },
    Frustum {
        tan_left: f64,
        tan_right: f64,
        tan_bottom: f64,
        tan_top: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraView {
    pub eye_world: DVec3,
    pub orientation: DQuat,
    pub projection: Projection,
    pub viewport: [u32; 2],
    pub near: f64,
    pub far: f64,
}

impl CameraView {
    pub fn forward(&self) -> DVec3 {
        (self.orientation * DVec3::NEG_Z).normalize()
    }

    pub fn right(&self) -> DVec3 {
        (self.orientation * DVec3::X).normalize()
    }

    pub fn up(&self) -> DVec3 {
        (self.orientation * DVec3::Y).normalize()
    }

    pub fn aspect(&self) -> f64 {
        let w = f64::from(self.viewport[0].max(1));
        let h = f64::from(self.viewport[1].max(1));
        w / h
    }

    pub fn camera_relative_view(&self) -> DMat4 {
        let r = self.right();
        let u = self.up();
        let f = self.forward();
        DMat4::from_cols(
            DVec4::new(r.x, u.x, -f.x, 0.0),
            DVec4::new(r.y, u.y, -f.y, 0.0),
            DVec4::new(r.z, u.z, -f.z, 0.0),
            DVec4::new(0.0, 0.0, 0.0, 1.0),
        )
    }

    pub fn projection_matrix(&self) -> DMat4 {
        let aspect = self.aspect();
        match self.projection {
            Projection::Perspective { vertical_fov_rad } => {
                let near = self.near.max(1e-4);
                let far = self.far.max(near + 1e-3);
                let f = 1.0 / (vertical_fov_rad * 0.5).tan();
                let r = far / (near - far);
                DMat4::from_cols(
                    DVec4::new(f / aspect, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, f, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, r, -1.0),
                    DVec4::new(0.0, 0.0, r * near, 0.0),
                )
            }
            Projection::Orthographic { half_height } => {
                let hh = half_height.max(1e-4);
                let hw = hh * aspect;
                let near = self.near;
                let far = self.far.max(near + 1e-3);
                let fn_inv = 1.0 / (near - far);
                DMat4::from_cols(
                    DVec4::new(1.0 / hw, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, 1.0 / hh, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, fn_inv, 0.0),
                    DVec4::new(0.0, 0.0, near * fn_inv, 1.0),
                )
            }
            Projection::Frustum {
                tan_left,
                tan_right,
                tan_bottom,
                tan_top,
            } => {
                let near = self.near.max(1e-9);
                let far = self.far.max(near * 1.001 + 1e-9);
                let w_span = (tan_right - tan_left).max(1e-9);
                let h_span = (tan_top - tan_bottom).max(1e-9);
                let r = far / (near - far);
                DMat4::from_cols(
                    DVec4::new(2.0 / w_span, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, 2.0 / h_span, 0.0, 0.0),
                    DVec4::new(
                        (tan_right + tan_left) / w_span,
                        (tan_top + tan_bottom) / h_span,
                        r,
                        -1.0,
                    ),
                    DVec4::new(0.0, 0.0, r * near, 0.0),
                )
            }
        }
    }

    pub fn camera_relative_view_proj(&self) -> Mat4 {
        (self.projection_matrix() * self.camera_relative_view()).as_mat4()
    }

    pub fn camera_relative_inv_view_proj(&self) -> Mat4 {
        (self.projection_matrix() * self.camera_relative_view())
            .inverse()
            .as_mat4()
    }

    pub fn pixel_ray_camera_relative(&self, px: f64, py: f64) -> (Vec3, Vec3) {
        let w = f64::from(self.viewport[0].max(1));
        let h = f64::from(self.viewport[1].max(1));
        let ndc_x = ((px + 0.5) / w) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((py + 0.5) / h) * 2.0;
        let inv = (self.projection_matrix() * self.camera_relative_view()).inverse();
        let near_p = inv * DVec4::new(ndc_x, ndc_y, 0.0, 1.0);
        let far_p = inv * DVec4::new(ndc_x, ndc_y, 1.0, 1.0);
        let p0 = near_p.truncate() / near_p.w;
        let p1 = far_p.truncate() / far_p.w;
        (p0.as_vec3(), (p1 - p0).normalize().as_vec3())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlicePlane {
    pub origin_world: DVec3,
    pub u_axis: DVec3,
    pub v_axis: DVec3,
    pub half_extent_uv: [f64; 2],
    pub viewport: [u32; 2],
}

impl SlicePlane {
    pub fn orthogonal_xy(center: DVec3, half_height: f64, viewport: [u32; 2]) -> Self {
        let aspect = f64::from(viewport[0].max(1)) / f64::from(viewport[1].max(1));
        Self {
            origin_world: center,
            u_axis: DVec3::X,
            v_axis: DVec3::Y,
            half_extent_uv: [half_height * aspect, half_height],
            viewport,
        }
    }

    pub fn orthogonal_xz(center: DVec3, half_height: f64, viewport: [u32; 2]) -> Self {
        let aspect = f64::from(viewport[0].max(1)) / f64::from(viewport[1].max(1));
        Self {
            origin_world: center,
            u_axis: DVec3::X,
            v_axis: DVec3::Z,
            half_extent_uv: [half_height * aspect, half_height],
            viewport,
        }
    }

    pub fn orthogonal_yz(center: DVec3, half_height: f64, viewport: [u32; 2]) -> Self {
        let aspect = f64::from(viewport[0].max(1)) / f64::from(viewport[1].max(1));
        Self {
            origin_world: center,
            u_axis: DVec3::Z,
            v_axis: DVec3::Y,
            half_extent_uv: [half_height * aspect, half_height],
            viewport,
        }
    }

    pub fn normal(&self) -> DVec3 {
        self.u_axis.cross(self.v_axis).normalize()
    }

    pub fn pixel_to_world(&self, px: f64, py: f64) -> DVec3 {
        let w = f64::from(self.viewport[0].max(1));
        let h = f64::from(self.viewport[1].max(1));
        let u = (((px + 0.5) / w) * 2.0 - 1.0) * self.half_extent_uv[0];
        let v = (((py + 0.5) / h) * 2.0 - 1.0) * self.half_extent_uv[1];
        self.origin_world + self.u_axis * u + self.v_axis * v
    }

    pub fn micrometers_per_pixel(&self) -> f64 {
        (2.0 * self.half_extent_uv[1]) / f64::from(self.viewport[1].max(1))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScaleBarInfo {
    pub pixel_width: f32,
    pub label: String,
}

pub fn compute_scale_bar(
    units_per_pixel: f64,
    panel_width_px: u32,
    unit: Option<PhysicalUnit>,
) -> Option<ScaleBarInfo> {
    if !units_per_pixel.is_finite() || units_per_pixel <= 0.0 || panel_width_px < 40 {
        return None;
    }
    let max_px = (f64::from(panel_width_px) * 0.25).min(120.0);
    let max_um = units_per_pixel * max_px;
    if !max_um.is_finite() || max_um <= 0.0 {
        return None;
    }

    let (display_value, suffix) = match unit {
        None => (max_um, "voxels"),
        Some(_) => {
            if max_um < 1e-3 {
                (max_um * 1e4, "Å")
            } else if max_um < 1.0 {
                (max_um * 1e3, "nm")
            } else if max_um < 1e3 {
                (max_um, "µm")
            } else if max_um < 1e4 {
                (max_um * 1e-3, "mm")
            } else {
                (max_um * 1e-4, "cm")
            }
        }
    };

    let exp = display_value.log10().floor();
    let pow10 = 10f64.powf(exp);
    let normalized = display_value / pow10;
    const NICE: [f64; 6] = [1.0, 2.0, 2.5, 5.0, 7.5, 10.0];
    let mut chosen = 1.0;
    for &n in &NICE {
        if n <= normalized + 1e-9 {
            chosen = n;
        }
    }
    let val = chosen * pow10;
    let pixel_width = (max_px * (val / display_value)) as f32;
    let label = format!("{} {suffix}", format_clean_decimal(val));
    Some(ScaleBarInfo { pixel_width, label })
}

pub fn format_clean_decimal(val: f64) -> String {
    if !val.is_finite() {
        return "0".to_string();
    }
    let abs = val.abs();
    if abs >= 100.0 || (abs - abs.round()).abs() < 1e-9 {
        return format!("{:.0}", val);
    }
    let raw = if abs >= 10.0 {
        format!("{val:.1}")
    } else if abs >= 1.0 {
        format!("{val:.2}")
    } else {
        format!("{val:.3}")
    };
    raw.trim_end_matches('0').trim_end_matches('.').to_string()
}
